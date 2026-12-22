//! 定义预览要从文件里截取哪几行。

use crate::kernel::services::ports::LspRange;

/// 起止行，都包含在内。有的服务器只说定义从哪里开始，那就按括号或缩进往下找。
pub(super) fn definition_window(
    lines: &[&str],
    range: LspRange,
    max_lines: usize,
) -> Option<(usize, usize)> {
    let last_line = lines.len().checked_sub(1)?;
    let start = (range.start.line as usize).min(last_line);
    // 停在一行的开头，那一行就不算。
    let ends_before_line = range.end.character == 0 && range.end.line > range.start.line;
    let given_end = (range.end.line - u32::from(ends_before_line)) as usize;
    let end = if given_end > start {
        given_end
    } else {
        brace_scoped_end(lines, start, max_lines)
            .unwrap_or_else(|| indentation_end(lines, start, max_lines))
    };
    let start = adjust_start_line(lines, start);
    let last_shown = start + max_lines.max(1) - 1;
    Some((start, end.min(last_shown).min(last_line)))
}

fn leading_indent(line: &str) -> usize {
    line.chars().take_while(|ch| ch.is_whitespace()).count()
}

fn is_decorator_or_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("#[")
        || trimmed.starts_with("@")
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with("*/")
}

fn adjust_start_line(lines: &[&str], mut start: usize) -> usize {
    while start > 0 {
        let prev = lines[start - 1];
        if prev.trim().is_empty() {
            break;
        }
        if !is_decorator_or_comment(prev) {
            break;
        }
        start -= 1;
    }
    start
}

fn is_definition_continuation_line(trimmed: &str) -> bool {
    trimmed.starts_with(')')
        || trimmed.starts_with(']')
        || trimmed.starts_with("where ")
        || trimmed.starts_with("->")
        || trimmed.starts_with(':')
}

fn brace_scoped_end(lines: &[&str], start: usize, max_lines: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut seen_open = false;
    let base_indent = leading_indent(lines[start]);
    let max_end = start.saturating_add(max_lines.saturating_sub(1));
    let last = lines.len().saturating_sub(1).min(max_end);

    for (idx, line) in lines.iter().enumerate().take(last + 1).skip(start) {
        let trimmed = line.trim_start();
        if !seen_open && idx > start && !trimmed.is_empty() {
            let indent = leading_indent(line);
            if indent <= base_indent
                && !is_definition_continuation_line(trimmed)
                && !is_decorator_or_comment(line)
                && !line.contains('{')
            {
                return None;
            }
        }

        for ch in line.chars() {
            if ch == '{' {
                depth = depth.saturating_add(1);
                seen_open = true;
            } else if ch == '}' && seen_open {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
        }
    }

    if seen_open {
        Some(last)
    } else {
        None
    }
}

fn indentation_end(lines: &[&str], start: usize, max_lines: usize) -> usize {
    let base_indent = leading_indent(lines[start]);
    let mut end = start;
    let max_end = start
        .saturating_add(max_lines.saturating_sub(1))
        .min(lines.len().saturating_sub(1));

    for (idx, line) in lines.iter().enumerate().take(max_end + 1).skip(start + 1) {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            end = idx;
            continue;
        }

        let indent = leading_indent(line);
        let continuation = is_definition_continuation_line(trimmed);
        if indent > base_indent || continuation {
            end = idx;
            continue;
        }
        break;
    }

    end
}
