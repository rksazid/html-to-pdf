use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use url::Url;

use crate::{ScriptExecutionResult, ScriptMutation, ScriptMutationKind, ScriptSkipReason};

#[allow(dead_code)]
pub fn execute_controlled_scripts(
    html: &str,
    base_url: Option<&str>,
    allow_external_scripts: bool,
    max_script_count: usize,
    max_script_total_bytes: usize,
) -> String {
    let (output, _result) = execute_controlled_scripts_with_result(
        html,
        base_url,
        allow_external_scripts,
        max_script_count,
        max_script_total_bytes,
        u64::MAX,
    );
    output
}

pub fn execute_controlled_scripts_with_result(
    html: &str,
    base_url: Option<&str>,
    allow_external_scripts: bool,
    max_script_count: usize,
    max_script_total_bytes: usize,
    max_execution_ms: u64,
) -> (String, ScriptExecutionResult) {
    let start_time = Instant::now();
    let mut output = String::with_capacity(html.len());
    let mut mutations = Vec::new();
    let mut skip_reasons = Vec::new();
    let mut cursor = 0usize;
    let mut script_index = 0usize;
    let mut executed_scripts = 0usize;
    let mut executed_bytes = 0usize;
    let mut timed_out = false;

    while let Some(script_start) = find_case_insensitive(html, "<script", cursor) {
        output.push_str(&html[cursor..script_start]);
        let Some(open_end) = html[script_start..]
            .find('>')
            .map(|offset| script_start + offset)
        else {
            output.push_str(&html[script_start..]);
            cursor = html.len();
            break;
        };
        let Some(close_start) = find_case_insensitive(html, "</script>", open_end + 1) else {
            output.push_str(&html[script_start..]);
            cursor = html.len();
            break;
        };
        let close_end = close_start + "</script>".len();
        let open_tag = &html[script_start..=open_end];
        let script_body = &html[open_end + 1..close_start];

        let src = parse_attr_value(open_tag, "src");
        let script_type = parse_attr_value(open_tag, "type");

        // Check timeout.
        if max_execution_ms < u64::MAX
            && start_time.elapsed().as_millis() as u64 >= max_execution_ms
        {
            timed_out = true;
            skip_reasons.push(ScriptSkipReason {
                script_index,
                reason: "execution timeout reached".to_string(),
            });
            script_index += 1;
            cursor = close_end;
            continue;
        }

        if !is_javascript_type(script_type.as_deref()) {
            skip_reasons.push(ScriptSkipReason {
                script_index,
                reason: format!(
                    "non-JavaScript type: {}",
                    script_type.as_deref().unwrap_or("unknown")
                ),
            });
            script_index += 1;
            cursor = close_end;
            continue;
        }

        if executed_scripts >= max_script_count {
            skip_reasons.push(ScriptSkipReason {
                script_index,
                reason: format!(
                    "script count limit reached ({}/{})",
                    executed_scripts, max_script_count
                ),
            });
            script_index += 1;
            cursor = close_end;
            continue;
        }

        if let Some(src) = src {
            if !allow_external_scripts {
                skip_reasons.push(ScriptSkipReason {
                    script_index,
                    reason: "external scripts not allowed by policy".to_string(),
                });
            } else if let Some(external_script) = load_external_script_source(&src, base_url) {
                if executed_bytes.saturating_add(external_script.len()) > max_script_total_bytes {
                    skip_reasons.push(ScriptSkipReason {
                        script_index,
                        reason: format!(
                            "byte limit exceeded ({} + {} > {})",
                            executed_bytes,
                            external_script.len(),
                            max_script_total_bytes
                        ),
                    });
                } else {
                    extract_all_mutations(&external_script, &mut mutations);
                    executed_scripts += 1;
                    executed_bytes = executed_bytes.saturating_add(external_script.len());
                }
            } else {
                skip_reasons.push(ScriptSkipReason {
                    script_index,
                    reason: format!("could not load external script: {}", src),
                });
            }
        } else if executed_bytes.saturating_add(script_body.len()) > max_script_total_bytes {
            skip_reasons.push(ScriptSkipReason {
                script_index,
                reason: format!(
                    "byte limit exceeded ({} + {} > {})",
                    executed_bytes,
                    script_body.len(),
                    max_script_total_bytes
                ),
            });
        } else {
            extract_all_mutations(script_body, &mut mutations);
            executed_scripts += 1;
            executed_bytes = executed_bytes.saturating_add(script_body.len());
        }

        script_index += 1;
        cursor = close_end;
    }

    if cursor < html.len() {
        output.push_str(&html[cursor..]);
    }

    let result = ScriptExecutionResult {
        scripts_found: script_index,
        scripts_executed: executed_scripts,
        scripts_skipped: script_index - executed_scripts,
        total_bytes_processed: executed_bytes,
        mutations: mutations.clone(),
        skip_reasons,
        timed_out,
    };

    if mutations.is_empty() {
        return (output, result);
    }

    let injected: String = mutations.iter().map(|m| m.injected_html.as_str()).collect();
    let output = if let Some(body_end) = find_case_insensitive(&output, "</body>", 0) {
        let mut with_injected = String::with_capacity(output.len() + injected.len());
        with_injected.push_str(&output[..body_end]);
        with_injected.push_str(&injected);
        with_injected.push_str(&output[body_end..]);
        with_injected
    } else {
        let mut with_injected = output;
        with_injected.push_str(&injected);
        with_injected
    };

    (output, result)
}

