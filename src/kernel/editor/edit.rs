//! 改正文的命令：输入、删除、剪贴板、撤销。
//!
//! 每个光标各改各的，都以改动前的正文为准，合起来是一次编辑，一次撤销就能还原。

use super::indent;
use super::state::{DiskState, EditorTabState};
use crate::core::edit::{Edit, Motion, Operator, Target};
use crate::core::text_window::column_of;
use crate::core::Command;
use crate::kernel::language::{EditingRules, IndentUnit};
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::Effect;
use crate::models::{Cursor, HistoryStep, Pos, Revision, TextBuffer, TextChange};
use std::ops::Range;

/// 一个光标处的改动：把 `range` 换成 `inserted`，然后选中 `inserted` 里的 `selected`，
/// 光标在它的末尾。
pub(super) struct CursorEdit {
    pub range: Range<usize>,
    pub inserted: String,
    pub selected: Range<usize>,
}

impl CursorEdit {
    /// 换上 `inserted`，光标停在它后面。
    pub fn replace(range: Range<usize>, inserted: impl Into<String>) -> Self {
        let inserted = inserted.into();
        let len = inserted.chars().count();
        Self {
            range,
            inserted,
            selected: len..len,
        }
    }

    /// 什么都不改，只把光标放到 `offset`。
    pub fn move_to(offset: usize) -> Self {
        Self::replace(offset..offset, "")
    }
}

impl EditorTabState {
    /// 返回界面要不要重画。
    pub fn apply_command(
        &mut self,
        command: Command,
        pane: usize,
        config: &EditorConfig,
    ) -> (bool, Vec<Effect>) {
        let tab_size = config.tab_size;
        if let Some(changed) = self.edit_lines(&command, tab_size) {
            return (changed, Vec::new());
        }
        let changed = match command {
            Command::InsertChar(ch) => self.insert_char(ch, config),
            Command::InsertNewline => self.insert_newline(config),
            Command::InsertTab => self.snippet_move_next(tab_size) || self.insert_tab(tab_size),
            Command::Edit(edit) => self.operate(&edit, tab_size),
            Command::Undo => {
                let step = self.history.undo();
                self.travel(step, tab_size)
            }
            Command::Redo => {
                let step = self.history.redo();
                self.travel(step, tab_size)
            }

            Command::Copy | Command::Cut => {
                let Some(text) = self.selected_text() else {
                    return (false, Vec::new());
                };
                let cut = Edit::new(Operator::Delete, Target::Selection);
                let changed = command == Command::Cut && self.operate(&cut, tab_size);
                return (changed, vec![Effect::SetClipboardText(text)]);
            }
            Command::Paste => {
                return (
                    false,
                    vec![Effect::RequestClipboardText { pane, put: None }],
                )
            }

            Command::EditorFoldToggle => self.fold_toggle_at_cursor(tab_size),
            Command::ToggleChange => self.toggle_change(self.buffer.cursor().0, tab_size),
            Command::RevertChange => self.revert_change(self.buffer.cursor().0, tab_size),
            Command::CloseChanges => self.close_changes(tab_size),
            Command::EditorFold => self.fold_close_at_cursor(tab_size),
            Command::EditorUnfold => self.fold_open_at_cursor(tab_size),

            command => self.apply_cursor_command(&command, tab_size),
        };
        (changed, Vec::new())
    }

    /// 只是越过正文里已经有的右括号或右引号时，也算打了它。
    fn type_at_cursors(
        &mut self,
        tab_size: u8,
        edit: impl Fn(&Self, Range<usize>) -> CursorEdit,
    ) -> bool {
        let version = self.edit_version;
        let changed = self.edit_at_cursors(tab_size, edit);
        self.vim.typed_over = changed && self.edit_version == version;
        changed
    }

    fn insert_char(&mut self, ch: char, config: &EditorConfig) -> bool {
        self.type_at_cursors(config.tab_size, |tab, range| {
            let next = tab.buffer.rope().get_char(range.end);
            let is_closing = matches!(ch, ')' | ']' | '}' | '"' | '\'');
            if is_closing && range.is_empty() && next == Some(ch) {
                return CursorEdit::move_to(range.end + 1);
            }
            let pairs = tab.editing_rules().pairs;
            let pair = pairs.iter().find(|(open, _)| *open == ch);
            let pair = pair.filter(|_| {
                config.auto_indent && !tab.writes_string_or_comment_at_char(range.start)
            });
            let Some((open, close)) = pair else {
                return CursorEdit::replace(range, ch);
            };
            // 有选中的内容就用这对括号包起来，仍然选着它。
            CursorEdit {
                inserted: format!("{open}{}{close}", tab.buffer.rope().slice(range.clone())),
                selected: 1..1 + range.len(),
                range,
            }
        })
    }

