//! 移动光标、选择和增减光标的命令。
//!
//! 有多个光标时，每个各自移动，撞在一起的并成一个。

use super::state::EditorTabState;
use super::viewport::ScreenRow;
use super::vim::Purpose;
use crate::core::edit::Motion;
use crate::core::grapheme::graphemes;
use crate::core::Command;
use crate::models::{Cursor, Granularity, Pos, Selection};
use std::ops::Range;

/// 单词的一部分；其余的（空白、标点）都是隔开单词的。和双击选词一样，下划线算在单词里。
fn is_word(grapheme: &&str) -> bool {
    let first = grapheme.chars().next();
    first.is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
}

impl EditorTabState {
    /// 不改正文的命令。不认识的不管，返回 `false`。
    pub(super) fn apply_cursor_command(&mut self, command: &Command, tab_size: u8) -> bool {
        self.cancel_snippet_session();
        self.viewport.follow_cursor = true;
        let changed = match command {
            Command::AddCursorAbove => self.add_cursors_beside(Motion::Up),
            Command::AddCursorBelow => self.add_cursors_beside(Motion::Down),
            Command::AddCursorAtNextMatch => self.add_cursor_at_next_match(),
            Command::AddCursorAtAllMatches => self.add_cursors_at_all_matches(),
            Command::RemoveSecondaryCursors => {
                let had_more = self.is_multi_cursor();
                self.secondary_cursors.clear();
                had_more
            }
            Command::ClearSelection => {
                let had_selection = self.has_any_selection();
                let cursors = self.positions().map(Cursor::at).collect();
                self.set_cursors(cursors);
                had_selection
            }
            Command::SelectAll => {
                let last = self.buffer.len_lines() - 1;
                let end = (last, self.buffer.line_grapheme_len(last));
                self.set_cursors(vec![Cursor::selecting((0, 0), end)]);
                true
            }
            Command::SelectWord => self.select_units(Granularity::Word),
            Command::SelectLine => self.select_units(Granularity::Line),
            Command::Move(motion, count) => self.move_cursors(*motion, *count, false),
            Command::Select(motion, count) => self.move_cursors(*motion, *count, true),
            _ => return false,
        };
        self.follow_cursor(tab_size);
        changed
    }

    fn move_cursors(&mut self, motion: Motion, count: usize, extend: bool) -> bool {
        let before = self.cursors();
        let left = self.buffer.cursor_char_offset();
        // vim 的可视模式里，方向键也是接着选。
        let extend = extend || before[0].follows_caret();
        let moved = before
            .iter()
            .map(|cursor| self.moved(cursor, motion, count, extend));
        let moved: Vec<Option<Cursor>> = moved.collect();
        self.vim.failed = moved.iter().all(Option::is_none);
        if motion.is_jump() && !self.vim.failed {
            self.mark_jump(left);
        }
        let moved = moved.into_iter().zip(&before);
        let moved: Vec<Cursor> = moved
            .map(|(to, at)| to.unwrap_or_else(|| at.clone()))
            .collect();
        let deselects = !extend && self.has_any_selection();
        let changed = deselects || moved.iter().zip(&before).any(|(a, b)| a.pos != b.pos);
        if let Some(rows) = self.page(motion) {
            // 画面跟着翻一页，光标在屏幕上的位置不变。
            let rows = rows.saturating_mul(count as isize);
            let top = self.row_at(self.viewport.top(), rows);
            self.viewport.scroll_to(top);
        }
        self.set_cursors(moved);
        changed
    }

