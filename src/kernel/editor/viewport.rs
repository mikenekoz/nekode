use crate::core::text_window::column_of;
use crate::models::TextBuffer;

use super::state::EditorViewportState;

/// 光标在第几列，从行首数起。
pub fn cursor_column(buffer: &TextBuffer, tab_size: u8) -> u32 {
    let (row, col) = buffer.cursor();
    column_of(&buffer.line(row), col, tab_size)
}

pub fn clamp_and_follow(viewport: &mut EditorViewportState, buffer: &TextBuffer, tab_size: u8) {
    let total_lines = buffer.len_lines().max(1);
    let height = viewport.height.max(1);

    let max_offset = total_lines.saturating_sub(1);
    viewport.line_offset = viewport.line_offset.min(max_offset);

    if !viewport.follow_cursor {
        return;
    }

    let (row, _) = buffer.cursor();

    if row < viewport.line_offset {
        viewport.line_offset = row;
    } else if row >= viewport.line_offset + height {
        viewport.line_offset = row.saturating_sub(height.saturating_sub(1));
    }

    let cursor_x = cursor_column(buffer, tab_size);
    let width = viewport.width.max(1) as u32;

    if cursor_x < viewport.horiz_offset {
        viewport.horiz_offset = cursor_x;
    } else if cursor_x >= viewport.horiz_offset + width {
        viewport.horiz_offset = cursor_x.saturating_sub(width.saturating_sub(1));
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/viewport.rs"]
mod tests;
