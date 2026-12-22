//! Utilities for horizontal text windowing in fixed-width areas (nvim-like).
//!
//! All indices are byte offsets into UTF-8 strings. The window boundaries always
//! land on valid UTF-8 character boundaries.

use crate::core::grapheme::graphemes;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

fn clamp_to_char_boundary(text: &str, idx: usize) -> usize {
    let mut idx = idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn cursor_visible_end(text: &str, cursor: usize) -> usize {
    let cursor = clamp_to_char_boundary(text, cursor);
    if cursor >= text.len() {
        return cursor;
    }

    cursor
        + text[cursor..]
            .chars()
            .next()
            .map(|ch| ch.len_utf8())
            .unwrap_or(0)
}

/// Compute a window `[start, end)` for `text` such that:
/// - `end - start` fits into `available_width` (terminal cells),
/// - `cursor` (byte offset) is visible within the window.
pub fn window(text: &str, cursor: usize, available_width: usize) -> (usize, usize) {
    let cursor = clamp_to_char_boundary(text, cursor);
    if available_width == 0 || text.is_empty() {
        return (cursor, cursor);
    }

    let start = compute_window_start(text, cursor, available_width);
    let end = start + truncate_to_width(&text[start..], available_width);
    (start, end.min(text.len()))
}

/// Computes the window start (byte offset) that keeps `cursor` visible.
pub fn compute_window_start(text: &str, cursor: usize, available_width: usize) -> usize {
    let cursor = clamp_to_char_boundary(text, cursor);
    if available_width == 0 {
        return cursor;
    }

    let prefix_end = cursor_visible_end(text, cursor);
    let prefix = &text[..prefix_end];
    if UnicodeWidthStr::width(prefix) <= available_width {
        return 0;
    }

    // Walk backwards from the cursor until we fill `available_width`.
    let mut start = cursor;
    let mut used = 0usize;
    let indices: Vec<(usize, char)> = prefix.char_indices().collect();
    for (idx, ch) in indices.into_iter().rev() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > available_width {
            break;
        }
        used += w;
        start = idx;
    }

    start
}

/// Returns how many bytes from the start of `s` fit into `max_width` cells.
pub fn truncate_to_width(s: &str, max_width: usize) -> usize {
    if max_width == 0 || s.is_empty() {
        return 0;
    }

    let mut used = 0usize;
    let mut end = 0usize;
    for (idx, ch) in s.char_indices() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max_width {
            break;
        }
        used += w;
        end = idx + ch.len_utf8();
    }

    end
}

/// 折成每行不超过 `width` 格，尽量在空格处断开。
pub fn wrap(text: &str, width: usize) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let fits = truncate_to_width(rest, width);
        if fits == 0 {
            break;
        }
        let at_space = rest[..fits].rfind(' ').filter(|_| fits < rest.len());
        let end = match at_space {
            Some(space) if !rest[fits..].starts_with(' ') => space,
            _ => fits,
        };
        lines.push(rest[..end].trim_end());
        rest = rest[end..].trim_start();
    }
    lines
}

/// 太宽时截掉前面、补上省略号。用于路径：文件名总在末尾。
pub fn keep_tail(text: &str, width: usize) -> String {
    let excess = text.width().saturating_sub(width);
    if excess == 0 {
        return text.to_string();
    }
    let mut cut = truncate_to_width(text, excess + 1);
    // 宽字符可能让截断点落在前一格，多去掉一个字符补上省略号的位置。
    while text[cut..].width() + 1 > width {
        match text[cut..].chars().next() {
            Some(ch) => cut += ch.len_utf8(),
            None => break,
        }
    }
    format!("…{}", &text[cut..])
}

/// 一行里的一个字素，以及它在屏幕上占的格子。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell<'a> {
    pub text: &'a str,
    /// 第几个字素。
    pub index: usize,
    /// 在这一行里的字节偏移。
    pub byte: usize,
    /// 从行首数起的第几格。
    pub column: u32,
    pub width: u32,
}

impl Cell<'_> {
    /// 后面一个字素的列。
    pub fn end(&self) -> u32 {
        self.column + self.width
    }
}

/// 把一行拆成格子，从第一个露出第 `from` 列右边的字素开始。Tab 对齐到 `tab_size` 的倍数。
pub fn cells(line: &str, from: u32, tab_size: u8) -> impl Iterator<Item = Cell<'_>> {
    cells_near(line, from as usize, tab_size).skip_while(move |cell| cell.end() <= from)
}

/// 前 `index` 个字素一共占多少格。
pub fn column_of(line: &str, index: usize, tab_size: u8) -> u32 {
    let before = cells_near(line, index, tab_size).take_while(|cell| cell.index < index);
    before.last().map_or(0, |cell| cell.end())
}

/// 从第 `skip` 个字素之前的某处开始。普通的 ASCII 一个字节就是一格，可以直接跳过去，
/// 很长的行也不用从头数；前面有别的字符就只能从头数。
fn cells_near(line: &str, skip: usize, tab_size: u8) -> impl Iterator<Item = Cell<'_>> {
    // 前一个字符后面可能跟着组合字符，要从它开始才拆得对。
    let skip = skip.min(line.len()).saturating_sub(1);
    let is_plain = line.as_bytes()[..skip]
        .iter()
        .all(|byte| matches!(byte, b' '..=b'~'));
    let start = if is_plain { skip } else { 0 };
    let tab_size = u32::from(tab_size.max(1));
    let (mut index, mut byte, mut column) = (start, start, start as u32);
    graphemes(&line[start..]).map(move |text| {
        let width = match text {
            "\t" => tab_size - column % tab_size,
            _ => text.width() as u32,
        };
        let cell = Cell {
            text,
            index,
            byte,
            column,
            width,
        };
        index += 1;
        byte += text.len();
        column += width;
        cell
    })
}

#[cfg(test)]
#[path = "../../tests/unit/core/text_window.rs"]
mod tests;
