//! 屏幕上的每一行是源码的哪里，以及怎样滚动。
//!
//! 一行源码不一定正好占屏幕上的一行：折叠起来的不占，上面摊开了旧内容的、下面跟着图片的
//! 要多占几行。

use crate::core::text_window::column_of;
use crate::models::{Cursor, Pos, TextBuffer};
use std::collections::BTreeMap;

use super::state::{EditorTabState, EditorViewportState};

/// 每一行源码下面另外空出几行，给图片留地方；没有写的不空。
pub type ExtraRows = BTreeMap<usize, usize>;

/// 屏幕上的一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScreenRow {
    pub line: usize,
    /// 0 是源码第 `line` 行的文字，负数是它上面的第几行，正数是它下面的第几行。
    pub part: isize,
}

impl ScreenRow {
    pub fn text(line: usize) -> Self {
        Self { line, part: 0 }
    }

    pub fn is_text(self) -> bool {
        self.part == 0
    }
}

/// 光标在第几列，从行首数起。
pub fn cursor_column(buffer: &TextBuffer, tab_size: u8) -> u32 {
    let (row, col) = buffer.cursor();
    column_of(&buffer.line(row), col, tab_size)
}

impl EditorTabState {
    /// 按 `view` 的滚动位置，屏幕上从上到下是哪几行。
    pub fn screen_rows(&self, view: &EditorViewportState) -> Vec<ScreenRow> {
        let last = self.buffer.len_lines().saturating_sub(1);
        let mut top = view.top();
        if top.line > last {
            top = ScreenRow::text(last);
        }
        if self.is_folded_away(top.line) {
            let Some(line) = self.next_visible_row_after(top.line) else {
                return Vec::new();
            };
            top = ScreenRow::text(line);
        }
        std::iter::successors(Some(top), |row| self.row_below(*row))
            .take(view.height.max(1))
            .collect()
    }

    /// 从 `from` 往下（负数往上）走 `rows` 行到哪里，到头为止。
    pub(super) fn row_at(&self, from: ScreenRow, rows: isize) -> ScreenRow {
        let step = |row: &ScreenRow| match rows < 0 {
            true => self.row_above(*row),
            false => self.row_below(*row),
        };
        let walked = std::iter::successors(Some(from), step);
        walked.take(rows.unsigned_abs() + 1).last().unwrap_or(from)
    }

    fn row_below(&self, row: ScreenRow) -> Option<ScreenRow> {
        if row.part < self.rows_around(row.line).1 as isize {
            let part = row.part + 1;
            return Some(ScreenRow { part, ..row });
        }
        let line = self.next_visible_row_after(row.line)?;
        let part = -(self.rows_around(line).0 as isize);
        Some(ScreenRow { line, part })
    }

    fn row_above(&self, row: ScreenRow) -> Option<ScreenRow> {
        if row.part > -(self.rows_around(row.line).0 as isize) {
            let part = row.part - 1;
            return Some(ScreenRow { part, ..row });
        }
        let line = self.prev_visible_row_before(row.line)?;
        let part = self.rows_around(line).1 as isize;
        Some(ScreenRow { line, part })
    }

    /// 第 `line` 行上面和下面各多占几行。
    fn rows_around(&self, line: usize) -> (usize, usize) {
        let (above, below) = self.old_rows_around(line);
        (above, below + self.extra_rows_below(line))
    }

    pub(super) fn extra_rows_below(&self, line: usize) -> usize {
        self.extra_rows.get(&line).copied().unwrap_or(0)
    }

    /// 滚动位置不超出文件；跟着光标时，保证光标在屏幕上。
    pub fn scroll_into_view(&self, view: &mut EditorViewportState, tab_size: u8) {
        let last = self.buffer.len_lines().saturating_sub(1);
        view.line_offset = view.line_offset.min(last);
        let (above, below) = self.rows_around(view.line_offset);
        view.part_offset = view.part_offset.clamp(-(above as isize), below as isize);
        if !view.follow_cursor {
            return;
        }

        let cursor = ScreenRow::text(self.buffer.cursor().0);
        if cursor < view.top() {
            view.scroll_to(cursor);
        } else if !self.screen_rows(view).contains(&cursor) {
            view.scroll_to(self.row_at(cursor, 1 - view.height.max(1) as isize));
        }

        let cursor_x = cursor_column(&self.buffer, tab_size);
        let width = view.width.max(1) as u32;
        if cursor_x < view.horiz_offset {
            view.horiz_offset = cursor_x;
        } else if cursor_x >= view.horiz_offset + width {
            view.horiz_offset = cursor_x.saturating_sub(width.saturating_sub(1));
        }
    }

    /// 文件可能变短了，够不到的地方停在最后。
    pub(super) fn restore_view(&mut self, (row, col): Pos, top: usize) -> bool {
        let last = self.buffer.len_lines().saturating_sub(1);
        let row = row.min(last);
        let col = col.min(self.buffer.line_grapheme_len(row));
        self.set_cursors(vec![Cursor::at((row, col))]);
        self.viewport.follow_cursor = false;
        self.viewport.scroll_to(ScreenRow::text(top.min(last)));
        true
    }

    pub(super) fn keep_cursor_in_view(&mut self, tab_size: u8) {
        let mut view = self.viewport;
        self.scroll_into_view(&mut view, tab_size);
        self.viewport = view;
    }

    /// 换掉各行下面空出来的行数，返回有没有变。
    pub(super) fn set_extra_rows(&mut self, rows: ExtraRows, tab_size: u8) -> bool {
        if self.extra_rows == rows {
            return false;
        }
        self.extra_rows = rows;
        self.keep_cursor_in_view(tab_size);
        true
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/viewport.rs"]
mod tests;