    /// 走 `count` 步之后的光标。vim 的移动走不通时没有。
    fn moved(&self, cursor: &Cursor, motion: Motion, count: usize, extend: bool) -> Option<Cursor> {
        let selected = cursor.selected();
        if let (false, Some(selected)) = (extend, selected) {
            // 有选区时按左右键是取消选区，光标停在那一头。
            let (start, end) = selected.range();
            match motion {
                Motion::Left => return Some(Cursor::at(start)),
                Motion::Right => return Some(Cursor::at(end)),
                _ => {}
            }
        }
        // 接着用 vim 的键选时，光标停在字上，起点那个字和光标下的字都在选区里。
        let visual = match extend && !motion.is_plain() {
            true => Some(self.as_visual(cursor)),
            false => cursor.follows_caret().then(|| cursor.clone()),
        };
        let cursor = visual.as_ref().unwrap_or(cursor);
        let from = cursor.pos;
        let goal_col = cursor.goal_col.unwrap_or_else(|| self.goal_at(from));
        let (pos, goal_col) = if motion.is_plain() {
            let on_char = self.vim.on_char && !extend;
            let step = |pos: &Pos| {
                let next = self.target(*pos, motion, goal_col, on_char);
                (next != *pos).then_some(next)
            };
            let walked = std::iter::successors(Some(from), step);
            let pos = walked.take(count + 1).last().unwrap_or(from);
            (pos, motion.is_vertical().then_some(goal_col))
        } else {
            let purpose = match extend {
                true => Purpose::Select,
                false => Purpose::Move,
            };
            let landing = self.vim_landing(from, motion, count, goal_col, purpose)?;
            (landing.pos, landing.goal_col)
        };
        if let Some(mut selection) = visual.as_ref().and_then(|cursor| cursor.selection.clone()) {
            selection.extend_to(pos, self.buffer.rope());
            return Some(Cursor {
                pos,
                selection: Some(selection),
                goal_col,
            });
        }
        let anchor = match extend {
            true => selected.map_or(cursor.pos, Selection::anchor),
            false => pos,
        };
        Some(Cursor {
            goal_col,
            ..Cursor::selecting(anchor, pos)
        })
    }

    /// 从 `pos` 移动一步到哪里，跳过折叠起来的行。走不动时留在原处。
    /// `on_char` 时光标停在字上，最后一个字就算行尾。
    fn target(&self, pos: Pos, motion: Motion, goal_col: usize, on_char: bool) -> Pos {
        let (row, col) = pos;
        let len = |row| self.buffer.line_grapheme_len(row);
        let end = len(row).saturating_sub(usize::from(on_char));
        match motion {
            Motion::Left | Motion::WordLeft if col == 0 => {
                let above = self.prev_visible_row_before(row);
                above.map_or(pos, |row| (row, len(row)))
            }
            Motion::Right | Motion::WordRight if col >= end => {
                let below = self.next_visible_row_after(row);
                below.map_or(pos, |row| (row, 0))
            }
            Motion::Left => (row, col - 1),
            Motion::Right => (row, col + 1),
            Motion::Up
            | Motion::Down
            | Motion::PageUp
            | Motion::PageDown
            | Motion::HalfPageUp
            | Motion::HalfPageDown => {
                let next = match motion {
                    Motion::Up => self.prev_visible_row_before(row).unwrap_or(row),
                    Motion::Down => self.next_visible_row_after(row).unwrap_or(row),
                    _ => {
                        let rows = self.page(motion).unwrap_or(0);
                        self.row_at(ScreenRow::text(row), rows).line
                    }
                };
                match next == row {
                    true => pos,
                    false => (next, self.col_at_goal(next, goal_col)),
                }
            }
            // 往左到前一个单词的开头，往右到后一个单词的开头。
            Motion::WordLeft => {
                let line = self.buffer.line(row);
                let before: Vec<&str> = graphemes(&line).take(col).collect();
                let gap = before.iter().rev().take_while(|g| !is_word(g)).count();
                let word = before.iter().rev().skip(gap).take_while(|g| is_word(g));
                (row, before.len() - gap - word.count())
            }
            Motion::WordRight => {
                let line = self.buffer.line(row);
                let mut after = graphemes(&line).skip(col).peekable();
                let mut skip = |word: bool| {
                    std::iter::from_fn(|| after.next_if(|g| is_word(g) == word)).count()
                };
                (row, col + skip(true) + skip(false))
            }
            Motion::LineStart => (row, 0),
            Motion::LineEnd => (row, len(row)),
            Motion::FileStart => (0, 0),
            Motion::FileEnd => {
                let last = self.buffer.len_lines() - 1;
                let row = self.prev_visible_row_at_or_before(last).unwrap_or(last);
                (row, len(row))
            }
            // 其余的是 vim 的，见 `vim_landing`。
            _ => pos,
        }
    }