    pub(super) fn insert_newline(&mut self, config: &EditorConfig) -> bool {
        let line_break = self.buffer.line_break();
        let unit = self.indent_unit().text();
        self.edit_at_cursors(config.tab_size, |tab, range| {
            if !config.auto_indent {
                return CursorEdit::replace(range, line_break);
            }
            let at = range.start;
            let is_code = !tab.writes_string_or_comment_at_char(at);
            let indent = tab.line_indent_before(at);
            // 夹在一对空括号中间：右括号另起一行，光标停在中间缩进好的空行上。
            let block = tab.empty_block_around(range.clone());
            if let Some(block) = block.filter(|_| is_code) {
                let inner = format!("{line_break}{indent}{unit}");
                let caret = inner.chars().count();
                return CursorEdit {
                    range: block,
                    inserted: format!("{inner}{line_break}{indent}"),
                    selected: caret..caret,
                };
            }
            let deeper = is_code && tab.opens_block_before(at);
            let unit = if deeper { unit.as_str() } else { "" };
            CursorEdit::replace(range, format!("{line_break}{indent}{unit}"))
        })
    }

    /// 右边紧挨着右括号或右引号时越过它，一次一个；否则输入一级缩进。
    fn insert_tab(&mut self, tab_size: u8) -> bool {
        let unit = self.indent_unit();
        self.type_at_cursors(tab_size, |tab, range| {
            if tab.is_before_closing(range.end) {
                return CursorEdit::move_to(range.end + 1);
            }
            let text = match unit {
                IndentUnit::Tabs(_) => unit.text(),
                // 补到下一级的位置，不一定是整整一级。
                IndentUnit::Spaces(width) => {
                    let width = usize::from(width);
                    " ".repeat(width - tab.column_at(range.start, tab_size) % width)
                }
            };
            CursorEdit::replace(range, text)
        })
    }

    /// `offset` 处是不是打字时会自动补上的右括号或右引号。前面只有空白时不算，那是在缩进。
    fn is_before_closing(&self, offset: usize) -> bool {
        let rope = self.buffer.rope();
        let next = rope.get_char(offset);
        let mut pairs = self.editing_rules().pairs.iter();
        let Some((open, close)) = pairs.find(|(_, close)| Some(*close) == next) else {
            return false;
        };
        let line_start = rope.line_to_char(rope.char_to_line(offset));
        let mut before = rope.slice(line_start..offset).chars();
        // 引号左右一样，要看它是不是字符串的末尾。
        let is_closing = || {
            let byte_offset = rope.char_to_byte(offset);
            open != close || self.syntax().is_some_and(|s| s.is_string_end(byte_offset))
        };
        !before.all(char::is_whitespace) && is_closing()
    }

    /// 粘贴进来或者由补全插入的文字，换掉选中的内容。行数和光标数一样时，一个光标分一行。
    pub fn insert_text(&mut self, text: &str, tab_size: u8) -> bool {
        if text.is_empty() {
            return false;
        }
        let mut starts: Vec<usize> = self.cursor_ranges().map(|range| range.start).collect();
        starts.sort_unstable();
        let lines = text.split('\n');
        let lines: Vec<&str> = lines.map(|line| line.trim_end_matches('\r')).collect();
        let text = lines.join(self.buffer.line_break());
        let one_each = lines.len() == starts.len() && !text.ends_with('\n');
        self.edit_at_cursors(tab_size, |_, range| {
            let index = starts.partition_point(|start| *start < range.start);
            let text = match one_each && starts.len() > 1 {
                true => lines[index],
                false => &text,
            };
            CursorEdit::replace(range, text)
        })
    }