/// Extract all supported DOM mutations from a script body.
fn extract_all_mutations(script: &str, mutations: &mut Vec<ScriptMutation>) {
    // Extract document.write() and document.writeln() calls.
    for value in extract_document_write_values(script) {
        mutations.push(ScriptMutation {
            kind: ScriptMutationKind::DocumentWrite,
            injected_html: value,
        });
    }

    // Extract .innerHTML = "..." assignments.
    for value in extract_innerhtml_assignments(script) {
        mutations.push(ScriptMutation {
            kind: ScriptMutationKind::InnerHtml,
            injected_html: value,
        });
    }
}

// ---------------------------------------------------------------------------
// document.write / document.writeln extraction
// ---------------------------------------------------------------------------

fn extract_document_write_values(script: &str) -> Vec<String> {
    let mut values = Vec::new();
    let lowered = script.to_ascii_lowercase();
    let mut cursor = 0usize;

    loop {
        let write = lowered[cursor..]
            .find("document.write(")
            .map(|index| (cursor + index, false));
        let writeln = lowered[cursor..]
            .find("document.writeln(")
            .map(|index| (cursor + index, true));
        let Some((call_start, add_newline)) = (match (write, writeln) {
            (Some(left), Some(right)) => {
                if left.0 <= right.0 {
                    Some(left)
                } else {
                    Some(right)
                }
            }
            (Some(left), None) => Some(left),
            (None, Some(right)) => Some(right),
            (None, None) => None,
        }) else {
            break;
        };

        let call_name_len = if add_newline {
            "document.writeln(".len()
        } else {
            "document.write(".len()
        };
        let args_cursor = call_start + call_name_len;

        let Some((mut parsed, next_cursor)) = parse_string_expression(script, args_cursor) else {
            cursor = args_cursor.saturating_add(1);
            continue;
        };

        if add_newline {
            parsed.push('\n');
        }
        values.push(parsed);
        cursor = next_cursor;
        if cursor >= script.len() {
            break;
        }
    }

    values
}

// ---------------------------------------------------------------------------
// .innerHTML = "..." extraction
// ---------------------------------------------------------------------------

fn extract_innerhtml_assignments(script: &str) -> Vec<String> {
    let mut values = Vec::new();
    let lowered = script.to_ascii_lowercase();
    let mut cursor = 0usize;

    while let Some(pos) = lowered[cursor..].find(".innerhtml") {
        let assign_start = cursor + pos + ".innerhtml".len();
        let mut idx = assign_start;
        skip_ascii_whitespace(script, &mut idx);
        if idx < script.len() && script.as_bytes()[idx] == b'=' {
            idx += 1;
            skip_ascii_whitespace(script, &mut idx);
            if let Some((parsed, next)) = parse_string_expression(script, idx) {
                values.push(parsed);
                cursor = next;
                continue;
            }
        }
        cursor = assign_start.saturating_add(1);
    }

    values
}

// ---------------------------------------------------------------------------
// String expression parsing (handles literals and + concatenation)
// ---------------------------------------------------------------------------

