pub fn execute_controlled_scripts(
    html: &str,
    max_script_count: usize,
    max_script_total_bytes: usize,
) -> String {
    let mut output = String::with_capacity(html.len());
    let mut writes = Vec::new();
    let mut cursor = 0usize;
    let mut executed_scripts = 0usize;
    let mut executed_bytes = 0usize;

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

        let is_external = parse_attr_value(open_tag, "src").is_some();
        let script_type = parse_attr_value(open_tag, "type");
        if !is_external
            && is_javascript_type(script_type.as_deref())
            && executed_scripts < max_script_count
            && executed_bytes.saturating_add(script_body.len()) <= max_script_total_bytes
        {
            writes.extend(extract_document_write_literals(script_body));
            executed_scripts += 1;
            executed_bytes = executed_bytes.saturating_add(script_body.len());
        }

        cursor = close_end;
    }

    if cursor < html.len() {
        output.push_str(&html[cursor..]);
    }

    if writes.is_empty() {
        return output;
    }

    let injected = writes.concat();
    if let Some(body_end) = find_case_insensitive(&output, "</body>", 0) {
        let mut with_injected = String::with_capacity(output.len() + injected.len());
        with_injected.push_str(&output[..body_end]);
        with_injected.push_str(&injected);
        with_injected.push_str(&output[body_end..]);
        with_injected
    } else {
        let mut with_injected = output;
        with_injected.push_str(&injected);
        with_injected
    }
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

fn extract_document_write_literals(script: &str) -> Vec<String> {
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
        let mut args_cursor = call_start + call_name_len;
        skip_ascii_whitespace(script, &mut args_cursor);

        let Some((mut parsed, next_cursor)) = parse_js_string_literal(script, args_cursor) else {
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

fn skip_ascii_whitespace(input: &str, cursor: &mut usize) {
    while *cursor < input.len() && input.as_bytes()[*cursor].is_ascii_whitespace() {
        *cursor += 1;
    }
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
            let mut next = index + 1;
            while next < bytes.len() && bytes[next] != b';' {
                if bytes[next] == b')' {
                    next += 1;
                    break;
                }
                next += 1;
            }
            if next < bytes.len() && bytes[next] == b';' {
                next += 1;
            }
            return Some((value, next));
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