    /// 翻一页（半页）走多少行，往上是负数；不是翻页就没有。整页留一行重叠，好接着往下看。
    fn page(&self, motion: Motion) -> Option<isize> {
        let page = self.viewport.height.saturating_sub(1).max(1) as isize;
        let half = (self.viewport.height / 2).max(1) as isize;
        match motion {
            Motion::PageUp => Some(-page),
            Motion::PageDown => Some(page),
            Motion::HalfPageUp => Some(-half),
            Motion::HalfPageDown => Some(half),
            _ => None,
        }
    }

    /// 每个光标的上面（或下面）再加一个，主光标换成新加的那个。
    fn add_cursors_beside(&mut self, motion: Motion) -> bool {
        let mut cursors = self.cursors();
        let beside = cursors.iter().map(|cursor| {
            let moved = self.moved(cursor, motion, 1, false);
            moved.filter(|moved| moved.pos.0 != cursor.pos.0)
        });
        let mut beside: Vec<Option<Cursor>> = beside.collect();
        let primary = beside[0].take();
        let added = primary.is_some() || beside.iter().any(Option::is_some);
        cursors.extend(beside.into_iter().flatten());
        cursors.splice(0..0, primary);
        self.set_cursors(cursors);
        added
    }

    /// 选中每个光标处的单词或整行。
    fn select_units(&mut self, granularity: Granularity) -> bool {
        let rope = self.buffer.rope();
        let selected = self.positions().map(|pos| {
            let (start, end) = Selection::from_pos(pos, granularity, rope).range();
            // 光标在行尾时后面没有单词。
            Cursor::selecting(start, end)
        });
        let selected: Vec<Cursor> = selected.collect();
        let changed = selected.iter().any(|cursor| cursor.selected().is_some());
        if changed {
            self.set_cursors(selected);
        }
        changed
    }

    /// 还没有选区时先选中单词，再按一次才去找下一处相同的内容。
    fn add_cursor_at_next_match(&mut self) -> bool {
        let Some(matches) = self.matches_of_selection() else {
            return self.select_units(Granularity::Word);
        };
        let taken: Vec<Range<usize>> = self.cursor_ranges().collect();
        let from = matches.partition_point(|range| range.start < taken[0].end);
        let mut candidates = matches[from..].iter().chain(&matches[..from]);
        let Some(next) = candidates.find(|range| !overlaps_any(range, &taken)) else {
            return false;
        };
        let mut cursors = self.cursors();
        cursors.insert(0, self.cursor_selecting(next));
        self.set_cursors(cursors);
        true
    }

    fn add_cursors_at_all_matches(&mut self) -> bool {
        if !self.buffer.has_selection() && !self.select_units(Granularity::Word) {
            return false;
        }
        let Some(matches) = self.matches_of_selection() else {
            return false;
        };
        let primary = self.cursors().swap_remove(0);
        let taken = [self.cursor_ranges().next().unwrap_or_default()];
        let others = matches
            .iter()
            .filter(|range| !overlaps_any(range, &taken))
            .map(|range| self.cursor_selecting(range));
        let cursors = std::iter::once(primary).chain(others).collect();
        self.set_cursors(cursors);
        true
    }

    /// 和主选区内容相同的所有位置，从前到后。
    fn matches_of_selection(&self) -> Option<Vec<Range<usize>>> {
        let wanted = self.buffer.get_selection_text()?;
        let len = wanted.chars().count();
        let (rope, text) = (self.buffer.rope(), self.buffer.text());
        let starts = text.match_indices(&wanted);
        let starts = starts.map(|(byte, _)| rope.byte_to_char(byte));
        Some(starts.map(|start| start..start + len).collect())
    }

