use std::path::PathBuf;
use std::process::Command;

use tempfile::TempDir;
use xtask::release::render_release_package_list;
use xtask::test_tiers::tier_names;

#[test]
fn main_delegates_to_the_commands_module() {
    let main = std::fs::read_to_string(repo_root().join("xtask/src/main.rs"))
        .expect("read xtask/src/main.rs");
    let lib = std::fs::read_to_string(repo_root().join("xtask/src/lib.rs"))
        .expect("read xtask/src/lib.rs");

    assert!(
        main.contains("xtask::commands::run_from_env_args"),
        "xtask main must delegate to the commands module"
    );
    assert!(
        lib.contains("pub mod commands;"),
        "xtask library must export the commands module"
    );
}

#[test]
fn test_tiers_module_does_not_own_release_routing() {
    let source = std::fs::read_to_string(repo_root().join("xtask/src/test_tiers.rs"))
        .expect("read xtask/src/test_tiers.rs");

    assert!(
        !source.contains("package-list"),
        "test_tiers must not route release commands"
    );
    assert!(
        !source.contains("crate::release"),
        "test_tiers must not call release module commands"
    );
    assert!(
        !source.contains("crate::performance"),
        "test_tiers must not call performance baseline commands"
    );
}

#[test]
fn commands_route_coverage_before_test_tier_parser() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["coverage", "--language"])
        .output()
        .expect("run xtask coverage");

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing value for --language"),
        "coverage route must reach the corpus argument parser, stderr: {stderr}"
    );
}

#[test]
fn commands_route_test_list() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["test", "list"])
        .output()
        .expect("run xtask test list");

    assert!(
        output.status.success(),
        "command failed: status {:?}, stderr {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );

    let expected = tier_names().join("\n") + "\n";
    assert_eq!(
        String::from_utf8(output.stdout).expect("stdout is utf-8"),
        expected
    );
}

#[test]
fn commands_route_release_package_list() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["release", "package-list"])
        .output()
        .expect("run xtask release package-list");

    assert!(
        output.status.success(),
        "command failed: status {:?}, stderr {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).expect("stdout is utf-8"),
        render_release_package_list()
    );
}

#[test]
fn commands_route_release_package_staging_before_test_tier_parser() {
    let temp = TempDir::new().expect("tempdir");
    let out_dir = temp.path().join("package");
    let binary = temp.path().join("missing-julie-extract");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args([
            "release",
            "package",
            "--version",
            "0.1.0",
            "--target",
            "x86_64-apple-darwin",
            "--out-dir",
            out_dir.to_str().expect("utf-8 path"),
            "--binary",
            binary.to_str().expect("utf-8 path"),
        ])
        .output()
        .expect("run xtask release package");

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing release input"),
        "release package route must reach release staging, stderr: {stderr}"
    );
}

#[test]
fn commands_route_release_preflight_before_test_tier_parser() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["release", "preflight"])
        .output()
        .expect("run xtask release preflight");

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing --version"),
        "release preflight route must reach release preflight parser, stderr: {stderr}"
    );
}

#[test]
fn commands_route_compat_check_before_test_tier_parser() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["compat-check", "--previous-binary"])
        .output()
        .expect("run xtask compat-check");

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing value for --previous-binary"),
        "compat-check route must reach the compat argument parser, stderr: {stderr}"
    );
}

#[test]
fn commands_route_performance_baseline_before_test_tier_parser() {
    let temp = TempDir::new().expect("tempdir");
    let out_dir = temp.path().join("baseline");
    let binary = temp.path().join("missing-julie-extract");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args([
            "performance",
            "baseline",
            "--root",
            temp.path().to_str().expect("utf-8 path"),
            "--out-dir",
            out_dir.to_str().expect("utf-8 path"),
            "--binary",
            binary.to_str().expect("utf-8 path"),
            "--runs",
            "3",
        ])
        .output()
        .expect("run xtask performance baseline");

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("failed to run"),
        "performance baseline route must reach baseline runner, stderr: {stderr}"
    );
}

#[test]
fn commands_route_performance_writer_current_schema_before_test_tier_parser() {
    let temp = TempDir::new().expect("tempdir");
    let out_dir = temp.path().join("writer-current-schema");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args([
            "performance",
            "writer-current-schema",
            "--out-dir",
            out_dir.to_str().expect("utf-8 path"),
            "--files",
            "1",
            "--symbols-per-file",
            "2",
            "--identifiers-per-file",
            "3",
            "--source-regions-per-file",
            "3",
        ])
        .output()
        .expect("run xtask performance writer-current-schema");

    assert!(
        output.status.success(),
        "command failed: status {:?}, stderr {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        out_dir.join("writer-current-schema-summary.json").exists(),
        "writer-current-schema route must write a summary"
    );
}