/// Parse a string expression that may be a single literal or concatenated literals.
/// Handles: `"a"`, `'a'`, `"a" + "b"`, `"a" + 'b' + "c"`.
fn parse_string_expression(input: &str, mut cursor: usize) -> Option<(String, usize)> {
    skip_ascii_whitespace(input, &mut cursor);

    let (mut result, mut next) = parse_js_string_literal(input, cursor)?;

    // Try to parse continuation with + operator.
    loop {
        let mut peek = next;
        skip_ascii_whitespace(input, &mut peek);
        if peek >= input.len() || input.as_bytes()[peek] != b'+' {
            break;
        }
        peek += 1;
        skip_ascii_whitespace(input, &mut peek);
        if let Some((part, after)) = parse_js_string_literal(input, peek) {
            result.push_str(&part);
            next = after;
        } else {
            break;
        }
    }

    // Skip optional closing paren and semicolon.
    skip_ascii_whitespace(input, &mut next);
    if next < input.len() && input.as_bytes()[next] == b')' {
        next += 1;
    }
    if next < input.len() && input.as_bytes()[next] == b';' {
        next += 1;
    }

    Some((result, next))
}

fn parse_js_string_literal(input: &str, cursor: usize) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    if cursor >= bytes.len() {
        return None;
    }
    let quote = bytes[cursor];
    if quote != b'"' && quote != b'\'' {
        return None;
    }

    let mut value = String::new();
    let mut index = cursor + 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == quote {
            return Some((value, index + 1));
        }
        if byte == b'\\' {
            index += 1;
            if index >= bytes.len() {
                break;
            }
            let escaped = bytes[index];
            match escaped {
                b'n' => value.push('\n'),
                b't' => value.push('\t'),
                b'r' => value.push('\r'),
                b'\\' => value.push('\\'),
                b'"' => value.push('"'),
                b'\'' => value.push('\''),
                _ => value.push(escaped as char),
            }
            index += 1;
            continue;
        }

        value.push(byte as char);
        index += 1;
    }

    None
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn load_external_script_source(src: &str, base_url: Option<&str>) -> Option<String> {
    let script_path = resolve_external_script_path(src, base_url)?;
    fs::read_to_string(script_path).ok()
}

fn resolve_external_script_path(src: &str, base_url: Option<&str>) -> Option<PathBuf> {
    if let Ok(url) = Url::parse(src) {
        return url_to_file_path(&url);
    }

    let source_path = Path::new(src);
    if source_path.is_absolute() {
        return Some(source_path.to_path_buf());
    }

    let base_url = base_url?;
    if let Ok(url) = Url::parse(base_url) {
        let joined = url.join(src).ok()?;
        return url_to_file_path(&joined);
    }

    let base_path = Path::new(base_url);
    if base_path.is_absolute() {
        if base_path.is_dir() {
            return Some(base_path.join(src));
        }
        return base_path.parent().map(|parent| parent.join(src));
    }

    None
}

fn url_to_file_path(url: &Url) -> Option<PathBuf> {
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

fn find_case_insensitive(haystack: &str, needle: &str, start: usize) -> Option<usize> {
    if start >= haystack.len() {
        return None;
    }
    let lowered = haystack[start..].to_ascii_lowercase();
    lowered
        .find(&needle.to_ascii_lowercase())
        .map(|index| start + index)
}

fn parse_attr_value(open_tag: &str, attr_name: &str) -> Option<String> {
    let lowered = open_tag.to_ascii_lowercase();
    let needle = format!("{}=", attr_name.to_ascii_lowercase());
    let position = lowered.find(&needle)?;
    let value_start = position + needle.len();
    let bytes = open_tag.as_bytes();
    if value_start >= bytes.len() {
        return None;
    }

    let quote = bytes[value_start];
    if quote == b'"' || quote == b'\'' {
        let mut cursor = value_start + 1;
        while cursor < bytes.len() {
            if bytes[cursor] == quote {
                return Some(open_tag[value_start + 1..cursor].to_string());
            }
            cursor += 1;
        }
        return None;
    }

    let mut cursor = value_start;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if byte.is_ascii_whitespace() || byte == b'>' {
            break;
        }
        cursor += 1;
    }
    if cursor > value_start {
        Some(open_tag[value_start..cursor].to_string())
    } else {
        None
    }
}

fn is_javascript_type(script_type: Option<&str>) -> bool {
    let Some(script_type) = script_type else {
        return true;
    };
    let lowered = script_type.trim().to_ascii_lowercase();
    lowered.is_empty() || lowered.contains("javascript")
}

fn skip_ascii_whitespace(input: &str, cursor: &mut usize) {
    while *cursor < input.len() && input.as_bytes()[*cursor].is_ascii_whitespace() {
        *cursor += 1;
    }
}