    fn cursor_selecting(&self, range: &Range<usize>) -> Cursor {
        let pos = |offset| self.buffer.char_to_pos(offset);
        Cursor::selecting(pos(range.start), pos(range.end))
    }

    /// 把光标移到 `byte_offset`。目标不在屏幕上时把它放到中间，前后都看得见。
    pub(super) fn goto_byte_offset(&mut self, byte_offset: usize, tab_size: u8) {
        let rope = self.buffer.rope();
        let char_offset = rope.byte_to_char(byte_offset.min(rope.len_bytes()));
        let pos = self.buffer.char_to_pos(char_offset);
        self.set_cursors(vec![Cursor::at(pos)]);
        self.unfold_cursor();

        let row = ScreenRow::text(pos.0);
        if !self.screen_rows(&self.viewport).contains(&row) {
            let half = self.viewport.height as isize / 2;
            self.viewport.scroll_to(self.row_at(row, -half));
        }
        // 滚轮滚走之后，画面不再跟着光标；这里要它跟过来。
        self.viewport.follow_cursor = true;
        self.follow_cursor(tab_size);
    }

    /// 取出所有光标，第一个是主光标。
    pub(super) fn cursors(&self) -> Vec<Cursor> {
        let primary = Cursor {
            pos: self.buffer.cursor(),
            selection: self.buffer.selection().cloned(),
            goal_col: self.cursor_goal_col,
        };
        std::iter::once(primary)
            .chain(self.secondary_cursors.iter().cloned())
            .collect()
    }

    /// 换成这些光标，第一个是主光标，重叠的并成一个。
    pub(super) fn set_cursors(&mut self, cursors: Vec<Cursor>) {
        let mut cursors = crate::models::cursor::merge_overlapping(cursors).into_iter();
        let Some(primary) = cursors.next() else {
            return;
        };
        self.secondary_cursors = cursors.collect();
        self.cursor_goal_col = primary.goal_col;
        self.buffer.set_cursor(primary.pos.0, primary.pos.1);
        self.buffer.set_selection(primary.selection);
    }

    pub(super) fn positions(&self) -> impl Iterator<Item = Pos> + '_ {
        let secondary = self.secondary_cursors.iter().map(|cursor| cursor.pos);
        std::iter::once(self.buffer.cursor()).chain(secondary)
    }

    /// 这一行上有没有光标。
    pub fn has_cursor_on(&self, row: usize) -> bool {
        self.positions().any(|pos| pos.0 == row)
    }

    /// 每个光标选中的字符范围，没有选区时是空的。
    pub(crate) fn cursor_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let range = |pos: Pos, selection: Option<&Selection>| {
            let (start, end) = selection.map_or((pos, pos), Selection::range);
            self.buffer.pos_to_char(start)..self.buffer.pos_to_char(end)
        };
        let secondary = self.secondary_cursors.iter();
        let secondary = secondary.map(move |c| range(c.pos, c.selection.as_ref()));
        std::iter::once(range(self.buffer.cursor(), self.buffer.selection())).chain(secondary)
    }

    /// 所有光标的选区。
    pub fn selections(&self) -> impl Iterator<Item = &Selection> {
        let secondary = self.secondary_cursors.iter();
        let secondary = secondary.filter_map(|cursor| cursor.selection.as_ref());
        self.buffer.selection().into_iter().chain(secondary)
    }

    pub(super) fn has_any_selection(&self) -> bool {
        self.selections().any(|selection| !selection.is_empty())
    }

    /// 让光标留在看得见的地方：展开盖住它的折叠，必要时滚动。
    pub(super) fn follow_cursor(&mut self, tab_size: u8) {
        if self.viewport.follow_cursor {
            self.unfold_cursor();
        }
        self.keep_cursor_in_view(tab_size);
    }
}

fn overlaps_any(range: &Range<usize>, others: &[Range<usize>]) -> bool {
    let overlaps = |other: &Range<usize>| range.start < other.end && other.start < range.end;
    others.iter().any(overlaps)
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/motion.rs"]
mod tests;