    /// 常规按键的编辑：有选中的内容就动它，没有才看 `target`。
    fn operate(&mut self, edit: &Edit, tab_size: u8) -> bool {
        match edit.operator {
            Operator::Comment => {
                let rows: Vec<usize> = self.covered_rows().collect();
                self.toggle_comment(&rows, tab_size)
            }
            Operator::Delete => self.edit_at_cursors(tab_size, |tab, range| {
                let plain = tab.plain_range(edit.target, range.start);
                let range = match range.is_empty() {
                    true => plain.unwrap_or(range),
                    false => range,
                };
                CursorEdit::replace(range, "")
            }),
            _ => false,
        }
    }

    /// 常规按键要动的那一段，字符偏移；`Target` 是 vim 的就没有。
    fn plain_range(&self, target: Target, at: usize) -> Option<Range<usize>> {
        Some(match target {
            Target::Selection => at..at,
            Target::Backspace => self.backspace_start(at, self.indent_unit())..at,
            Target::Motion(Motion::Left) => self.char_offset_before(at)..at,
            Target::Motion(Motion::Right) => at..self.char_offset_after(at),
            Target::RestOfLine => self.rest_of_line(at),
            Target::Line => self.whole_line(at),
            _ => return None,
        })
    }

    /// 前一个字素的起点；在行首时是上一行内容的终点，换行符整个算一个。
    fn char_offset_before(&self, offset: usize) -> usize {
        self.buffer
            .pos_to_char(match self.buffer.char_to_pos(offset) {
                (0, 0) => (0, 0),
                (row, 0) => (row - 1, self.buffer.line_grapheme_len(row - 1)),
                (row, col) => (row, col - 1),
            })
    }

    /// 退格删到哪里。前面全是缩进用的空格时，一次退回上一级。
    fn backspace_start(&self, offset: usize, unit: IndentUnit) -> usize {
        let rope = self.buffer.rope();
        let depth = offset - rope.line_to_char(rope.char_to_line(offset));
        let is_indent = || {
            rope.chars_at(offset)
                .reversed()
                .take(depth)
                .all(|ch| ch == ' ')
        };
        match unit {
            IndentUnit::Spaces(width) if depth > 0 && is_indent() => {
                offset - 1 - (depth - 1) % usize::from(width)
            }
            _ => self.char_offset_before(offset),
        }
    }

    /// `offset` 在屏幕上是这一行的第几列。
    fn column_at(&self, offset: usize, tab_size: u8) -> usize {
        let (row, _) = self.buffer.char_to_pos(offset);
        let line = self.buffer.line(row);
        let before = offset - self.buffer.rope().line_to_char(row);
        let index = line.char_indices().nth(before);
        column_of(
            &line,
            index.map_or(line.len(), |(index, _)| index),
            tab_size,
        ) as usize
    }

    fn char_offset_after(&self, offset: usize) -> usize {
        let (row, col) = self.buffer.char_to_pos(offset);
        match col < self.buffer.line_grapheme_len(row) {
            true => self.buffer.pos_to_char((row, col + 1)),
            false => self.buffer.rope().line_to_char(row + 1),
        }
    }

    /// 到行尾为止；已经在行尾就是换行符。
    fn rest_of_line(&self, offset: usize) -> Range<usize> {
        let (row, _) = self.buffer.char_to_pos(offset);
        let len = self.buffer.line_grapheme_len(row);
        let end = self.buffer.pos_to_char((row, len));
        match offset < end {
            true => offset..end,
            false => offset..self.char_offset_after(offset),
        }
    }

    fn whole_line(&self, offset: usize) -> Range<usize> {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(offset);
        rope.line_to_char(row)..rope.line_to_char(row + 1)
    }

    fn editing_rules(&self) -> EditingRules {
        EditingRules::of(self.language())
    }

    /// 文件里用什么缩进就是什么；还没有缩进时看语言。
    pub fn indent_unit(&self) -> IndentUnit {
        indent::used_in(self.buffer.rope()).unwrap_or_else(|| {
            let language = self.language();
            language.map_or(IndentUnit::Tabs(1), |language| language.default_indent())
        })
    }

    /// `range` 夹在 `{ }` 这样一对括号中间，两边只隔着空白时，括号之间的范围。
    fn empty_block_around(&self, range: Range<usize>) -> Option<Range<usize>> {
        let rope = self.buffer.rope();
        let is_blank = |ch: &char| ch.is_whitespace() && !matches!(ch, '\n' | '\r');
        let before = rope.chars_at(range.start).reversed().take_while(is_blank);
        let after = rope.chars_at(range.end).take_while(is_blank);
        let block = range.start - before.count()..range.end + after.count();
        let open = rope.get_char(block.start.checked_sub(1)?)?;
        let close = rope.get_char(block.end)?;
        let blocks = self.editing_rules().blocks;
        blocks.contains(&(open, close)).then_some(block)
    }