#[test]
fn workspace_members_inherit_workspace_lints() {
    let root = repo_root();
    for manifest in [
        "crates/julie-extract-artifact/Cargo.toml",
        "crates/julie-extract-cli/Cargo.toml",
        "crates/julie-extractors/Cargo.toml",
        "xtask/Cargo.toml",
    ] {
        let source = std::fs::read_to_string(root.join(manifest))
            .expect("read manifest")
            .replace("\r\n", "\n");
        assert!(
            source.contains("\n[lints]\nworkspace = true\n"),
            "{manifest} must inherit workspace lint settings"
        );
    }
}

#[test]
fn workflow_commands_keep_fast_and_specialist_gates_separate() {
    let root = repo_root();
    let ci = std::fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("read ci.yml");
    let specialist = std::fs::read_to_string(root.join(".github/workflows/specialist-gates.yml"))
        .expect("read specialist-gates.yml");
    let testing_doc =
        std::fs::read_to_string(root.join("docs/testing-strategy.md")).expect("testing docs");
    let release_doc = std::fs::read_to_string(root.join("docs/release.md")).expect("release docs");

    for command in [
        "cargo fmt --check",
        "cargo metadata --format-version 1",
        "cargo clippy --workspace --all-targets --all-features",
        "--no-deps -- -D warnings",
        "scripts/check-agent-doc-sync.sh",
        "cargo test -p xtask",
        "cargo xtask test default",
        "cargo xtask test contract",
        "cargo xtask compat-check",
    ] {
        assert!(ci.contains(command), "ci.yml must run `{command}`");
    }

    for forbidden in [
        "cargo xtask test certification",
        "cargo xtask test real-world-smoke",
        "cargo xtask test real-world-release",
        "cargo xtask dogfood repo",
        "cargo xtask release preflight --version",
        "cargo xtask release package --version",
        "cargo xtask performance baseline",
    ] {
        assert!(
            !ci.contains(forbidden),
            "regular CI must not run slow gate `{forbidden}`"
        );
    }

    for command in [
        "cargo xtask test certification",
        "cargo xtask test real-world-smoke",
        "cargo xtask test real-world-release",
        "cargo xtask dogfood repo --root . --out-dir target/dogfood/julie-extractors",
        "cargo xtask release preflight --version",
        "cargo xtask release package --version",
    ] {
        assert!(
            specialist.contains(command),
            "specialist workflow must run `{command}`"
        );
        assert!(
            testing_doc.contains(command) || release_doc.contains(command),
            "docs must mention specialist command `{command}`"
        );
    }
}

#[test]
fn workflow_commands_keep_release_binary_workflow_explicit() {
    let root = repo_root();
    let workflow = std::fs::read_to_string(root.join(".github/workflows/release-binaries.yml"))
        .expect("read release-binaries.yml");
    let release_doc = std::fs::read_to_string(root.join("docs/release.md")).expect("release docs");

    for required in [
        "workflow_dispatch:",
        "tags:",
        "- 'v*'",
        "contents: write",
        "- os: ubuntu-22.04\n",
        "- os: ubuntu-22.04-arm\n",
        "MAX_GLIBC=2.34",
        "macos-latest",
        "macos-15-intel",
        "windows-latest",
        "windows-11-arm",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc",
        "targets: ${{ matrix.target }}",
        "cargo xtask release preflight --version",
        "cargo build --release --target ${{ matrix.target }} -p julie-extract-cli --bin julie-extract",
        "cargo xtask release package",
        "actions/upload-artifact",
        "actions/download-artifact",
        "gh release create \"$TAG\"",
        "gh release upload \"v${VERSION}\"",
        "julie-extract-v${VERSION}-${{ matrix.target }}.tar.gz",
        "julie-extract-v${VERSION}-${{ matrix.target }}.zip",
    ] {
        assert!(
            workflow.contains(required),
            "release-binaries.yml must contain `{required}`"
        );
    }

    for required in [
        "Release Binaries",
        "workflow_dispatch",
        "tag pushes matching `v*`",
        "GitHub Release",
        "macOS Intel",
        "macOS Apple Silicon",
        "Windows x86_64",
        "Linux x86_64",
    ] {
        assert!(
            release_doc.contains(required),
            "release docs must mention `{required}`"
        );
    }
}

#[test]
fn workflow_actions_use_node24_ready_checkout() {
    let root = repo_root();

    for workflow in [
        ".github/workflows/ci.yml",
        ".github/workflows/specialist-gates.yml",
        ".github/workflows/release-binaries.yml",
    ] {
        let source = std::fs::read_to_string(root.join(workflow)).expect("read workflow");
        assert!(
            !source.contains("actions/checkout@v4"),
            "{workflow} must not use checkout@v4 because it runs on deprecated Node.js 20"
        );
        assert!(
            source.contains("actions/checkout@v5"),
            "{workflow} must use checkout@v5"
        );
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask crate should live under repo root")
        .to_path_buf()
}
