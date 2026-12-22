use std::cell::OnceCell;
use std::fs;
use std::path::{Path, PathBuf};

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use julie_extractors::detect_language_for_path;

use crate::limits::{MAX_SOURCE_FILE_BYTES, slow_file_skip_message};
use crate::paths::{FileTarget, PathPolicyError, canonicalize_ignore_file};
use crate::progress::{Counter, ScanProgress};
use crate::spool::is_spool_artifact_name;

/// Directory entries between progress ticks. The walk is a single serial pass
/// over every entry in the tree, so consulting the clock on each one would put
/// a timestamp read on the hottest loop of the discovery phase.
const DISCOVERY_PROGRESS_TICK: u64 = 256;

struct DiscoveryWalk<'a> {
    progress: Option<&'a ScanProgress>,
    entries_seen: u64,
    db_identity: FileIdentity<'a>,
    sidecar_identities: Vec<FileIdentity<'a>>,
    scope_stack: Vec<(PathBuf, Gitignore)>,
}

impl DiscoveryWalk<'_> {
    fn tick(&mut self) {
        self.entries_seen += 1;
        if self.entries_seen.is_multiple_of(DISCOVERY_PROGRESS_TICK)
            && let Some(progress) = self.progress
        {
            progress.advance(Counter::Discovered, DISCOVERY_PROGRESS_TICK);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileSelection {
    Supported { language: String },
    Unsupported { reason: UnsupportedReason },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsupportedReason {
    Ignored,
    HardExcluded,
    UnsupportedExtension,
    /// File exceeded [`MAX_SOURCE_FILE_BYTES`] and was skipped, whether or not
    /// an extractor claims its extension: the journal pass hashes every
    /// non-skipped file whole, so the cap must fire before language routing.
    /// Distinct from [`Self::HardExcluded`] so callers can surface a typed
    /// `slow_file_skipped` warning instead of counting the file as a silent
    /// unsupported.
    Oversized,
}

/// Paths a scan writes to while it runs, which must therefore stay out of its
/// own discovery walk. Both are `None` unless the matching flag was passed.
#[derive(Debug, Clone, Default)]
pub struct DiscoveryExclusions {
    /// A `--progress-file` written inside the root would otherwise be discovered
    /// and extracted while it is being appended to, exactly as the artifact would
    /// be. Excluded on the same terms.
    pub progress_path: Option<PathBuf>,
    /// A `--spool-dir` inside the root holds `.jsonl` spools, and `jsonl` is a
    /// supported extension — so a spool a concurrent scan still owns would be
    /// walked and extracted as if it were source.
    pub spool_dir: Option<PathBuf>,
}

impl DiscoveryExclusions {
    fn excludes(&self, path: &Path) -> bool {
        self.progress_path.as_deref() == Some(path)
            || self.spool_dir.as_deref() == Some(path)
            || self.holds_spool_artifact(path)
    }

    /// Belt and braces for a `--spool-dir` that is the scan root itself, where
    /// the directory-level skip never gets a chance to fire.
    fn holds_spool_artifact(&self, path: &Path) -> bool {
        let Some(spool_dir) = self.spool_dir.as_deref() else {
            return false;
        };
        path.parent() == Some(spool_dir)
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_spool_artifact_name)
    }
}

#[derive(Debug, Clone)]
pub struct DiscoveryPolicy {
    root: PathBuf,
    db_path: PathBuf,
    /// SQLite's companion files for `db_path`, spelled the same way `db_path`
    /// is, so the walk compares them exactly as it compares the artifact.
    db_sidecars: Vec<PathBuf>,
    exclusions: DiscoveryExclusions,
    /// Rules from `--ignore-file`, anchored at the scan root. The caller
    /// layer is consulted first and is decisive, so explicit invocation
    /// rules always win over in-tree ignore files.
    caller_matcher: Gitignore,
    /// One matcher per directory that owns ignore files: ancestor
    /// directories up to the git root, the scan root, and (for single-file
    /// policies or tests calling `select_file`) nested directories, each
    /// anchored at its own directory. Ordered shallowest first; consulted in
    /// reverse so the deepest matching scope decides.
    scopes: Vec<(PathBuf, Gitignore)>,
    /// Number of leading entries in `scopes` that belong to ancestors of the
    /// scan root plus the scan root itself. `discover_with_progress` starts
    /// its scope stack from `scopes[..base_scope_count]` and loads nested
    /// `.gitignore`/`.julieignore` files lazily in a single directory pass.
    base_scope_count: usize,
    /// Non-fatal problems loading ancestor/root ignore files, surfaced through
    /// `DiscoverySummary::errors`.
    warnings: Vec<DiscoveryError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportedTarget {
    pub target: FileTarget,
    pub language: String,
    pub file_bytes: u64,
}

impl SupportedTarget {
    #[cfg(test)]
    pub fn new(target: FileTarget, language: impl Into<String>) -> Self {
        Self::with_bytes(target, language, 0)
    }

    pub fn with_bytes(target: FileTarget, language: impl Into<String>, file_bytes: u64) -> Self {
        Self {
            target,
            language: language.into(),
            file_bytes,
        }
    }
}

impl std::ops::Deref for SupportedTarget {
    type Target = FileTarget;

    fn deref(&self) -> &Self::Target {
        &self.target
    }
}

impl From<SupportedTarget> for FileTarget {
    fn from(supported: SupportedTarget) -> Self {
        supported.target
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverySummary {
    pub supported_targets: Vec<SupportedTarget>,
    pub supported_files: Vec<FileTarget>,
    /// Files the walk reached and dropped because no extractor claims the
    /// extension. They are recorded in the change journal as `unsupported` so a
    /// consumer reading the journal can account for every path the walk
    /// visited. Files an ignore rule or a hard exclusion removed are absent:
    /// those paths are excluded from the artifact by contract.
    pub unsupported_targets: Vec<FileTarget>,
    pub unsupported_files: usize,
    pub errors: Vec<DiscoveryError>,
    /// Otherwise-supported files skipped for exceeding [`MAX_SOURCE_FILE_BYTES`],
    /// surfaced by callers as `slow_file_skipped` warnings rather than folded
    /// silently into `unsupported_files`.
    pub slow_file_skips: Vec<DiscoveryError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryError {
    pub path: String,
    pub root_relative_path: String,
    pub message: String,
}

impl DiscoveryPolicy {
    #[cfg(test)]
    pub fn build(
        root: &Path,
        db_path: &Path,
        ignore_files: &[PathBuf],
    ) -> Result<Self, PathPolicyError> {
        let mut policy =
            Self::build_excluding(root, db_path, DiscoveryExclusions::default(), ignore_files)?;
        let mut ignored_warnings = Vec::new();
        collect_nested_scopes(
            root,
            root,
            &policy.caller_matcher,
            &mut policy.scopes,
            &mut ignored_warnings,
        );
        Ok(policy)
    }

    pub fn build_excluding(
        root: &Path,
        db_path: &Path,
        exclusions: DiscoveryExclusions,
        ignore_files: &[PathBuf],
    ) -> Result<Self, PathPolicyError> {
        let caller_matcher = build_caller_matcher(root, ignore_files)?;
        let mut scopes = Vec::new();
        let mut warnings = Vec::new();
        for dir in ancestor_ignore_scopes(root) {
            let files = [dir.join(".gitignore")];
            add_dir_scope(&dir, &files, root, &mut scopes, &mut warnings);
        }
        let root_files = [root.join(".gitignore"), root.join(".julieignore")];
        add_dir_scope(root, &root_files, root, &mut scopes, &mut warnings);
        let base_scope_count = scopes.len();
        Ok(Self {
            root: root.to_path_buf(),
            db_path: db_path.to_path_buf(),
            db_sidecars: sqlite_sidecar_paths(db_path),
            exclusions,
            caller_matcher,
            scopes,
            base_scope_count,
            warnings,
        })
    }

    /// Build a policy scoped to a single target file under `root`.
    ///
    /// Loads only the ancestor ignore files along the directory chain from `root`
    /// to `target_absolute_path.parent()` instead of walking the entire repository
    /// tree. Produces the exact same [`Self::select_file`] decision as
    /// [`Self::build`] for that file in O(path depth) directory probes.
    pub fn build_for_file(
        root: &Path,
        db_path: &Path,
        ignore_files: &[PathBuf],
        target_absolute_path: &Path,
    ) -> Result<Self, PathPolicyError> {
        let caller_matcher = build_caller_matcher(root, ignore_files)?;
        let mut scopes = Vec::new();
        let mut warnings = Vec::new();
        for dir in ancestor_ignore_scopes(root) {
            let files = [dir.join(".gitignore")];
            add_dir_scope(&dir, &files, root, &mut scopes, &mut warnings);
        }
        let root_files = [root.join(".gitignore"), root.join(".julieignore")];
        add_dir_scope(root, &root_files, root, &mut scopes, &mut warnings);
        let base_scope_count = scopes.len();
        collect_ancestor_chain_scopes(
            root,
            target_absolute_path,
            &caller_matcher,
            &mut scopes,
            &mut warnings,
        );
        Ok(Self {
            root: root.to_path_buf(),
            db_path: db_path.to_path_buf(),
            db_sidecars: sqlite_sidecar_paths(db_path),
            exclusions: DiscoveryExclusions::default(),
            caller_matcher,
            scopes,
            base_scope_count,
            warnings,
        })
    }

    /// Gitignore semantics: path prefixes are decided top-down, so a file
    /// cannot be re-included when a parent directory is excluded. Each
    /// prefix takes the caller `--ignore-file` decision first, then the
    /// deepest in-tree scope that matches.
    fn is_ignored(&self, root_relative_path: &str, is_dir: bool) -> bool {
        let components: Vec<&str> = root_relative_path.split('/').collect();
        let mut prefix = String::with_capacity(root_relative_path.len());
        for (index, component) in components.iter().enumerate() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(component);
            let prefix_is_dir = index + 1 < components.len() || is_dir;
            if decide_ignored(
                &self.caller_matcher,
                &self.scopes,
                &self.root,
                &prefix,
                prefix_is_dir,
            ) == Some(true)
            {
                return true;
            }
        }
        false
    }

    pub fn select_file(&self, target: &FileTarget) -> FileSelection {
        self.select_file_with_identity(target, &FileIdentity::new(&self.db_path))
    }

    fn select_file_with_identity(
        &self,
        target: &FileTarget,
        db_identity: &FileIdentity<'_>,
    ) -> FileSelection {
        let (hard_excluded, metadata) = is_hard_excluded(
            &target.absolute_path,
            &target.root_relative_path,
            db_identity,
            &self.exclusions,
        );
        if hard_excluded {
            return FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded,
            };
        }
        if self.is_ignored(&target.root_relative_path, false) {
            return FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored,
            };
        }
        if is_oversized_source_file(&target.absolute_path, metadata.as_ref()) {
            return FileSelection::Unsupported {
                reason: UnsupportedReason::Oversized,
            };
        }
        match language_for_path(&target.absolute_path) {
            Some(language) => FileSelection::Supported {
                language: language.to_string(),
            },
            None => FileSelection::Unsupported {
                reason: UnsupportedReason::UnsupportedExtension,
            },
        }
    }

    /// Whether the path is one of SQLite's own companion files for the artifact
    /// this scan writes. The artifact itself is hard-excluded, but its `-wal`,
    /// `-shm`, and `-journal` companions are not, and the scan that would
    /// journal them rewrites them — so a scan of a root that holds its own
    /// artifact would report a change on every run.
    fn is_artifact_sidecar(&self, path: &Path, identities: &[FileIdentity<'_>]) -> bool {
        identities.iter().any(|sidecar| sidecar.matches(path).0)
    }

    #[cfg(test)]
    pub fn discover(&self) -> DiscoverySummary {
        self.discover_with_progress(None)
    }

    pub fn discover_with_progress(&self, progress: Option<&ScanProgress>) -> DiscoverySummary {
        let mut summary = DiscoverySummary {
            supported_targets: Vec::new(),
            supported_files: Vec::new(),
            unsupported_targets: Vec::new(),
            unsupported_files: 0,
            errors: self.warnings.clone(),
            slow_file_skips: Vec::new(),
        };
        let mut walk = DiscoveryWalk {
            progress,
            entries_seen: 0,
            db_identity: FileIdentity::new(&self.db_path),
            sidecar_identities: self
                .db_sidecars
                .iter()
                .map(|path| FileIdentity::new(path))
                .collect(),
            scope_stack: self.scopes[..self.base_scope_count].to_vec(),
        };
        self.discover_dir(&self.root, "", true, &mut summary, &mut walk);
        summary
            .supported_targets
            .sort_by(|left, right| left.root_relative_path.cmp(&right.root_relative_path));
        summary
            .supported_files
            .sort_by(|left, right| left.root_relative_path.cmp(&right.root_relative_path));
        summary
            .unsupported_targets
            .sort_by(|left, right| left.root_relative_path.cmp(&right.root_relative_path));
        if let Some(progress) = progress {
            progress.advance(
                Counter::Discovered,
                walk.entries_seen % DISCOVERY_PROGRESS_TICK,
            );
            progress.advance(Counter::Supported, summary.supported_targets.len() as u64);
        }
        summary
    }

    fn discover_dir(
        &self,
        dir: &Path,
        dir_relative: &str,
        is_root: bool,
        summary: &mut DiscoverySummary,
        walk: &mut DiscoveryWalk,
    ) {
        let read_dir =
            match fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(error) => {
                    summary.errors.push(self.discovery_error(
                        dir,
                        format!("source directory could not be read: {error}"),
                    ));
                    return;
                }
            };

        let mut entries = Vec::new();
        let mut has_ignore_file = false;
        for entry in read_dir {
            match entry {
                Ok(entry) => {
                    if !is_root && !has_ignore_file {
                        let name = entry.file_name();
                        if name.to_str().is_some_and(|name| {
                            name.eq_ignore_ascii_case(".gitignore")
                                || name.eq_ignore_ascii_case(".julieignore")
                        }) {
                            has_ignore_file = true;
                        }
                    }
                    entries.push(entry);
                }
                Err(error) => {
                    walk.tick();
                    summary.errors.push(self.discovery_error(
                        dir,
                        format!("source directory entry could not be read: {error}"),
                    ));
                }
            }
        }

        let prev_scope_len = walk.scope_stack.len();
        if has_ignore_file {
            let files = [dir.join(".gitignore"), dir.join(".julieignore")];
            add_dir_scope(
                dir,
                &files,
                &self.root,
                &mut walk.scope_stack,
                &mut summary.errors,
            );
        }

        for entry in entries {
            walk.tick();
            let path = entry.path();
            let file_name_os = entry.file_name();
            let (name_str, relative) = match file_name_os.to_str() {
                Some(name) => {
                    let relative = if dir_relative.is_empty() {
                        name.to_string()
                    } else {
                        let mut rel = String::with_capacity(dir_relative.len() + 1 + name.len());
                        rel.push_str(dir_relative);
                        rel.push('/');
                        rel.push_str(name);
                        rel
                    };
                    (Some(name), relative)
                }
                None => {
                    match crate::paths::root_relative_unix(&self.root, &path) {
                        Ok(relative) => (None, relative),
                        Err(error) => {
                            summary.errors.push(self.discovery_error(
                                &path,
                                format!("source path was invalid: {error:?}"),
                            ));
                            continue;
                        }
                    }
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    summary.errors.push(self.discovery_error(
                        &path,
                        format!("source file type could not be read: {error}"),
                    ));
                    continue;
                }
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                let hard_excluded = name_str.is_some_and(|name| HARD_EXCLUDE_DIRS.contains(&name))
                    || self.exclusions.excludes(&path)
                    || walk.db_identity.matches(&path).0
                    || HARD_EXCLUDE_SUFFIXES
                        .iter()
                        .any(|suffix| relative.ends_with(suffix));
                if hard_excluded
                    || decide_ignored_at_path(
                        &self.caller_matcher,
                        &walk.scope_stack,
                        &path,
                        &relative,
                        true,
                    ) == Some(true)
                {
                    continue;
                }
                self.discover_dir(&path, &relative, false, summary, walk);
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            // Skipped rather than counted as unsupported: a scan's own progress
            // file and spool must not move `files_scanned`, or it reports
            // different counts purely because it was asked to report progress or
            // to place its spool somewhere the caller can supervise.
            if self.exclusions.excludes(&path) {
                continue;
            }
            let (same_db, db_metadata) = walk.db_identity.matches(&path);
            let hard_excluded = same_db
                || name_str.is_some_and(|name| HARD_EXCLUDE_DIRS.contains(&name))
                || HARD_EXCLUDE_SUFFIXES
                    .iter()
                    .any(|suffix| relative.ends_with(suffix));
            if hard_excluded
                || decide_ignored_at_path(
                    &self.caller_matcher,
                    &walk.scope_stack,
                    &path,
                    &relative,
                    false,
                ) == Some(true)
            {
                summary.unsupported_files += 1;
                continue;
            }

            // On Unix, `DirEntry::metadata()` issues `lstat()` on the live inode.
            // On Windows, `DirEntry::metadata()` reads `WIN32_FIND_DATAW` from
            // the directory entry, which can lag behind hard-link writes; query
            // live `fs::metadata` there so the 1 MiB source cap cannot be
            // bypassed via hard links.
            let entry_metadata = if cfg!(unix) {
                db_metadata.or_else(|| entry.metadata().ok())
            } else {
                db_metadata.or_else(|| candidate_metadata(&path).ok())
            };
            let file_bytes = match entry_metadata {
                Some(metadata) => metadata.len(),
                None => candidate_metadata(&path).map(|m| m.len()).unwrap_or(0),
            };
            if file_bytes > MAX_SOURCE_FILE_BYTES as u64 {
                summary.unsupported_files += 1;
                summary.slow_file_skips.push(DiscoveryError {
                    path: path.display().to_string(),
                    root_relative_path: relative,
                    message: slow_file_skip_message(),
                });
                continue;
            }

            let target = FileTarget {
                absolute_path: path,
                root_relative_path: relative,
            };
            match language_for_path(&target.absolute_path) {
                Some(language) => {
                    summary.supported_targets.push(SupportedTarget::with_bytes(
                        target.clone(),
                        language,
                        file_bytes,
                    ));
                    summary.supported_files.push(target);
                }
                None => {
                    summary.unsupported_files += 1;
                    if !self.is_artifact_sidecar(&target.absolute_path, &walk.sidecar_identities) {
                        summary.unsupported_targets.push(target);
                    }
                }
            }
        }

        walk.scope_stack.truncate(prev_scope_len);
    }

    fn discovery_error(&self, path: &Path, message: String) -> DiscoveryError {
        let root_relative_path = if path == self.root {
            ".".to_string()
        } else {
            crate::paths::root_relative_unix(&self.root, path).unwrap_or_else(|_| {
                path.strip_prefix(&self.root)
                    .ok()
                    .and_then(|relative| relative.to_str())
                    .unwrap_or("")
                    .replace(std::path::MAIN_SEPARATOR, "/")
            })
        };
        DiscoveryError {
            path: path.display().to_string(),
            root_relative_path,
            message,
        }
    }
}

pub fn canonicalize_ignore_files(paths: &[PathBuf]) -> Result<Vec<PathBuf>, PathPolicyError> {
    paths
        .iter()
        .map(|path| canonicalize_ignore_file(path))
        .collect()
}

/// Build the matcher for caller-supplied `--ignore-file` rules. Caller input
/// is operator configuration, so unreadable files and invalid patterns are
/// hard errors, unlike in-tree ignore files which only warn.
fn build_caller_matcher(
    root: &Path,
    ignore_files: &[PathBuf],
) -> Result<Gitignore, PathPolicyError> {
    if ignore_files.is_empty() {
        return Ok(Gitignore::empty());
    }
    let mut builder = GitignoreBuilder::new(root);
    for ignore_file in ignore_files {
        let contents =
            fs::read_to_string(ignore_file).map_err(|error| PathPolicyError::InvalidPath {
                path: ignore_file.display().to_string(),
                message: format!("ignore file could not be read: {error}"),
            })?;
        for (line_number, line) in contents.lines().enumerate() {
            builder
                .add_line(None, line)
                .map_err(|error| PathPolicyError::InvalidPath {
                    path: ignore_file.display().to_string(),
                    message: format!(
                        "invalid ignore pattern on line {}: {error}",
                        line_number + 1
                    ),
                })?;
        }
    }
    builder
        .build()
        .map_err(|error| PathPolicyError::InvalidPath {
            path: root.display().to_string(),
            message: format!("ignore matcher could not be built: {error}"),
        })
}

/// One layered ignore decision for a single root-relative path, with no
/// parent-directory checks: the caller `--ignore-file` matcher is decisive
/// first, then in-tree scopes deepest-first. `None` means no rule matched.
fn decide_ignored(
    caller_matcher: &Gitignore,
    scopes: &[(PathBuf, Gitignore)],
    root: &Path,
    relative: &str,
    is_dir: bool,
) -> Option<bool> {
    match caller_matcher.matched(relative, is_dir) {
        Match::Ignore(_) => return Some(true),
        Match::Whitelist(_) => return Some(false),
        Match::None => {}
    }
    let absolute = root.join(relative);
    decide_ignored_in_scopes(scopes, &absolute, is_dir)
}

/// Same as [`decide_ignored`], taking the already-materialized absolute path
/// directly so the directory walk never allocates `root.join(relative)`.
fn decide_ignored_at_path(
    caller_matcher: &Gitignore,
    scopes: &[(PathBuf, Gitignore)],
    absolute: &Path,
    relative: &str,
    is_dir: bool,
) -> Option<bool> {
    match caller_matcher.matched(relative, is_dir) {
        Match::Ignore(_) => return Some(true),
        Match::Whitelist(_) => return Some(false),
        Match::None => {}
    }
    decide_ignored_in_scopes(scopes, absolute, is_dir)
}

fn decide_ignored_in_scopes(
    scopes: &[(PathBuf, Gitignore)],
    absolute: &Path,
    is_dir: bool,
) -> Option<bool> {
    for (dir, matcher) in scopes.iter().rev() {
        let Ok(scope_relative) = absolute.strip_prefix(dir) else {
            continue;
        };
        if scope_relative.as_os_str().is_empty() {
            continue;
        }
        match matcher.matched(scope_relative, is_dir) {
            Match::Ignore(_) => return Some(true),
            Match::Whitelist(_) => return Some(false),
            Match::None => {}
        }
    }
    None
}

/// Add one in-tree ignore scope anchored at `dir`. Files are added in the
/// given order so later files win on conflicts (`.julieignore` is always
/// passed after `.gitignore`). In-tree ignore files must not break the scan:
/// load failures become warnings and the readable rules still apply.
fn add_dir_scope(
    dir: &Path,
    files: &[PathBuf],
    root: &Path,
    scopes: &mut Vec<(PathBuf, Gitignore)>,
    warnings: &mut Vec<DiscoveryError>,
) {
    let existing: Vec<&PathBuf> = files.iter().filter(|file| file.is_file()).collect();
    if existing.is_empty() {
        return;
    }
    let mut builder = GitignoreBuilder::new(dir);
    for file in existing {
        if let Some(error) = builder.add(file) {
            warnings.push(ignore_file_warning(root, file, &error));
        }
    }
    match builder.build() {
        Ok(matcher) => scopes.push((dir.to_path_buf(), matcher)),
        Err(error) => warnings.push(ignore_file_warning(root, dir, &error)),
    }
}

/// Walk only the ancestor directories between `root` and `target`'s parent,
/// applying the exact same hard-exclude and ignore-pruning rules as
/// [`collect_nested_scopes`].
fn collect_ancestor_chain_scopes(
    root: &Path,
    target_absolute_path: &Path,
    caller_matcher: &Gitignore,
    scopes: &mut Vec<(PathBuf, Gitignore)>,
    warnings: &mut Vec<DiscoveryError>,
) {
    let Some(parent) = target_absolute_path.parent() else {
        return;
    };
    let Ok(relative_parent) = parent.strip_prefix(root) else {
        return;
    };
    let mut current = root.to_path_buf();
    let mut relative = String::new();
    for component in relative_parent.components() {
        let std::path::Component::Normal(segment) = component else {
            continue;
        };
        let Some(name) = segment.to_str() else {
            return;
        };
        if HARD_EXCLUDE_DIRS.contains(&name) {
            return;
        }
        current.push(segment);
        if !relative.is_empty() {
            relative.push('/');
        }
        relative.push_str(name);
        if decide_ignored(caller_matcher, scopes, root, &relative, true) == Some(true) {
            return;
        }
        let files = [current.join(".gitignore"), current.join(".julieignore")];
        add_dir_scope(&current, &files, root, scopes, warnings);
    }
}

/// Walk the tree top-down collecting per-directory ignore scopes. Pruning
/// mirrors discovery: symlinks and hard-excluded directories are skipped, and
/// ignored directories are not descended into, because git never reads ignore
/// files inside excluded directories.
#[cfg(test)]
fn collect_nested_scopes(
    root: &Path,
    dir: &Path,
    caller_matcher: &Gitignore,
    scopes: &mut Vec<(PathBuf, Gitignore)>,
    warnings: &mut Vec<DiscoveryError>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if HARD_EXCLUDE_DIRS.contains(&name) {
            continue;
        }
        let Ok(relative) = crate::paths::root_relative_unix(root, &path) else {
            continue;
        };
        if decide_ignored(caller_matcher, scopes, root, &relative, true) == Some(true) {
            continue;
        }
        let files = [path.join(".gitignore"), path.join(".julieignore")];
        add_dir_scope(&path, &files, root, scopes, warnings);
        collect_nested_scopes(root, &path, caller_matcher, scopes, warnings);
    }
}

fn ignore_file_warning(root: &Path, path: &Path, error: &ignore::Error) -> DiscoveryError {
    let root_relative_path = crate::paths::root_relative_unix(root, path).unwrap_or_default();
    DiscoveryError {
        path: path.display().to_string(),
        root_relative_path,
        message: format!("ignore file could not be loaded: {error}"),
    }
}

/// Ancestor directories between the git root and the scan root that own a
/// `.gitignore`, shallowest first, each becoming a scope anchored at its own
/// directory so anchored patterns keep git semantics.
fn ancestor_ignore_scopes(root: &Path) -> Vec<PathBuf> {
    let Some(git_root) = find_git_root(root) else {
        return Vec::new();
    };
    if git_root == root {
        return Vec::new();
    }

    let mut dirs = Vec::new();
    let mut current = root;
    while let Some(parent) = current.parent() {
        if !parent.starts_with(&git_root) {
            break;
        }
        if parent.join(".gitignore").is_file() {
            dirs.push(parent.to_path_buf());
        }
        if parent == git_root {
            break;
        }
        current = parent;
    }
    dirs.reverse();
    dirs
}

fn find_git_root(start: &Path) -> Option<PathBuf> {
    let mut current = start;
    loop {
        let git_metadata = current.join(".git");
        if git_metadata.is_dir() || git_metadata.is_file() {
            return Some(current.to_path_buf());
        }
        current = current.parent()?;
    }
}

/// An extensionless file is selected by its first line (a shell shebang), so
/// only those files are opened; everything else is decided by name alone.
/// Extensionless files route by their first line (a shebang) and `.config`
/// files by their leading text (XML or not), so only those read a head.
fn language_for_path(path: &Path) -> Option<&'static str> {
    let head = match path.extension() {
        None => read_head(path)
            .lines()
            .next()
            .unwrap_or_default()
            .to_string(),
        Some(extension) if extension.eq_ignore_ascii_case("config") => read_head(path),
        _ => String::new(),
    };
    detect_language_for_path(path, &head)
}

fn read_head(path: &Path) -> String {
    use std::io::Read;
    let mut head = [0u8; 256];
    let read = fs::File::open(path)
        .and_then(|mut file| file.read(&mut head))
        .unwrap_or(0);
    String::from_utf8_lossy(&head[..read]).into_owned()
}

/// A lazy identity handle scoped to one discovery pass, so Windows handles
/// close before artifact writes or replacement.
struct FileIdentity<'a> {
    path: &'a Path,
    handle: OnceCell<same_file::Handle>,
}

impl<'a> FileIdentity<'a> {
    fn new(path: &'a Path) -> Self {
        Self {
            path,
            handle: OnceCell::new(),
        }
    }

    fn matches(&self, path: &Path) -> (bool, Option<fs::Metadata>) {
        if path == self.path {
            return (true, None);
        }
        if !file_names_match(path, self.path) {
            return (false, None);
        }
        if self.handle.get().is_none() {
            let Ok(handle) = open_identity_handle(self.path) else {
                return (false, None);
            };
            let _ = self.handle.set(handle);
        }
        let handle = self.handle.get().unwrap();
        identity_matches(path, handle)
    }
}

#[cfg(unix)]
fn identity_matches(path: &Path, handle: &same_file::Handle) -> (bool, Option<fs::Metadata>) {
    use std::os::unix::fs::MetadataExt;

    let Ok(metadata) = candidate_metadata(path) else {
        return (false, None);
    };
    let matches = metadata.dev() == handle.dev() && metadata.ino() == handle.ino();
    (matches, Some(metadata))
}

#[cfg(not(unix))]
fn identity_matches(path: &Path, handle: &same_file::Handle) -> (bool, Option<fs::Metadata>) {
    (
        open_identity_handle(path).is_ok_and(|candidate| candidate == *handle),
        None,
    )
}

fn open_identity_handle(path: &Path) -> std::io::Result<same_file::Handle> {
    #[cfg(test)]
    IDENTITY_HANDLE_OPENS.with(|count| count.set(count.get() + 1));
    same_file::Handle::from_path(path)
}

#[cfg(test)]
thread_local! {
    static IDENTITY_HANDLE_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CANDIDATE_METADATA_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn candidate_metadata(path: &Path) -> std::io::Result<fs::Metadata> {
    #[cfg(test)]
    CANDIDATE_METADATA_READS.with(|count| count.set(count.get() + 1));
    fs::metadata(path)
}

fn file_names_match(path: &Path, candidate: &Path) -> bool {
    match (path.file_name(), candidate.file_name()) {
        (Some(name), Some(candidate_name)) => name.eq_ignore_ascii_case(candidate_name),
        _ => false,
    }
}

fn is_hard_excluded(
    path: &Path,
    relative_path: &str,
    db_identity: &FileIdentity<'_>,
    exclusions: &DiscoveryExclusions,
) -> (bool, Option<fs::Metadata>) {
    let (same_file, metadata) = db_identity.matches(path);
    (
        same_file
            || exclusions.excludes(path)
            || relative_path
                .split('/')
                .any(|component| HARD_EXCLUDE_DIRS.contains(&component))
            || HARD_EXCLUDE_SUFFIXES
                .iter()
                .any(|suffix| relative_path.ends_with(suffix)),
        metadata,
    )
}

const SQLITE_SIDECAR_SUFFIXES: &[&str] = &["-wal", "-shm", "-journal"];

fn sqlite_sidecar_paths(db_path: &Path) -> Vec<PathBuf> {
    SQLITE_SIDECAR_SUFFIXES
        .iter()
        .map(|suffix| {
            let mut sidecar = db_path.to_path_buf().into_os_string();
            sidecar.push(suffix);
            PathBuf::from(sidecar)
        })
        .collect()
}

/// Directory names discovery refuses before any ignore file is consulted. An
/// ignore file cannot whitelist one back, so consumers can pre-filter with this
/// set. Published through `languages --json` by way of [`crate::limits`].
pub const HARD_EXCLUDE_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".julie",
    ".code-kb",
    ".memories",
    ".worktrees",
    "worktrees",
    ".claude",
    ".venv",
    "venv",
    ".env",
    ".tox",
    ".vs",
    "node_modules",
    "vendor",
    "target",
    "dist",
    "build",
    ".cache",
    // .NET build artifacts. `bin` is deliberately absent: many ecosystems keep real tracked
    // source under bin/, and a hard exclude cannot be whitelisted back the way ignore files can.
    "obj",
    "TestResults",
    ".idea",
    ".vscode",
];

/// Generated and bundled file suffixes discovery refuses before any ignore file
/// is consulted. Matched against the root-relative path, so a suffix may span
/// more than one extension. Published through `languages --json` by way of
/// [`crate::limits`].
pub const HARD_EXCLUDE_SUFFIXES: &[&str] = &[
    ".min.js",
    ".bundle.js",
    ".generated.js",
    ".generated.jsx",
    ".generated.ts",
    ".generated.tsx",
    ".generated.d.ts",
];

fn is_oversized_source_file(path: &Path, metadata: Option<&fs::Metadata>) -> bool {
    metadata
        .map(|metadata| metadata.len() > MAX_SOURCE_FILE_BYTES as u64)
        .unwrap_or_else(|| {
            candidate_metadata(path)
                .map(|metadata| metadata.len() > MAX_SOURCE_FILE_BYTES as u64)
                .unwrap_or(false)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn generated_typescript_is_hard_excluded() {
        let fixture = DiscoveryFixture::new();
        let generated = fixture.write(
            "src/config/schema.generated.ts",
            "export const schema = {};\n",
        );
        let selection = fixture.policy().select_file(&generated);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded
            }
        );
    }

    #[test]
    fn oversized_javascript_is_skipped_as_slow_file() {
        let fixture = DiscoveryFixture::new();
        let oversized = fixture.write(
            "assets/viewer-runtime.js",
            &"x".repeat(MAX_SOURCE_FILE_BYTES + 1),
        );
        let selection = fixture.policy().select_file(&oversized);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::Oversized
            }
        );
    }

    #[test]
    fn discover_keeps_unsupported_extension_targets_for_the_change_journal() {
        let fixture = DiscoveryFixture::new();
        let snapshot = fixture.write("src/__snapshots__/view.snap", "exports[`view`] = `x`;\n");
        let summary = fixture.policy().discover();

        assert_eq!(
            summary
                .unsupported_targets
                .iter()
                .map(|target| target.root_relative_path.as_str())
                .collect::<Vec<_>>(),
            vec![snapshot.root_relative_path.as_str()]
        );
    }

    #[test]
    fn discover_leaves_ignored_and_hard_excluded_files_out_of_unsupported_targets() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".gitignore", "notes.bin\n");
        let ignored = fixture.write("notes.bin", "ignored\n");
        let generated = fixture.write("src/schema.generated.ts", "export const schema = {};\n");
        let summary = fixture.policy().discover();

        for excluded in [&ignored, &generated] {
            assert!(
                summary
                    .unsupported_targets
                    .iter()
                    .all(|target| target.root_relative_path != excluded.root_relative_path),
                "expected {} to stay out of unsupported_targets, got: {:?}",
                excluded.root_relative_path,
                summary.unsupported_targets
            );
        }
    }

    #[test]
    fn discover_leaves_the_artifacts_own_sqlite_sidecars_out_of_unsupported_targets() {
        let fixture = DiscoveryFixture::new();
        fixture.write("artifact.sqlite-wal", "wal");
        fixture.write("artifact.sqlite-shm", "shm");
        fixture.write("artifact.sqlite-journal", "journal");
        let policy = fixture.policy_with_sqlite_sidecars_visible();
        let summary = policy.discover();

        assert_eq!(summary.unsupported_files, 3);
        assert_eq!(summary.unsupported_targets, Vec::new());
    }

    #[test]
    fn discover_leaves_oversized_files_out_of_unsupported_targets() {
        let fixture = DiscoveryFixture::new();
        fixture.write("src/huge.rs", &"x".repeat(MAX_SOURCE_FILE_BYTES + 1));
        let summary = fixture.policy().discover();

        assert_eq!(summary.unsupported_targets, Vec::new());
    }

    #[test]
    fn discover_leaves_oversized_unsupported_files_out_of_unsupported_targets() {
        let fixture = DiscoveryFixture::new();
        fixture.write("assets/capture.bin", &"x".repeat(MAX_SOURCE_FILE_BYTES + 1));
        let summary = fixture.policy().discover();

        assert_eq!(summary.unsupported_targets, Vec::new());
    }

    #[test]
    fn discover_records_slow_file_skip_for_oversized_source_file() {
        let fixture = DiscoveryFixture::new();
        let oversized = fixture.write("src/huge.rs", &"x".repeat(MAX_SOURCE_FILE_BYTES + 1));
        let summary = fixture.policy().discover();

        assert!(
            summary
                .slow_file_skips
                .iter()
                .any(|skip| skip.root_relative_path == oversized.root_relative_path),
            "expected a slow_file_skips entry for {}, got: {:?}",
            oversized.root_relative_path,
            summary.slow_file_skips
        );
        assert_eq!(summary.unsupported_files, 1);
    }

    #[test]
    fn discover_records_slow_file_skip_for_oversized_qmltypes_file() {
        let fixture = DiscoveryFixture::new();
        let oversized = fixture.write(
            "src/QtQuick.qmltypes",
            &"x".repeat(MAX_SOURCE_FILE_BYTES + 1),
        );
        let selection = fixture.policy().select_file(&oversized);
        let summary = fixture.policy().discover();

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::Oversized
            }
        );
        assert!(
            summary
                .slow_file_skips
                .iter()
                .any(|skip| skip.root_relative_path == oversized.root_relative_path),
            "expected a slow_file_skips entry for {}, got: {:?}",
            oversized.root_relative_path,
            summary.slow_file_skips
        );
        assert!(
            summary
                .supported_files
                .iter()
                .all(|file| file.root_relative_path != oversized.root_relative_path)
        );
    }

    #[test]
    fn discover_selects_qmltypes_file_at_the_source_limit() {
        let fixture = DiscoveryFixture::new();
        let at_limit = fixture.write("src/QtQuick.qmltypes", &"x".repeat(MAX_SOURCE_FILE_BYTES));
        let selection = fixture.policy().select_file(&at_limit);
        let summary = fixture.policy().discover();

        assert_eq!(
            selection,
            FileSelection::Supported {
                language: "qml".to_string()
            }
        );
        assert!(
            summary
                .supported_files
                .iter()
                .any(|file| file.root_relative_path == at_limit.root_relative_path)
        );
        assert!(
            summary
                .slow_file_skips
                .iter()
                .all(|skip| skip.root_relative_path != at_limit.root_relative_path)
        );
    }

    #[test]
    fn discover_selects_exact_qmldir_basename_but_rejects_other_extensionless_files() {
        let fixture = DiscoveryFixture::new();
        let qmldir = fixture.write("src/qmldir", "module Example.Module\n");
        let readme = fixture.write("src/README", "not source\n");
        let policy = fixture.policy();

        assert_eq!(
            policy.select_file(&qmldir),
            FileSelection::Supported {
                language: "qmldir".to_string()
            }
        );
        assert_eq!(
            policy.select_file(&readme),
            FileSelection::Unsupported {
                reason: UnsupportedReason::UnsupportedExtension
            }
        );
    }

    #[test]
    fn discover_selects_go_mod_by_exact_basename_only() {
        let fixture = DiscoveryFixture::new();
        let policy = fixture.policy();
        for path in ["go.mod", "tools/go.mod"] {
            let target = fixture.write(path, "module example.com/app\n");
            assert_eq!(
                policy.select_file(&target),
                FileSelection::Supported {
                    language: "gomod".to_string()
                },
                "{path}"
            );
        }
        for path in ["go.work", "deps.mod"] {
            let target = fixture.write(path, "module example.com/app\n");
            assert_eq!(
                policy.select_file(&target),
                FileSelection::Unsupported {
                    reason: UnsupportedReason::UnsupportedExtension
                },
                "{path}"
            );
        }
    }

    #[test]
    fn discover_selects_go_sum_by_exact_basename_only() {
        let fixture = DiscoveryFixture::new();
        let policy = fixture.policy();
        for path in ["go.sum", "tools/go.sum", "GO.SUM"] {
            let target = fixture.write(path, "example.com/a v1.0.0 h1:x=\n");
            assert_eq!(
                policy.select_file(&target),
                FileSelection::Supported {
                    language: "gosum".to_string()
                },
                "{path}"
            );
        }
        for path in ["go.work.sum", "deps.sum"] {
            let target = fixture.write(path, "example.com/a v1.0.0 h1:x=\n");
            assert_eq!(
                policy.select_file(&target),
                FileSelection::Unsupported {
                    reason: UnsupportedReason::UnsupportedExtension
                },
                "{path}"
            );
        }
    }

    #[test]
    fn discover_selects_ruby_build_files_by_basename_and_extension() {
        let fixture = DiscoveryFixture::new();
        let ruby = FileSelection::Supported {
            language: "ruby".to_string(),
        };
        let policy = fixture.policy();
        for path in [
            "Gemfile",
            "Rakefile",
            "config.ru",
            "lib/tasks/seed.rake",
            "widget.gemspec",
            "app/views/users/show.json.jbuilder",
            "tools/Guardfile",
        ] {
            let target = fixture.write(path, "source 'https://rubygems.org'\n");
            assert_eq!(policy.select_file(&target), ruby, "{path}");
        }
        let lowercase = fixture.write("docs/gemfile", "not ruby\n");
        assert_eq!(
            policy.select_file(&lowercase),
            FileSelection::Unsupported {
                reason: UnsupportedReason::UnsupportedExtension
            }
        );
    }

    #[test]
    fn discover_selects_xml_config_files_by_their_leading_text() {
        let fixture = DiscoveryFixture::new();
        let web = fixture.write(
            "src/Web.config",
            "\u{feff}<?xml version=\"1.0\"?>\n<configuration/>\n",
        );
        let app = fixture.write("src/App.Release.config", "\n  <configuration/>\n");
        let other = fixture.write("src/tool.config", "key = value\n");
        let policy = fixture.policy();

        for target in [&web, &app] {
            assert_eq!(
                policy.select_file(target),
                FileSelection::Supported {
                    language: "xml".to_string()
                }
            );
        }
        assert_eq!(
            policy.select_file(&other),
            FileSelection::Unsupported {
                reason: UnsupportedReason::UnsupportedExtension
            }
        );
    }

    #[test]
    fn discover_selects_r_package_namespace_files_by_exact_name() {
        let fixture = DiscoveryFixture::new();
        let namespace = fixture.write("pkg/NAMESPACE", "export(add_one)\n");
        let lowercase = fixture.write("other/namespace", "export(add_one)\n");
        let policy = fixture.policy();

        assert_eq!(
            policy.select_file(&namespace),
            FileSelection::Supported {
                language: "r".to_string()
            }
        );
        assert_eq!(
            policy.select_file(&lowercase),
            FileSelection::Unsupported {
                reason: UnsupportedReason::UnsupportedExtension
            }
        );
    }

    #[test]
    fn discover_selects_bats_shell_dotfiles_and_shell_shebang_scripts_as_bash() {
        let fixture = DiscoveryFixture::new();
        let bash = FileSelection::Supported {
            language: "bash".to_string(),
        };
        let policy = fixture.policy();
        for (path, content) in [
            ("test/deploy.bats", "@test \"ok\" {\n}\n"),
            ("bin/gesso", "#!/bin/bash\nset -e\n"),
            ("bin/env-sh", "#!/usr/bin/env sh\necho hi\n"),
            ("home/.bashrc", "alias ll='ls -l'\n"),
        ] {
            let target = fixture.write(path, content);
            assert_eq!(policy.select_file(&target), bash, "{path}");
        }
        for (path, content) in [
            ("bin/tool", "#!/usr/bin/env python3\nprint(1)\n"),
            ("src/LICENSE", "MIT\n"),
        ] {
            let target = fixture.write(path, content);
            assert_eq!(
                policy.select_file(&target),
                FileSelection::Unsupported {
                    reason: UnsupportedReason::UnsupportedExtension
                },
                "{path}"
            );
        }
    }

    /// Whether the filesystem holding `dir` accepts a file or directory name
    /// that is not valid UTF-8. macOS APFS rejects those names with `EILSEQ`,
    /// so the property this test covers is only observable where the
    /// filesystem allows raw bytes. Mirrors `paths::ignores_case`, which skips
    /// the same way on a filesystem that is case-sensitive.
    #[cfg(unix)]
    fn allows_non_utf8_names(dir: &Path) -> bool {
        const MACOS_EILSEQ: i32 = 92;
        match fs::create_dir_all(dir) {
            Ok(()) => true,
            Err(error)
                if !cfg!(target_os = "macos") || error.raw_os_error() != Some(MACOS_EILSEQ) =>
            {
                panic!("{} could not be created: {error}", dir.display())
            }
            Err(error) => {
                eprintln!(
                    "skipping invalid-UTF-8 path case: {} does not accept non-UTF-8 names: {error}",
                    dir.display()
                );
                false
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn select_file_handles_supported_files_under_invalid_utf8_parent_components() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let fixture = DiscoveryFixture::new();
        let parent = fixture
            .root()
            .join(OsString::from_vec(vec![b'm', 0xff, b'd']));
        if !allows_non_utf8_names(&parent) {
            return;
        }
        let policy = fixture.policy();
        for (name, root_relative_path, expected) in [
            ("Widget.QML", "src/Widget.QML", "qml"),
            ("qmldir", "src/qmldir", "qmldir"),
        ] {
            let absolute_path = parent.join(name);
            fs::write(&absolute_path, "source\n").unwrap();
            assert_eq!(
                policy.select_file(&FileTarget {
                    absolute_path,
                    root_relative_path: root_relative_path.to_string(),
                }),
                FileSelection::Supported {
                    language: expected.to_string()
                }
            );
        }
        let readme = parent.join("README");
        fs::write(&readme, "not source\n").unwrap();
        assert_eq!(
            policy.select_file(&FileTarget {
                absolute_path: readme,
                root_relative_path: "src/README".to_string(),
            }),
            FileSelection::Unsupported {
                reason: UnsupportedReason::UnsupportedExtension
            }
        );
    }

    #[test]
    fn vendor_directory_is_hard_excluded() {
        let fixture = DiscoveryFixture::new();
        let vendored = fixture.write("vendor/pkg/index.rs", "pub fn vendored() {}\n");
        let selection = fixture.policy().select_file(&vendored);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded
            }
        );
    }

    #[test]
    fn dotnet_test_results_directory_is_hard_excluded() {
        let fixture = DiscoveryFixture::new();
        let artifact = fixture.write("tests/TestResults/CoverageHelper.cs", "public class C {}\n");
        let selection = fixture.policy().select_file(&artifact);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded
            }
        );
    }

    #[test]
    fn dotnet_obj_directory_is_hard_excluded() {
        let fixture = DiscoveryFixture::new();
        let generated = fixture.write(
            "src/App/obj/Debug/net10.0/App.AssemblyInfo.cs",
            "[assembly: System.Reflection.AssemblyTitleAttribute(\"App\")]\n",
        );
        let selection = fixture.policy().select_file(&generated);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded
            }
        );
    }

    #[test]
    fn nested_workspace_inherits_git_root_gitignore() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        let workspace = repo.join("packages").join("app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(workspace.join("private_data")).unwrap();
        fs::write(repo.join(".gitignore"), "private_data/\n").unwrap();
        let ignored_path = workspace.join("private_data").join("secret.rs");
        fs::write(&ignored_path, "pub fn secret() {}\n").unwrap();

        let policy =
            DiscoveryPolicy::build(&workspace, &workspace.join("artifact.sqlite"), &[]).unwrap();
        let selection = policy.select_file(&FileTarget {
            absolute_path: ignored_path,
            root_relative_path: "private_data/secret.rs".to_string(),
        });

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn nested_workspace_inherits_git_root_gitignore_when_git_metadata_is_file() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        let workspace = repo.join("packages").join("app");
        fs::create_dir_all(repo.join(".git-dir")).unwrap();
        fs::create_dir_all(workspace.join("private_data")).unwrap();
        fs::write(repo.join(".git"), "gitdir: .git-dir\n").unwrap();
        fs::write(repo.join(".gitignore"), "private_data/\n").unwrap();
        let ignored_path = workspace.join("private_data").join("secret.rs");
        fs::write(&ignored_path, "pub fn secret() {}\n").unwrap();

        let policy =
            DiscoveryPolicy::build(&workspace, &workspace.join("artifact.sqlite"), &[]).unwrap();
        let selection = policy.select_file(&FileTarget {
            absolute_path: ignored_path,
            root_relative_path: "private_data/secret.rs".to_string(),
        });

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn root_julieignore_is_honored() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".julieignore", "*.tm.jsonl\n");
        let target = fixture.write("i18n/de.tm.jsonl", "{\"key\": \"value\"}\n");
        let selection = fixture.policy().select_file(&target);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn nested_julieignore_is_honored() {
        let fixture = DiscoveryFixture::new();
        fixture.write("ui/.julieignore", "*.tm.jsonl\n");
        let target = fixture.write("ui/i18n/de.tm.jsonl", "{\"key\": \"value\"}\n");
        let selection = fixture.policy().select_file(&target);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn nested_gitignore_patterns_are_relative_to_their_directory() {
        let fixture = DiscoveryFixture::new();
        fixture.write("ui/.gitignore", "i18n/\n");
        let inside = fixture.write("ui/i18n/de.tm.jsonl", "{\"key\": \"value\"}\n");
        let outside = fixture.write("docs/i18n/guide.md", "# Guide\n");

        let policy = fixture.policy();
        assert_eq!(
            policy.select_file(&inside),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
        assert!(matches!(
            policy.select_file(&outside),
            FileSelection::Supported { .. }
        ));
    }

    #[test]
    fn nested_julieignore_patterns_are_relative_to_their_directory() {
        let fixture = DiscoveryFixture::new();
        fixture.write("ui/.julieignore", "i18n/\n");
        let inside = fixture.write("ui/i18n/de.tm.jsonl", "{\"key\": \"value\"}\n");
        let outside = fixture.write("docs/i18n/guide.md", "# Guide\n");

        let policy = fixture.policy();
        assert_eq!(
            policy.select_file(&inside),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
        assert!(matches!(
            policy.select_file(&outside),
            FileSelection::Supported { .. }
        ));
    }

    #[test]
    fn julieignore_overrides_gitignore_in_same_directory() {
        let fixture = DiscoveryFixture::new();
        fixture.write("ui/.gitignore", "*.tm.jsonl\n");
        fixture.write("ui/.julieignore", "!de.tm.jsonl\n");
        let target = fixture.write("ui/de.tm.jsonl", "{\"key\": \"value\"}\n");

        assert!(matches!(
            fixture.policy().select_file(&target),
            FileSelection::Supported { .. }
        ));
    }

    #[test]
    fn nested_whitelist_overrides_root_ignore() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".julieignore", "*.tm.jsonl\n");
        fixture.write("ui/.julieignore", "!de.tm.jsonl\n");
        let kept = fixture.write("ui/de.tm.jsonl", "{\"key\": \"value\"}\n");
        let dropped = fixture.write("docs/fr.tm.jsonl", "{\"key\": \"value\"}\n");

        let policy = fixture.policy();
        assert!(matches!(
            policy.select_file(&kept),
            FileSelection::Supported { .. }
        ));
        assert_eq!(
            policy.select_file(&dropped),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn whitelist_cannot_reinclude_under_ignored_directory() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".gitignore", "ui/\n");
        fixture.write("ui/.julieignore", "!keep.ts\n");
        let target = fixture.write("ui/keep.ts", "export const keep = 1;\n");

        assert_eq!(
            fixture.policy().select_file(&target),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn nested_directory_whitelist_does_not_override_file_rule() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".julieignore", "*.gen.ts\n");
        fixture.write("ui/.gitignore", "!keep/\n");
        let target = fixture.write("ui/keep/app.gen.ts", "export const app = 1;\n");

        assert_eq!(
            fixture.policy().select_file(&target),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn ignore_file_excludes_win_over_nested_whitelist() {
        let fixture = DiscoveryFixture::new();
        fixture.write("ui/.julieignore", "!de.tm.jsonl\n");
        let target = fixture.write("ui/de.tm.jsonl", "{\"key\": \"value\"}\n");

        let policy = fixture.policy_with_ignore_lines("*.tm.jsonl\n");
        assert_eq!(
            policy.select_file(&target),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn ignore_file_whitelist_wins_over_in_tree_ignore() {
        let fixture = DiscoveryFixture::new();
        fixture.write("ui/.gitignore", "*.gen.ts\n");
        let target = fixture.write("ui/special.gen.ts", "export const special = 1;\n");

        let policy = fixture.policy_with_ignore_lines("!special.gen.ts\n");
        assert!(matches!(
            policy.select_file(&target),
            FileSelection::Supported { .. }
        ));
    }

    #[test]
    fn ignore_file_whitelist_wins_over_root_ignore() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".gitignore", "secrets/\n");
        let target = fixture.write("secrets/key.ts", "export const key = 1;\n");

        let policy = fixture.policy_with_ignore_lines("!secrets/\n");
        assert!(matches!(
            policy.select_file(&target),
            FileSelection::Supported { .. }
        ));
    }

    #[test]
    fn ancestor_gitignore_anchored_patterns_apply_relative_to_ancestor() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        let workspace = repo.join("sub");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(workspace.join("docs")).unwrap();
        fs::create_dir_all(workspace.join("cache")).unwrap();
        fs::write(repo.join(".gitignore"), "/docs\nsub/cache/\n").unwrap();
        let docs_path = workspace.join("docs").join("page.rs");
        let cache_path = workspace.join("cache").join("entry.rs");
        fs::write(&docs_path, "pub fn page() {}\n").unwrap();
        fs::write(&cache_path, "pub fn entry() {}\n").unwrap();

        let policy =
            DiscoveryPolicy::build(&workspace, &workspace.join("artifact.sqlite"), &[]).unwrap();
        assert!(matches!(
            policy.select_file(&FileTarget {
                absolute_path: docs_path,
                root_relative_path: "docs/page.rs".to_string(),
            }),
            FileSelection::Supported { .. }
        ));
        assert_eq!(
            policy.select_file(&FileTarget {
                absolute_path: cache_path,
                root_relative_path: "cache/entry.rs".to_string(),
            }),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn ignore_files_in_dot_directories_are_honored() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".devcontainer/.gitignore", "cache/\n");
        let target = fixture.write(".devcontainer/cache/tool.ts", "export const tool = 1;\n");

        assert_eq!(
            fixture.policy().select_file(&target),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[test]
    fn deeply_nested_ignore_files_are_honored() {
        let fixture = DiscoveryFixture::new();
        let dir = "a/b/c/d/e/f/g/h/i";
        fixture.write(&format!("{dir}/.gitignore"), "*.gen.rs\n");
        let target = fixture.write(&format!("{dir}/skip.gen.rs"), "pub fn skip() {}\n");

        assert_eq!(
            fixture.policy().select_file(&target),
            FileSelection::Unsupported {
                reason: UnsupportedReason::Ignored
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_nested_ignore_file_is_reported() {
        use std::os::unix::fs::PermissionsExt;

        let fixture = DiscoveryFixture::new();
        let ignore_file = fixture.write("ui/.gitignore", "*.gen.ts\n");
        fs::set_permissions(
            &ignore_file.absolute_path,
            fs::Permissions::from_mode(0o000),
        )
        .unwrap();

        let summary = fixture.policy().discover();
        fs::set_permissions(
            &ignore_file.absolute_path,
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(
            summary
                .errors
                .iter()
                .any(|error| error.message.contains("ignore file")),
            "expected an ignore-file warning in discovery errors, got: {:?}",
            summary.errors
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_directories_are_not_traversed_for_ignore_files() {
        let fixture = DiscoveryFixture::new();
        fixture.write("real/code.rs", "pub fn code() {}\n");
        std::os::unix::fs::symlink(fixture.root(), fixture.root().join("loop")).unwrap();

        let summary = fixture.policy().discover();
        assert_eq!(summary.supported_files.len(), 1);
    }

    #[test]
    fn a_progress_file_inside_the_root_is_hard_excluded() {
        let fixture = DiscoveryFixture::new();
        fixture.write("src/code.rs", "pub fn code() {}\n");
        let progress = fixture.write("scan.jsonl", "{\"phase\":\"discovery\"}\n");

        let with_exclusion = fixture
            .policy_excluding(DiscoveryExclusions {
                progress_path: Some(progress.absolute_path.clone()),
                ..DiscoveryExclusions::default()
            })
            .discover();
        assert_eq!(with_exclusion.supported_files.len(), 1);
        assert_eq!(
            with_exclusion.unsupported_files, 0,
            "the progress file must not be counted at all"
        );

        let without_exclusion = fixture.policy().discover();
        assert_eq!(
            without_exclusion.supported_files.len(),
            2,
            "the exclusion, not the extension, is what keeps the progress file out"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_artifact_reached_through_another_directory_spelling_is_hard_excluded() {
        let fixture = DiscoveryFixture::new();
        let artifact = fixture.write("data/index.rs", "not source\n");
        let alias = fixture.temp.path().join("alias");
        std::os::unix::fs::symlink(fixture.root().join("data"), &alias).unwrap();
        let policy = DiscoveryPolicy::build(fixture.root(), &alias.join("index.rs"), &[]).unwrap();

        assert_eq!(
            policy.select_file(&artifact),
            FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded
            }
        );
        assert!(policy.discover().supported_files.is_empty());
    }

    #[test]
    fn discovery_opens_the_artifact_identity_once_for_repeated_basenames() {
        let fixture = DiscoveryFixture::new();
        let artifact = fixture.temp.path().join("index.rs");
        fs::write(&artifact, "artifact").unwrap();
        for index in 0..8 {
            fixture.write(&format!("src/{index}/index.rs"), "fn source() {}\n");
        }
        let policy = DiscoveryPolicy::build(fixture.root(), &artifact, &[]).unwrap();
        IDENTITY_HANDLE_OPENS.with(|count| count.set(0));

        let summary = policy.discover();

        assert_eq!(summary.supported_files.len(), 8);
        let opens = IDENTITY_HANDLE_OPENS.with(|count| count.get());
        assert!(opens > 0);
        let limit = if cfg!(unix) { 1 } else { 9 };
        assert!(
            opens <= limit,
            "identity checks opened {opens} handles for 8 files"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_basename_collision_reads_candidate_metadata_once_for_identity_and_size() {
        let fixture = DiscoveryFixture::new();
        let artifact = fixture.temp.path().join("index.rs");
        fs::write(&artifact, "artifact").unwrap();
        let target = fixture.write("src/index.rs", "fn source() {}\n");
        let policy = DiscoveryPolicy::build(fixture.root(), &artifact, &[]).unwrap();
        CANDIDATE_METADATA_READS.with(|count| count.set(0));

        assert_eq!(
            policy.select_file(&target),
            FileSelection::Supported {
                language: "rust".to_string()
            }
        );

        let reads = CANDIDATE_METADATA_READS.with(|count| count.get());
        assert_eq!(reads, 1);
    }

    #[test]
    fn ignored_and_generated_files_skip_candidate_metadata_reads() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".gitignore", "ignored.rs\n");
        let artifact = fixture.temp.path().join("index.rs");
        fs::write(&artifact, "artifact").unwrap();
        let ignored = fixture.write("src/ignored.rs", "fn ignored() {}\n");
        let generated = fixture.write("src/schema.generated.ts", "export const schema = {};\n");
        let policy = DiscoveryPolicy::build(fixture.root(), &artifact, &[]).unwrap();

        for (target, reason) in [
            (&ignored, UnsupportedReason::Ignored),
            (&generated, UnsupportedReason::HardExcluded),
        ] {
            CANDIDATE_METADATA_READS.with(|count| count.set(0));
            assert_eq!(
                policy.select_file(target),
                FileSelection::Unsupported { reason }
            );
            assert_eq!(CANDIDATE_METADATA_READS.with(|count| count.get()), 0);
        }
    }

    #[test]
    fn discovery_refreshes_artifact_identity_after_replacement() {
        let fixture = DiscoveryFixture::new();
        let artifact = fixture.temp.path().join("index.rs");
        fs::write(&artifact, "artifact").unwrap();
        let link = fixture.root().join("index.rs");
        if fs::hard_link(&artifact, &link).is_err() {
            eprintln!("skipping: filesystem does not support hard links");
            return;
        }
        let policy = DiscoveryPolicy::build(fixture.root(), &artifact, &[]).unwrap();

        assert!(policy.discover().supported_files.is_empty());
        fs::rename(&artifact, fixture.temp.path().join("previous.rs")).unwrap();
        fs::write(&artifact, "replacement").unwrap();

        let summary = policy.discover();
        assert_eq!(summary.supported_files.len(), 1);
        assert_eq!(summary.supported_files[0].root_relative_path, "index.rs");
    }

    #[test]
    fn discovery_opens_each_sidecar_identity_once_for_repeated_basenames() {
        let fixture = DiscoveryFixture::new();
        let artifact = fixture.temp.path().join("artifact.sqlite");
        fs::write(&artifact, "artifact").unwrap();
        for suffix in SQLITE_SIDECAR_SUFFIXES {
            fs::write(crate::paths::artifact_sidecar(&artifact, suffix), "sidecar").unwrap();
            for index in 0..8 {
                fixture.write(
                    &format!("data/{index}/artifact.sqlite{suffix}"),
                    "other file",
                );
            }
        }
        let policy = fixture.policy_with_sqlite_sidecars_visible_at(&artifact);
        IDENTITY_HANDLE_OPENS.with(|count| count.set(0));

        let summary = policy.discover();

        assert_eq!(summary.unsupported_targets.len(), 24);
        let opens = IDENTITY_HANDLE_OPENS.with(|count| count.get());
        let limit = if cfg!(unix) { 3 } else { 27 };
        assert!(opens >= 3);
        assert!(
            opens <= limit,
            "identity checks opened {opens} handles for 24 files"
        );
    }

    #[test]
    fn discovery_excludes_sidecars_created_after_the_policy() {
        let fixture = DiscoveryFixture::new();
        let artifact_directory = TempDir::new().unwrap();
        let artifact = artifact_directory.path().join("artifact.sqlite");
        fs::write(&artifact, "artifact").unwrap();
        let policy = fixture.policy_with_sqlite_sidecars_visible_at(&artifact);
        assert!(policy.discover().unsupported_targets.is_empty());
        let sidecar = crate::paths::artifact_sidecar(&artifact, "-wal");
        fs::write(&sidecar, "sidecar").unwrap();
        let candidate = fixture.root().join("artifact.sqlite-wal");
        if let Err(error) = fs::hard_link(&sidecar, &candidate) {
            eprintln!("skipping: hard links are unavailable: {error}");
            return;
        }

        let target = FileTarget {
            absolute_path: candidate,
            root_relative_path: "artifact.sqlite-wal".to_string(),
        };
        assert_eq!(
            policy.select_file(&target),
            FileSelection::Unsupported {
                reason: UnsupportedReason::UnsupportedExtension
            }
        );
        let summary = policy.discover();
        assert_eq!(summary.unsupported_files, 1);
        assert!(summary.unsupported_targets.is_empty());
        drop(policy);
        fs::remove_file(&sidecar).unwrap();
    }

    #[test]
    fn a_hard_link_to_the_artifact_under_another_name_is_not_probed_for_identity() {
        let fixture = DiscoveryFixture::new();
        fixture.write("artifact.sqlite", "not source\n");
        let link = fixture.root().join("linked.rs");
        if fs::hard_link(fixture.root().join("artifact.sqlite"), &link).is_err() {
            eprintln!("skipping: filesystem does not support hard links");
            return;
        }

        let summary = fixture.policy().discover();

        assert_eq!(summary.supported_files.len(), 1);
        assert_eq!(summary.supported_files[0].root_relative_path, "linked.rs");
    }

    #[test]
    fn selecting_the_progress_file_directly_reports_it_as_hard_excluded() {
        let fixture = DiscoveryFixture::new();
        let progress = fixture.write("scan.jsonl", "{\"phase\":\"discovery\"}\n");

        let selection = fixture
            .policy_excluding(DiscoveryExclusions {
                progress_path: Some(progress.absolute_path.clone()),
                ..DiscoveryExclusions::default()
            })
            .select_file(&progress);

        assert_eq!(
            selection,
            FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded
            }
        );
    }

    #[test]
    fn a_spool_directory_inside_the_root_is_skipped_whole() {
        let fixture = DiscoveryFixture::new();
        fixture.write("src/code.rs", "pub fn code() {}\n");
        let spool = fixture.write(
            "spools/julie-extract-scan-owned-spool-7-9.jsonl",
            "{\"path\":\"src/code.rs\"}\n",
        );
        fixture.write("spools/julie-extract-scan-owned-spool-7-9.jsonl.lock", "");

        let excluded = fixture
            .policy_excluding(DiscoveryExclusions {
                spool_dir: Some(fixture.root().join("spools")),
                ..DiscoveryExclusions::default()
            })
            .discover();
        assert_eq!(excluded.supported_files.len(), 1);
        assert_eq!(
            excluded.unsupported_files, 0,
            "a skipped spool directory must not be counted at all"
        );

        let without_exclusion = fixture.policy().discover();
        assert_eq!(
            without_exclusion.supported_files.len(),
            2,
            "jsonl is a supported extension, so only the exclusion keeps a spool out"
        );
        assert_eq!(
            fixture
                .policy_excluding(DiscoveryExclusions {
                    spool_dir: Some(fixture.root().join("spools")),
                    ..DiscoveryExclusions::default()
                })
                .select_file(&spool),
            FileSelection::Unsupported {
                reason: UnsupportedReason::HardExcluded
            }
        );
    }

    #[test]
    fn a_spool_directory_that_is_the_root_still_keeps_spool_files_out() {
        let fixture = DiscoveryFixture::new();
        fixture.write("code.rs", "pub fn code() {}\n");
        fixture.write("julie-extract-scan-owned-spool-7-9.jsonl", "{}\n");
        fixture.write("julie-extract-scan-owned-spool-7-9.jsonl.lock", "");
        fixture.write("julie-extract-scan-spool-7-9.jsonl", "{}\n");

        let summary = fixture
            .policy_excluding(DiscoveryExclusions {
                spool_dir: Some(fixture.root().to_path_buf()),
                ..DiscoveryExclusions::default()
            })
            .discover();

        assert_eq!(summary.supported_files.len(), 1);
        assert_eq!(summary.unsupported_files, 0);
    }

    #[test]
    fn a_spool_shaped_file_outside_the_spool_directory_is_still_scanned() {
        let fixture = DiscoveryFixture::new();
        fixture.write("src/julie-extract-scan-owned-spool-7-9.jsonl", "{}\n");

        let summary = fixture
            .policy_excluding(DiscoveryExclusions {
                spool_dir: Some(fixture.root().join("spools")),
                ..DiscoveryExclusions::default()
            })
            .discover();

        assert_eq!(
            summary.supported_files.len(),
            1,
            "the name shape only suppresses files the scan itself could have written"
        );
    }

    #[test]
    fn discover_carries_detected_language_for_supported_targets() {
        let fixture = DiscoveryFixture::new();
        fixture.write("src/lib.rs", "pub fn lib() {}\n");
        fixture.write("src/app.py", "def app(): pass\n");
        fixture.write("src/index.ts", "export const x = 1;\n");
        let summary = fixture.policy().discover();

        let pairs: Vec<(&str, &str)> = summary
            .supported_targets
            .iter()
            .map(|target| (target.root_relative_path.as_str(), target.language.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("src/app.py", "python"),
                ("src/index.ts", "typescript"),
                ("src/lib.rs", "rust"),
            ]
        );
    }

    #[test]
    fn supported_target_derefs_and_converts_to_file_target() {
        let target = FileTarget {
            absolute_path: PathBuf::from("/test/path.rs"),
            root_relative_path: "path.rs".to_string(),
        };
        let supported = SupportedTarget::new(target.clone(), "rust");
        assert_eq!(supported.root_relative_path, "path.rs");
        assert_eq!(supported.absolute_path, PathBuf::from("/test/path.rs"));
        assert_eq!(supported.target, target);
        assert_eq!(supported.language, "rust");
        let into_target: FileTarget = supported.into();
        assert_eq!(into_target, target);
    }

    #[test]
    fn build_for_file_matches_full_build_without_loading_unrelated_sibling_scopes() {
        let fixture = DiscoveryFixture::new();
        fixture.write(".gitignore", "*.tmp\n");
        fixture.write("src/nested/.gitignore", "ignored.rs\n!kept.rs\n");
        fixture.write("unrelated/deep/.gitignore", "*.rs\n");
        let kept = fixture.write("src/nested/kept.rs", "fn kept() {}\n");
        let ignored = fixture.write("src/nested/ignored.rs", "fn ignored() {}\n");
        let outside = fixture.write("src/other.rs", "fn other() {}\n");

        let full = fixture.policy();
        for target in [&kept, &ignored, &outside] {
            let scoped = DiscoveryPolicy::build_for_file(
                fixture.root(),
                &fixture.root().join("artifact.sqlite"),
                &[],
                &target.absolute_path,
            )
            .unwrap();
            assert_eq!(scoped.select_file(target), full.select_file(target));
            assert!(
                scoped
                    .scopes
                    .iter()
                    .all(|(dir, _)| !dir.ends_with("unrelated/deep")),
                "build_for_file must not walk unrelated sibling directories"
            );
        }
    }

    #[test]
    fn discover_supported_targets_matches_supported_files_and_carries_language() {
        let fixture = DiscoveryFixture::new();
        fixture.write("src/main.rs", "fn main() {}\n");
        fixture.write("src/util.py", "x = 1\n");
        fixture.write("notes.txt", "text\n");

        let summary = fixture.policy().discover();
        assert_eq!(summary.supported_targets.len(), 2);
        assert_eq!(summary.supported_files.len(), 2);
        for (target, file) in summary
            .supported_targets
            .iter()
            .zip(&summary.supported_files)
        {
            assert_eq!(&target.target, file);
            assert_eq!(target.root_relative_path, file.root_relative_path);
        }
        assert_eq!(summary.supported_targets[0].language, "rust");
        assert_eq!(summary.supported_targets[1].language, "python");
    }

    #[test]
    fn discover_honors_mixed_case_nested_gitignore_when_filesystem_is_case_insensitive() {
        let fixture = DiscoveryFixture::new();
        fixture.write("sub/.GitIgnore", "ignored.rs\n");
        let ignored = fixture.write("sub/ignored.rs", "fn ignored() {}\n");
        let kept = fixture.write("sub/kept.rs", "fn kept() {}\n");

        // Only expect `.GitIgnore` to apply when the host filesystem resolves
        // `sub/.gitignore` to `sub/.GitIgnore` (Windows, default macOS).
        let fs_case_insensitive = fixture.root().join("sub/.gitignore").is_file();
        let policy = DiscoveryPolicy::build_excluding(
            fixture.root(),
            &fixture.root().join("artifact.sqlite"),
            DiscoveryExclusions::default(),
            &[],
        )
        .unwrap();
        let summary = policy.discover();
        let paths: Vec<&str> = summary
            .supported_files
            .iter()
            .map(|f| f.root_relative_path.as_str())
            .collect();
        assert!(paths.contains(&kept.root_relative_path.as_str()));
        if fs_case_insensitive {
            assert!(
                !paths.contains(&ignored.root_relative_path.as_str()),
                "nested mixed-case .GitIgnore must be honored on case-insensitive filesystems"
            );
        }
    }

    struct DiscoveryFixture {
        temp: TempDir,
    }

    impl DiscoveryFixture {
        fn new() -> Self {
            Self {
                temp: TempDir::new().unwrap(),
            }
        }

        fn root(&self) -> &Path {
            self.temp.path()
        }

        fn policy(&self) -> DiscoveryPolicy {
            DiscoveryPolicy::build(self.root(), &self.root().join("artifact.sqlite"), &[]).unwrap()
        }

        fn policy_with_sqlite_sidecars_visible(&self) -> DiscoveryPolicy {
            self.policy_with_sqlite_sidecars_visible_at(&self.root().join("artifact.sqlite"))
        }

        fn policy_with_sqlite_sidecars_visible_at(&self, db_path: &Path) -> DiscoveryPolicy {
            let ignore_path = self.root().join("caller.ignore");
            fs::write(&ignore_path, "!*.sqlite-wal\n!*.sqlite-shm\n").unwrap();
            let policy =
                DiscoveryPolicy::build(self.root(), db_path, std::slice::from_ref(&ignore_path))
                    .unwrap();
            fs::remove_file(ignore_path).unwrap();
            policy
        }

        fn policy_excluding(&self, exclusions: DiscoveryExclusions) -> DiscoveryPolicy {
            DiscoveryPolicy::build_excluding(
                self.root(),
                &self.root().join("artifact.sqlite"),
                exclusions,
                &[],
            )
            .unwrap()
        }

        fn policy_with_ignore_lines(&self, lines: &str) -> DiscoveryPolicy {
            let ignore_path = self.root().join("caller.ignore");
            fs::write(&ignore_path, lines).unwrap();
            DiscoveryPolicy::build(
                self.root(),
                &self.root().join("artifact.sqlite"),
                &[ignore_path],
            )
            .unwrap()
        }

        fn write(&self, path: &str, contents: &str) -> FileTarget {
            let absolute_path = self.root().join(path);
            if let Some(parent) = absolute_path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&absolute_path, contents).unwrap();
            FileTarget {
                absolute_path,
                root_relative_path: path.to_string(),
            }
        }
    }
}