    /// 这一行在 `cursor` 之前的最后一个字符是不是引出下一级的，比如 Python 的冒号。
    fn opens_block_before(&self, cursor: usize) -> bool {
        let rope = self.buffer.rope();
        let line = rope.line_to_char(rope.char_to_line(cursor))..cursor;
        let last = rope
            .chars_at(cursor)
            .reversed()
            .take(line.len())
            .find(|ch| !matches!(ch, ' ' | '\t'));
        last.is_some() && last == self.editing_rules().block_start
    }

    /// `cursor` 所在行开头的空白，到 `cursor` 为止。
    pub(crate) fn line_indent_before(&self, cursor: usize) -> String {
        let rope = self.buffer.rope();
        let line_start = rope.line_to_char(rope.char_to_line(cursor));
        rope.slice(line_start..cursor)
            .chars()
            .take_while(|ch| matches!(ch, ' ' | '\t'))
            .collect()
    }

    /// 所有选中的内容，从前到后，一个选区一行。
    fn selected_text(&self) -> Option<String> {
        let mut ranges: Vec<Range<usize>> = self.cursor_ranges().collect();
        ranges.retain(|range| !range.is_empty());
        ranges.sort_unstable_by_key(|range| range.start);
        let rope = self.buffer.rope();
        let pieces: Vec<String> = ranges
            .into_iter()
            .map(|range| rope.slice(range).to_string())
            .collect();
        (!pieces.is_empty()).then(|| pieces.join("\n"))
    }

    /// 每个光标做一处改动，`edit(选中的范围)` 给出改什么；没有选区时范围是空的。
    pub(super) fn edit_at_cursors(
        &mut self,
        tab_size: u8,
        edit: impl Fn(&Self, Range<usize>) -> CursorEdit,
    ) -> bool {
        let edits = self.cursor_ranges().map(|range| edit(self, range));
        let edits = edits.collect();
        self.commit_cursor_edits(edits, tab_size)
    }

    /// 应用每个光标处的改动，和光标一一对应。
    pub(super) fn commit_cursor_edits(&mut self, edits: Vec<CursorEdit>, tab_size: u8) -> bool {
        let ranges: Vec<Range<usize>> = self.cursor_ranges().collect();
        let mut edits: Vec<(usize, CursorEdit)> = edits.into_iter().enumerate().collect();
        edits.sort_by_key(|(index, edit)| (edit.range.start, ranges[*index].start));

        let mut changes = Vec::with_capacity(edits.len());
        let mut selections = vec![(0, 0); edits.len()];
        // 前面的改动把后面的内容推走了多远。
        let (mut added, mut removed) = (0, 0);
        let (mut done, mut selection) = (0, (0, 0));
        for (index, mut edit) in edits {
            if edit.range.start < done {
                // 和前一个光标要改的地方重叠，比如同一行上有两个光标都要删掉整行。
                // 只补上还没删到的部分，光标和它停在一起。
                edit.range = done..edit.range.end.max(done);
                edit.inserted.clear();
            } else {
                let start = edit.range.start + added - removed;
                selection = (start + edit.selected.start, start + edit.selected.end);
            }
            selections[index] = selection;
            done = edit.range.end;
            added += edit.inserted.chars().count();
            removed += edit.range.len();
            if !edit.range.is_empty() || !edit.inserted.is_empty() {
                changes.push(self.buffer.change(edit.range, &edit.inserted));
            }
        }
        changes.reverse();

        self.viewport.follow_cursor = true;
        if !changes.is_empty() {
            let place = |buffer: &TextBuffer| cursors_at(buffer, &selections);
            self.apply_edit(changes, place, tab_size);
            return true;
        }
        let cursors = cursors_at(&self.buffer, &selections);
        let moved = self.has_any_selection() || cursors.iter().map(|c| c.pos).ne(self.positions());
        if moved {
            self.set_cursors(cursors);
            self.follow_cursor(tab_size);
        }
        moved
    }

