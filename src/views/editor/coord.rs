//! Screen-to-source coordinate mapping for the editor.
//!
//! All display-coordinate logic lives here, keeping the kernel free of
//! screen/viewport concerns.

use crate::core::text_window::{cells, Cell};
use crate::kernel::editor::{EditorTabState, EditorViewportState};
use crate::models::TextBuffer;
use crate::views::markdown::{self, MarkdownDocument};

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

/// For a markdown WYSIWYG line, convert a screen x position to a source column.
fn screen_to_col_markdown(
    md: &MarkdownDocument,
    tab: &EditorTabState,
    row: usize,
    x: u16,
    horiz_offset: u32,
    viewport_width: usize,
) -> Option<usize> {
    let rendered = md.render_line(row, tab.buffer.rope(), viewport_width);

    let target = horiz_offset + x as u32;
    let clicked = cells(&rendered.text, target, 1).next();
    let display_byte = match clicked {
        Some(cell) if is_left_half(&cell, target) => cell.byte,
        Some(cell) => cell.byte + cell.text.len(),
        None => rendered.text.len(),
    };

    let src_byte_in_line = markdown::display_to_source_byte(&rendered.offset_map, display_byte);

    let rope = tab.buffer.rope();
    let line_start_byte = rope.line_to_byte(row);
    let line_end_byte = if row + 1 < rope.len_lines() {
        rope.line_to_byte(row + 1)
    } else {
        rope.len_bytes()
    };
    let line_len_bytes = line_end_byte.saturating_sub(line_start_byte);
    let clamped_src_byte_in_line = src_byte_in_line.min(line_len_bytes);
    let abs_src_byte = line_start_byte + clamped_src_byte_in_line;

    if abs_src_byte >= rope.len_bytes() {
        return Some(tab.buffer.line_grapheme_len(row));
    }
    Some(tab.buffer.char_to_pos(rope.byte_to_char(abs_src_byte)).1)
}

/// Unified entry point: automatically dispatches between markdown and regular
/// coordinate conversion based on file type and cursor position.
pub fn resolve_source_col(
    tab: &EditorTabState,
    md: Option<&MarkdownDocument>,
    row: usize,
    x: u16,
    tab_size: u8,
) -> Option<usize> {
    let cursor_row = tab.buffer.cursor().0;
    if let Some(md) = md.filter(|_| row != cursor_row) {
        screen_to_col_markdown(
            md,
            tab,
            row,
            x,
            tab.viewport.horiz_offset,
            tab.viewport.width,
        )
    } else {
        screen_to_col(&tab.viewport, &tab.buffer, tab_size, row, x)
    }
}
