use super::span::NormalizedSpan;
use tree_sitter::Node;

pub type BodySpan = NormalizedSpan;

const BODY_FIELD_NAMES: &[&str] = &["body"];

const BODY_NODE_KINDS: &[&str] = &[
    "block",
    "statement_block",
    "class_body",
    "declaration_list",
    "field_declaration_list",
    "enum_body",
    "trait_body",
    "interface_body",
    "object_body",
    "suite",
    "do_block",
];

/// Languages whose grammar marks every body structurally. The textual brace
/// and parenthesis fallback would invent bodies for their bodiless items.
const STRUCTURAL_BODY_LANGUAGES: &[&str] = &["java", "rust"];

pub(crate) fn infer_body_span(
    node: &Node,
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
    language: &str,
) -> Option<BodySpan> {
    for field_name in BODY_FIELD_NAMES {
        if let Some(body) = node.child_by_field_name(field_name) {
            return Some(NormalizedSpan::from_node(&body));
        }
    }

    if language == "php" {
        return php_closure_body(node).map(|body| NormalizedSpan::from_node(&body));
    }

    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|child| BODY_NODE_KINDS.contains(&child.kind()))
        .map(|child| NormalizedSpan::from_node(&child))
        .or_else(|| {
            if STRUCTURAL_BODY_LANGUAGES.contains(&language) {
                return None;
            }
            if language == "sql" {
                return sql_text_body_span(content, line_starts, declaration_span);
            }
            infer_body_span_from_span_with_line_starts(content, line_starts, declaration_span)
        })
}

/// PHP marks every declared body with a `body` field, so a bodiless abstract
/// method, import, property, or plain variable has none. A variable bound to a
/// closure (`$f = function () {...}`) and a Pest call (`it('x', fn () => ...)`)
/// take the closure body.
fn php_closure_body<'tree>(node: &Node<'tree>) -> Option<Node<'tree>> {
    let closure = match node.kind() {
        "assignment_expression" => node.child_by_field_name("right")?,
        "function_call_expression" | "member_call_expression" => {
            let arguments = node.child_by_field_name("arguments")?;
            let mut cursor = arguments.walk();
            arguments
                .named_children(&mut cursor)
                .filter_map(|argument| argument.named_child(0))
                .filter(|value| matches!(value.kind(), "anonymous_function" | "arrow_function"))
                .last()?
        }
        _ => return None,
    };
    matches!(closure.kind(), "anonymous_function" | "arrow_function")
        .then(|| closure.child_by_field_name("body"))
        .flatten()
}