    /// 把这些范围换成新的文字，算一次编辑，光标和选区跟着原来的内容走。
    /// 范围从前到后排列，互不重叠。
    pub(in crate::kernel) fn replace_ranges(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        tab_size: u8,
    ) -> bool {
        // 从后往前改，前面的位置就不会被推走。
        let changes: Vec<TextChange> = edits
            .into_iter()
            .rev()
            .map(|(range, text)| self.buffer.change(range, &text))
            .filter(|change| change.deleted != change.inserted)
            .collect();
        if changes.is_empty() {
            return false;
        }

        let shift = |offset, _| changes.iter().fold(offset, |at, change| change.shift(at));
        let selections = self.moved_selections(shift);
        let place = |buffer: &TextBuffer| cursors_at(buffer, &selections);
        self.apply_edit(changes, place, tab_size);
        true
    }

    /// 每个光标（选区另一头，位置）的偏移，经过 `moved(原来的偏移, 是不是选区的起点)`。
    pub(super) fn moved_selections(
        &self,
        moved: impl Fn(usize, bool) -> usize,
    ) -> Vec<(usize, usize)> {
        let cursors = self.cursors();
        let selections = cursors.iter().map(|cursor| {
            let at = self.buffer.pos_to_char(cursor.head());
            let anchor = self.buffer.pos_to_char(cursor.tail());
            (moved(anchor, anchor < at), moved(at, at < anchor))
        });
        selections.collect()
    }

    /// 所有编辑都经过这里：记进撤销历史，再更新依赖正文的东西。`place` 看着改完的正文放光标。
    pub(super) fn apply_edit(
        &mut self,
        changes: Vec<TextChange>,
        place: impl FnOnce(&TextBuffer) -> Vec<Cursor>,
        tab_size: u8,
    ) {
        let before: Vec<Pos> = self.positions().collect();
        self.buffer.apply(&changes);
        self.set_cursors(place(&self.buffer));
        self.snippet_apply_edit(&changes);
        self.history
            .push(changes.clone(), before, self.positions().collect());
        self.finish_change(changes, tab_size);
    }

    /// 末尾没有换行就补一个，光标和正在填的片段都不动。空文件不补。
    pub(super) fn end_with_newline(&mut self, tab_size: u8) -> bool {
        let end = self.buffer.len_chars();
        let last = end.checked_sub(1).map(|at| self.buffer.rope().char(at));
        if last.is_none_or(|last| last == '\n') {
            return false;
        }
        let changes = vec![self.buffer.change(end..end, self.buffer.line_break())];
        self.buffer.apply(&changes);
        let cursors = self.positions().collect();
        self.history.amend(changes.clone(), cursors);
        self.finish_change(changes, tab_size);
        true
    }

    /// 撤销或重做一步。
    pub(super) fn travel(&mut self, step: Option<HistoryStep>, tab_size: u8) -> bool {
        let Some(step) = step else {
            return false;
        };
        self.cancel_snippet_session();
        self.buffer.apply(&step.changes);
        self.set_cursors(step.cursors.into_iter().map(Cursor::at).collect());
        self.viewport.follow_cursor = true;
        self.finish_change(step.changes, tab_size);
        true
    }

    fn finish_change(&mut self, changes: Vec<TextChange>, tab_size: u8) {
        self.follow_changes(&changes);
        self.update_changes(&changes);
        self.preview = None;
        self.last_changes = changes;
        self.edit_version += 1;
        self.dirty = self.history.is_dirty();
        self.unfold_cursor();
        self.follow_cursor(tab_size);
    }

    /// 写盘成功。写盘期间可能又有了新的编辑，或者撤销回了写盘时的内容，所以要重新算 `dirty`。
    pub fn on_saved(&mut self, written: Revision) {
        self.history.mark_saved(written);
        self.dirty = self.history.is_dirty();
        self.disk_state = DiskState::InSync;
        // 编辑时只看碰到的地方，攒久了分法可能不够好。
        self.refresh_changes();
    }
}

/// 按（选区另一头，位置）的偏移放光标。
pub(super) fn cursors_at(buffer: &TextBuffer, selections: &[(usize, usize)]) -> Vec<Cursor> {
    let pos = |offset| buffer.char_to_pos(offset);
    let selections = selections.iter();
    selections
        .map(|(anchor, at)| Cursor::selecting(pos(*anchor), pos(*at)))
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/edit.rs"]
mod tests;
