//! Screen-to-source coordinate mapping for the editor.
//!
//! All display-coordinate logic lives here, keeping the kernel free of
//! screen/viewport concerns.

use crate::core::grapheme::graphemes;
use crate::core::text_window::{cells, Cell};
use crate::kernel::editor::{EditorTabState, EditorViewportState};
use crate::models::TextBuffer;
use crate::views::markdown::MarkdownDocument;

/// Convert a screen x position to a source column for a regular (non-markdown) line.
pub fn screen_to_col(
    viewport: &EditorViewportState,
    buffer: &TextBuffer,
    tab_size: u8,
    row: usize,
    x: u16,
) -> Option<usize> {
    if viewport.width == 0 || viewport.height == 0 {
        return None;
    }
    if x as usize >= viewport.width {
        return None;
    }
    if row >= buffer.len_lines().max(1) {
        return None;
    }

    let line = buffer.line(row);
    let target = viewport.horiz_offset + x as u32;
    let clicked = cells(&line, target, tab_size).next();
    Some(match clicked {
        Some(cell) if is_left_half(&cell, target) => cell.index,
        Some(cell) => cell.index + 1,
        None => buffer.line_grapheme_len(row),
    })
}

/// 点在一个字的左半边，光标放到它前面；右半边放到后面。宽字符和 Tab 才分得出两半。
fn is_left_half(cell: &Cell<'_>, target: u32) -> bool {
    target.saturating_sub(cell.column) <= cell.width.saturating_sub(1) / 2
}

/// 点在排版后的 Markdown 上时，对应原文的第几列。
fn screen_to_col_markdown(
    md: &MarkdownDocument,
    tab: &EditorTabState,
    row: usize,
    x: u16,
    tab_size: u8,
) -> usize {
    let line = md.render_line(row, tab.buffer.rope(), tab.viewport.width);
    let target = tab.viewport.horiz_offset + x as u32;
    let clicked = cells(&line.text, target, tab_size).next();
    let byte = line.source_byte(match clicked {
        Some(cell) if is_left_half(&cell, target) => cell.byte,
        Some(cell) => cell.byte + cell.text.len(),
        None => line.text.len(),
    });
    let source = tab.buffer.line(row);
    graphemes(&source[..byte.min(source.len())]).count()
}

/// 光标所在的地方显示原文，不显示排版后的样子。
pub fn shows_source(tab: &EditorTabState, md: &MarkdownDocument, row: usize) -> bool {
    md.source_rows(row).any(|row| tab.has_cursor_on(row))
}

/// 屏幕上第 `x` 格对应这一行的第几列。
pub fn resolve_source_col(
    tab: &EditorTabState,
    md: Option<&MarkdownDocument>,
    row: usize,
    x: u16,
    tab_size: u8,
) -> Option<usize> {
    match md.filter(|md| !shows_source(tab, md, row)) {
        Some(md) => Some(screen_to_col_markdown(md, tab, row, x, tab_size)),
        None => screen_to_col(&tab.viewport, &tab.buffer, tab_size, row, x),
    }
}
