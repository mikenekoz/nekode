//! 鼠标在编辑区里点击和拖动。

use super::state::EditorTabState;
use crate::models::{Cursor, Granularity, Pos, Selection};

impl EditorTabState {
    pub fn place_cursor(
        &mut self,
        row: usize,
        col: usize,
        granularity: Granularity,
        tab_size: u8,
    ) -> bool {
        self.cancel_snippet_session();
        self.secondary_cursors.clear();
        // 单击也留一个空选区，接着拖动时就从这里开始选。
        self.select_with_mouse(Selection::from_pos(
            (row, col),
            granularity,
            self.buffer.rope(),
        ));
        self.follow_cursor(tab_size);
        true
    }

    pub fn add_cursor_at(&mut self, row: usize, col: usize, tab_size: u8) -> bool {
        let pos: Pos = (row, col);
        if self.buffer.cursor() == pos {
            return false;
        }
        self.cancel_snippet_session();
        let mut cursors = self.cursors();
        cursors.insert(0, Cursor::at(pos));
        self.set_cursors(cursors);
        self.viewport.follow_cursor = true;
        self.follow_cursor(tab_size);
        true
    }

    pub fn extend_selection(&mut self, row: usize, col: usize, tab_size: u8) -> bool {
        self.cancel_snippet_session();
        let selection = self.buffer.selection().cloned();
        let mut selection = selection.unwrap_or_else(|| {
            let cursor = self.buffer.cursor();
            Selection::between(cursor, cursor)
        });
        selection.extend_to((row, col), self.buffer.rope());
        self.select_with_mouse(selection);
        self.follow_cursor(tab_size);
        true
    }

    fn select_with_mouse(&mut self, selection: Selection) {
        let (row, col) = selection.cursor();
        self.buffer.set_cursor(row, col);
        self.buffer.set_selection(Some(selection));
        self.cursor_goal_col = None;
        self.viewport.follow_cursor = true;
    }

    pub fn end_selection_gesture(&mut self) -> bool {
        self.cancel_snippet_session();
        if !self.buffer.has_selection() {
            self.buffer.clear_selection();
        }
        true
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/mouse.rs"]
mod tests;