pub(crate) fn body_hash(content: &str, span: BodySpan, language: &str) -> Option<String> {
    let source = content.get(span.start_byte as usize..span.end_byte as usize)?;
    let comments = comment_syntax(language);
    let mut ctx = md5::Context::new();
    let bytes = source.as_bytes();
    let mut index = 0usize;
    let mut first_token = true;

    while index < bytes.len() {
        let b = bytes[index];
        if b < 0x80 {
            if b.is_ascii_whitespace() || b == 0x0b {
                index += 1;
                continue;
            }
            if let Some(next_index) = comment_end_str(source, index, comments) {
                index = next_index;
                continue;
            }
            if matches!(b, b'"' | b'\'' | b'`') {
                let end = quoted_token_end(source, index, b);
                if !first_token {
                    ctx.consume(b"\x1f");
                }
                ctx.consume(&bytes[index..end]);
                first_token = false;
                index = end;
                continue;
            }
            if b == b'_' || b.is_ascii_alphanumeric() {
                let start = index;
                index += 1;
                while index < bytes.len() {
                    let nb = bytes[index];
                    if nb < 0x80 {
                        if nb == b'_' || nb.is_ascii_alphanumeric() {
                            index += 1;
                        } else {
                            break;
                        }
                    } else {
                        let Some(ch) = source[index..].chars().next() else {
                            break;
                        };
                        if is_word_char(ch) {
                            index += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                }
                if !first_token {
                    ctx.consume(b"\x1f");
                }
                ctx.consume(&bytes[start..index]);
                first_token = false;
                continue;
            }
            if !first_token {
                ctx.consume(b"\x1f");
            }
            ctx.consume(&bytes[index..index + 1]);
            first_token = false;
            index += 1;
            continue;
        }

        let Some(ch) = source[index..].chars().next() else {
            break;
        };
        let ch_len = ch.len_utf8();
        if ch.is_whitespace() {
            index += ch_len;
            continue;
        }
        if is_word_char(ch) {
            let start = index;
            index += ch_len;
            while index < bytes.len() {
                let nb = bytes[index];
                if nb < 0x80 {
                    if nb == b'_' || nb.is_ascii_alphanumeric() {
                        index += 1;
                    } else {
                        break;
                    }
                } else {
                    let Some(next_ch) = source[index..].chars().next() else {
                        break;
                    };
                    if is_word_char(next_ch) {
                        index += next_ch.len_utf8();
                    } else {
                        break;
                    }
                }
            }
            if !first_token {
                ctx.consume(b"\x1f");
            }
            ctx.consume(&bytes[start..index]);
            first_token = false;
            continue;
        }
        if !first_token {
            ctx.consume(b"\x1f");
        }
        ctx.consume(&bytes[index..index + ch_len]);
        first_token = false;
        index += ch_len;
    }

    Some(super::types::md5_digest_hex(ctx.compute()))
}

#[derive(Clone, Copy)]
struct CommentSyntax {
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
    vbnet_rem: bool,
}

fn comment_syntax(language: &str) -> CommentSyntax {
    match language {
        "bash" | "elixir" | "gdscript" | "powershell" | "python" | "r" | "ruby" | "toml"
        | "yaml" => CommentSyntax {
            line: &["#"],
            block: &[],
            vbnet_rem: false,
        },
        "gomod" => CommentSyntax {
            line: &["//"],
            block: &[],
            vbnet_rem: false,
        },
        "erlang" => CommentSyntax {
            line: &["%"],
            block: &[],
            vbnet_rem: false,
        },
        "css" => CommentSyntax {
            line: &[],
            block: &[("/*", "*/")],
            vbnet_rem: false,
        },
        "html" | "markdown" | "razor" | "xml" => CommentSyntax {
            line: &[],
            block: &[("<!--", "-->")],
            vbnet_rem: false,
        },
        "lua" => CommentSyntax {
            line: &["--"],
            block: &[("--[[", "]]")],
            vbnet_rem: false,
        },
        "php" => CommentSyntax {
            line: &["//", "#"],
            block: &[("/*", "*/")],
            vbnet_rem: false,
        },
        "sql" => CommentSyntax {
            line: &["--"],
            block: &[("/*", "*/")],
            vbnet_rem: false,
        },
        "vbnet" => CommentSyntax {
            line: &["'"],
            block: &[],
            vbnet_rem: true,
        },
        "c" | "cpp" | "csharp" | "dart" | "go" | "java" | "javascript" | "json" | "jsonc"
        | "jsx" | "kotlin" | "qml" | "rust" | "scala" | "swift" | "tsx" | "typescript" | "vue"
        | "zig" => CommentSyntax {
            line: &["//"],
            block: &[("/*", "*/")],
            vbnet_rem: false,
        },
        _ => CommentSyntax {
            line: &[],
            block: &[],
            vbnet_rem: false,
        },
    }
}

fn comment_end_str(source: &str, index: usize, comments: CommentSyntax) -> Option<usize> {
    let rest = &source[index..];
    for &(start, end) in comments.block {
        if rest.starts_with(start) {
            let body_start = index + start.len();
            return Some(match source[body_start..].find(end) {
                Some(offset) => body_start + offset + end.len(),
                None => source.len(),
            });
        }
    }

    if comments.vbnet_rem {
        if let Some(next) = vbnet_rem_comment_end_str(source, index) {
            return Some(next);
        }
        if let Some(next) = vbnet_colon_comment_end_str(source, index) {
            return Some(next);
        }
    }

    for &start in comments.line {
        if rest.starts_with(start) {
            return Some(line_end_str(source, index + start.len()));
        }
    }

    None
}

fn vbnet_colon_comment_end_str(source: &str, index: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if bytes.get(index).copied() != Some(b':') {
        return None;
    }

    let mut next = index + 1;
    while next < bytes.len() && matches!(bytes[next], b' ' | b'\t') {
        next += 1;
    }

    if bytes.get(next).copied() == Some(b'\'') || starts_vbnet_rem_comment_str(source, next) {
        return Some(line_end_str(source, next));
    }
    None
}

fn vbnet_rem_comment_end_str(source: &str, index: usize) -> Option<usize> {
    starts_vbnet_rem_comment_str(source, index).then(|| line_end_str(source, index + 3))
}

fn starts_vbnet_rem_comment_str(source: &str, index: usize) -> bool {
    let bytes = source.as_bytes();
    let Some(candidate) = bytes.get(index..index + 3) else {
        return false;
    };
    if !candidate.eq_ignore_ascii_case(b"rem") {
        return false;
    }

    source[index + 3..]
        .chars()
        .next()
        .is_none_or(|next| !is_word_char(next))
}

fn line_end_str(source: &str, mut index: usize) -> usize {
    let bytes = source.as_bytes();
    while index < bytes.len() && bytes[index] != b'\n' && bytes[index] != b'\r' {
        index += 1;
    }
    index
}

fn quoted_token_end(source: &str, start: usize, quote: u8) -> usize {
    let bytes = source.as_bytes();
    let mut index = start + 1;
    let mut escaped = false;

    while index < bytes.len() {
        let b = bytes[index];
        if b < 0x80 {
            index += 1;
            if escaped {
                escaped = false;
                continue;
            }
            if b == b'\\' {
                escaped = true;
                continue;
            }
            if b == quote {
                break;
            }
        } else {
            let ch_len = source[index..].chars().next().map_or(1, char::len_utf8);
            index += ch_len;
            escaped = false;
        }
    }

    index
}

fn is_word_char(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

pub(crate) fn infer_body_span_from_span(
    content: &str,
    declaration_span: NormalizedSpan,
) -> Option<BodySpan> {
    infer_body_span_from_span_with_line_starts(content, &[], declaration_span)
}

fn infer_body_span_from_span_with_line_starts(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
) -> Option<BodySpan> {
    let start = declaration_span.start_byte as usize;
    let end = declaration_span.end_byte as usize;
    let source = content.get(start..end)?;

    brace_body_span(content, line_starts, declaration_span, source)
        .or_else(|| html_body_span(content, line_starts, declaration_span, source))
        .or_else(|| parenthesized_body_span(content, line_starts, declaration_span, source))
        .or_else(|| sql_as_body_span(content, line_starts, declaration_span, source))
        .or_else(|| keyword_body_span(content, line_starts, declaration_span, source))
}

/// SQL has no brace or tag bodies: a `{` is part of a string, as in
/// `DEFAULT '{}'`.
fn sql_text_body_span(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
) -> Option<BodySpan> {
    let start = declaration_span.start_byte as usize;
    let end = declaration_span.end_byte as usize;
    let source = content.get(start..end)?;

    parenthesized_body_span(content, line_starts, declaration_span, source)
        .or_else(|| sql_as_body_span(content, line_starts, declaration_span, source))
        .or_else(|| keyword_body_span(content, line_starts, declaration_span, source))
}

fn brace_body_span(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
    source: &str,
) -> Option<BodySpan> {
    let open = source.find('{')?;
    let close = source.rfind('}')?;
    if open >= close {
        return None;
    }
    span_for_relative_range(content, line_starts, declaration_span, open, close + 1)
}

fn html_body_span(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
    source: &str,
) -> Option<BodySpan> {
    if !source.trim_start().starts_with('<') || !source.contains("</") {
        return None;
    }
    let open_end = source.find('>')? + 1;
    let close_start = source.rfind("</")?;
    if open_end > close_start {
        return None;
    }
    span_for_relative_range(
        content,
        line_starts,
        declaration_span,
        open_end,
        close_start,
    )
}

fn parenthesized_body_span(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
    source: &str,
) -> Option<BodySpan> {
    let open = source.find('(')?;
    let close = source.rfind(')')?;
    if open >= close {
        return None;
    }
    span_for_relative_range(content, line_starts, declaration_span, open, close + 1)
}

fn find_ascii_case_insensitive(haystack: &str, needle_lower: &[u8]) -> Option<usize> {
    haystack
        .as_bytes()
        .windows(needle_lower.len())
        .position(|window| window.eq_ignore_ascii_case(needle_lower))
}

fn sql_as_body_span(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
    source: &str,
) -> Option<BodySpan> {
    let as_index = find_ascii_case_insensitive(source, b" as ")?;
    let body_start = as_index + " as ".len();
    if body_start >= source.len() {
        return None;
    }
    span_for_relative_range(
        content,
        line_starts,
        declaration_span,
        body_start,
        source.len(),
    )
}

fn keyword_body_span(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
    source: &str,
) -> Option<BodySpan> {
    let bytes = source.as_bytes();
    let ends_with_end = bytes.len() >= 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b"end");
    if !ends_with_end
        && find_ascii_case_insensitive(source, b" end").is_none()
        && find_ascii_case_insensitive(source, b"end ").is_none()
        && find_ascii_case_insensitive(source, b"end;").is_none()
    {
        return None;
    }

    let body_start = source.find('\n').map(|index| index + 1)?;
    if body_start >= source.len() {
        return None;
    }
    span_for_relative_range(
        content,
        line_starts,
        declaration_span,
        body_start,
        source.len(),
    )
}

fn span_for_relative_range(
    content: &str,
    line_starts: &[usize],
    declaration_span: NormalizedSpan,
    relative_start: usize,
    relative_end: usize,
) -> Option<BodySpan> {
    let absolute_start = declaration_span.start_byte as usize + relative_start;
    let absolute_end = declaration_span.start_byte as usize + relative_end;
    if absolute_start > absolute_end {
        return None;
    }
    NormalizedSpan::from_content_range_with_line_starts(
        content,
        line_starts,
        absolute_start,
        absolute_end,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_hash_treats_vertical_tab_as_whitespace() {
        let with_space = "{ return 1; }";
        let with_vtab = "{\x0breturn\x0b1;\x0b}";
        let span_space = NormalizedSpan::from_content_range(with_space, 0, with_space.len())
            .expect("space span");
        let span_vtab =
            NormalizedSpan::from_content_range(with_vtab, 0, with_vtab.len()).expect("vtab span");
        assert_eq!(
            body_hash(with_space, span_space, "c"),
            body_hash(with_vtab, span_vtab, "c"),
            "0x0B vertical tab must normalize identically to ASCII whitespace"
        );
    }
}
