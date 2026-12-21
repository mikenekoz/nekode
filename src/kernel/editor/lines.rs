//! 以整行为单位的编辑：缩进、注释、移动、复制。
//!
//! 每个光标或选区覆盖若干行，相邻的行并成一段。所有光标的改动合成一次编辑，
//! 一次撤销就能还原，光标和选区跟着原来的内容走。

use super::state::EditorTabState;
use crate::core::Command;
use crate::models::cursor_set;
use crate::models::edit_op::BatchEdit;
use crate::models::{slice_to_cow, EditOp, Granularity, OpId, OpKind, Selection, TextBuffer};
use compact_str::CompactString;
use std::ops::{Range, RangeInclusive};

type Pos = (usize, usize);
type Block = RangeInclusive<usize>;

/// 在一行里删掉几个字符再插入一段文字。
struct RowEdit {
    row: usize,
    col: usize,
    remove: usize,
    insert: String,
    /// 光标正好在 `col` 上时，是否被插入的文字推到后面。
    pushes_cursor: bool,
}

impl RowEdit {
    fn at_line_start(row: usize, remove: usize, insert: &str) -> Self {
        Self {
            row,
            col: 0,
            remove,
            insert: insert.to_string(),
            pushes_cursor: true,
        }
    }

    /// `is_start` 表示这是选区的起点：它留在原处，让插入的文字也落在选区里。
    fn moved(&self, (row, col): Pos, is_start: bool) -> Pos {
        let pushed = col > self.col || (col == self.col && self.pushes_cursor && !is_start);
        if row != self.row || !pushed {
            return (row, col);
        }
        let rest = col.saturating_sub(self.col + self.remove);
        (row, self.col + self.insert.chars().count() + rest)
    }
}

impl EditorTabState {
    /// 执行按行编辑的命令。不是这类命令时返回 `None`，否则返回内容是否变了。
    pub(super) fn edit_lines(&mut self, command: &Command, tab_size: u8) -> Option<bool> {
        let changed = match command {
            // Tab 在代码片段里是跳到下一个占位符；没有选区时只是输入一个 Tab。
            Command::InsertTab if self.snippet_session.is_none() && self.has_any_selection() => {
                self.indent_lines(tab_size)
            }
            Command::Outdent if self.snippet_move_prev(tab_size) => true,
            Command::Outdent => self.outdent_lines(tab_size),
            Command::ToggleComment => self.toggle_comment(tab_size),
            Command::MoveLineUp => self.move_lines_up(tab_size),
            Command::MoveLineDown => self.move_lines_down(tab_size),
            Command::DuplicateLineUp => self.duplicate_lines(false, tab_size),
            Command::DuplicateLineDown => self.duplicate_lines(true, tab_size),
            _ => return None,
        };
        Some(changed)
    }

    fn has_any_selection(&self) -> bool {
        self.buffer.has_selection()
            || self
                .secondary_cursors
                .iter()
                .any(|cursor| cursor.selection.as_ref().is_some_and(|s| !s.is_empty()))
    }

    fn indent_lines(&mut self, tab_size: u8) -> bool {
        let unit = self.indent_unit().as_str();
        let edits = self.covered_rows().filter_map(|row| {
            let blank = line(&self.buffer, row).trim().is_empty();
            (!blank).then(|| RowEdit::at_line_start(row, 0, unit))
        });
        let edits = edits.collect();
        self.edit_rows(edits, tab_size)
    }

    /// 去掉一级缩进：按这一行自己的写法，去掉 Tab 或者空格。
    fn outdent_lines(&mut self, tab_size: u8) -> bool {
        let unit = self.indent_unit().as_str().len();
        let edits = self.covered_rows().filter_map(|row| {
            let line = line(&self.buffer, row);
            let leading = |ch: char, most: usize| {
                let same = line.chars().take_while(|c| *c == ch);
                same.take(most).count()
            };
            let remove = match leading('\t', unit) {
                0 => leading(' ', tab_size as usize),
                tabs => tabs,
            };
            (remove > 0).then(|| RowEdit::at_line_start(row, remove, ""))
        });
        let edits = edits.collect();
        self.edit_rows(edits, tab_size)
    }

    /// 都已经是注释就去掉注释，否则全部加上。空行不管，除非选中的只有空行。
    fn toggle_comment(&mut self, tab_size: u8) -> bool {
        let Some((open, close)) = self.language().and_then(|lang| lang.comment_markers()) else {
            return false;
        };
        let lines: Vec<(usize, String)> = self
            .covered_rows()
            .map(|row| (row, line(&self.buffer, row)))
            .collect();
        let has_text = lines.iter().any(|(_, line)| !line.trim().is_empty());
        let lines: Vec<_> = lines
            .into_iter()
            .filter(|(_, line)| !has_text || !line.trim().is_empty())
            .collect();

        let indent_of = |line: &str| line.chars().take_while(|c| c.is_whitespace()).count();
        let is_comment = |line: &str| {
            let text = line.trim();
            text.starts_with(open) && text.ends_with(close)
        };

        let mut edits = Vec::new();
        if lines.iter().all(|(_, line)| is_comment(line)) {
            for (row, line) in &lines {
                let col = indent_of(line);
                let text = line.trim();
                let body = &text[open.len()..];
                let body = body.strip_suffix(close).unwrap_or_default();
                let trimmed = body.strip_prefix(' ').unwrap_or(body);
                let leading = body.len() - trimmed.len();
                let trailing = usize::from(!close.is_empty() && trimmed.ends_with(' '));
                let mut remove = |col: usize, count: usize| {
                    if count > 0 {
                        edits.push(RowEdit {
                            row: *row,
                            col,
                            remove: count,
                            insert: String::new(),
                            pushes_cursor: true,
                        });
                    }
                };
                remove(col, open.len() + leading);
                let end = col + text.chars().count();
                remove(end - close.len() - trailing, close.len() + trailing);
            }
        } else {
            // 对齐到最浅的那一行，保持代码块原来的形状。
            let indent = lines.iter().map(|(_, line)| indent_of(line)).min();
            let indent = indent.unwrap_or(0);
            for (row, line) in &lines {
                edits.push(RowEdit {
                    row: *row,
                    col: indent,
                    remove: 0,
                    insert: format!("{open} "),
                    pushes_cursor: true,
                });
                if !close.is_empty() {
                    edits.push(RowEdit {
                        row: *row,
                        col: line.chars().count(),
                        remove: 0,
                        insert: format!(" {close}"),
                        pushes_cursor: false,
                    });
                }
            }
        }
        self.edit_rows(edits, tab_size)
    }

    /// 上一行挪到这一段下面。
    fn move_lines_up(&mut self, tab_size: u8) -> bool {
        let blocks = self.blocks();
        let mut edits = Vec::new();
        for block in blocks.iter().filter(|block| *block.start() > 0) {
            let above = block.start() - 1;
            let start = self.buffer.rope().line_to_char(above);
            let content = content_range(&self.buffer, above);
            let block_start = self.buffer.rope().line_to_char(*block.start());
            let text = text(&self.buffer, content.clone());
            let ending = self.text_of(content.end..block_start);
            let block_end = content_range(&self.buffer, *block.end()).end;
            edits.push(self.replace(start..block_start, String::new()));
            edits.push(self.replace(block_end..block_end, ending + &text));
        }
        let shift = |block: usize| -isize::from(*blocks[block].start() > 0);
        self.shift_blocks(edits, &blocks, shift, tab_size)
    }

    /// 下一行挪到这一段上面。
    fn move_lines_down(&mut self, tab_size: u8) -> bool {
        let blocks = self.blocks();
        let last_row = self.buffer.len_lines() - 1;
        let mut edits = Vec::new();
        for block in blocks.iter().filter(|block| *block.end() < last_row) {
            let block_start = self.buffer.rope().line_to_char(*block.start());
            let block_end = content_range(&self.buffer, *block.end()).end;
            let below = content_range(&self.buffer, block.end() + 1);
            let ending = self.text_of(block_end..below.start);
            let text = text(&self.buffer, below.clone());
            edits.push(self.replace(block_start..block_start, text + &ending));
            edits.push(self.replace(block_end..below.end, String::new()));
        }
        let shift = |block: usize| isize::from(*blocks[block].end() < last_row);
        self.shift_blocks(edits, &blocks, shift, tab_size)
    }

    /// 复制这一段。`below` 决定光标留在下面那份还是上面那份。
    fn duplicate_lines(&mut self, below: bool, tab_size: u8) -> bool {
        let blocks = self.blocks();
        let mut edits = Vec::new();
        for block in &blocks {
            let start = self.buffer.rope().line_to_char(*block.start());
            let end = content_range(&self.buffer, *block.end()).end;
            let copy = self.text_of(start..end) + "\n";
            edits.push(self.replace(start..start, copy));
        }
        let shift = |block: usize| {
            let copied = &blocks[..block + usize::from(below)];
            copied.iter().map(|b| b.clone().count() as isize).sum()
        };
        self.shift_blocks(edits, &blocks, shift, tab_size)
    }

    fn text_of(&self, range: Range<usize>) -> String {
        text(&self.buffer, range)
    }

    fn replace(&self, range: Range<usize>, inserted: String) -> BatchEdit {
        BatchEdit {
            start: range.start,
            end: range.end,
            deleted: CompactString::new(self.text_of(range)),
            inserted: CompactString::new(inserted),
        }
    }

    /// 光标和选区覆盖的行，相邻的并成一段，从上到下排列。
    fn blocks(&self) -> Vec<Block> {
        let secondary = self.secondary_cursors.iter();
        let secondary = secondary.map(|c| covered(c.pos, c.selection.as_ref()));
        let primary = covered(self.buffer.cursor(), self.buffer.selection());
        let mut rows: Vec<Block> = secondary.chain([primary]).collect();
        rows.sort_by_key(|block| *block.start());

        let mut merged: Vec<Block> = Vec::with_capacity(rows.len());
        for block in rows {
            match merged.last_mut() {
                Some(last) if *block.start() <= last.end() + 1 => {
                    *last = *last.start()..=(*last.end()).max(*block.end());
                }
                _ => merged.push(block),
            }
        }
        merged
    }

    fn covered_rows(&self) -> impl Iterator<Item = usize> {
        self.blocks().into_iter().flatten()
    }

    fn edit_rows(&mut self, mut edits: Vec<RowEdit>, tab_size: u8) -> bool {
        // 从后往前，前面的改动不影响后面的位置。
        edits.sort_by_key(|edit| std::cmp::Reverse((edit.row, edit.col)));
        let batch = edits.iter().map(|edit| {
            let start = self.buffer.rope().line_to_char(edit.row) + edit.col;
            self.replace(start..start + edit.remove, edit.insert.clone())
        });
        let batch = batch.collect();
        let moved = |_: Pos, pos: Pos, is_start: bool| {
            let edits = edits.iter();
            edits.fold(pos, |pos, edit| edit.moved(pos, is_start))
        };
        self.commit_lines(batch, moved, tab_size)
    }

    /// 应用这些改动，并把每段里的光标和选区移动 `shift(段的序号)` 行。
    fn shift_blocks(
        &mut self,
        edits: Vec<BatchEdit>,
        blocks: &[Block],
        shift: impl Fn(usize) -> isize,
        tab_size: u8,
    ) -> bool {
        // 选区的终点可能在段的下一行开头，所以按光标所属的段来移，而不是按它自己那一行。
        let moved = |first: Pos, (row, col): Pos, _: bool| {
            let block = blocks.iter().position(|block| block.contains(&first.0));
            let rows = block.map_or(0, &shift);
            (row.saturating_add_signed(rows), col)
        };
        self.commit_lines(edits, moved, tab_size)
    }

    /// `moved(所在选区的起点, 位置, 是不是选区起点)` 给出改动之后的位置。
    fn commit_lines(
        &mut self,
        mut edits: Vec<BatchEdit>,
        moved: impl Fn(Pos, Pos, bool) -> Pos,
        tab_size: u8,
    ) -> bool {
        if edits.is_empty() {
            return false;
        }
        self.cancel_snippet_session();
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.start));

        let cursor_before = self.buffer.cursor();
        let extra_before = cursor_set::secondary_cursor_positions(&self.secondary_cursors);
        let mut cursors = self.take_cursors();
        let kind = OpKind::Batch { edits };
        let mut rope = self.buffer.rope().clone();
        kind.apply(&mut rope);
        self.buffer.set_rope(rope);

        for cursor in &mut cursors {
            let selection = cursor.selection.take().filter(|s| !s.is_empty());
            cursor.goal_col = None;
            let Some(selection) = selection else {
                cursor.pos = moved(cursor.pos, cursor.pos, false);
                continue;
            };
            let first = selection.range().0;
            let last_row = self.buffer.len_lines() - 1;
            let place = |pos: Pos| match moved(first, pos, pos == first) {
                // 选区原来停在下一行开头，而这一段移到了文件末尾，后面没有行了。
                (row, _) if row > last_row => (last_row, self.buffer.line_grapheme_len(last_row)),
                pos => pos,
            };
            let mut selected = Selection::new(place(selection.anchor()), Granularity::Char);
            selected.update_cursor(place(selection.cursor()), self.buffer.rope());
            cursor.pos = selected.cursor();
            cursor.selection = Some(selected);
        }
        self.put_cursors(cursors);

        let op = EditOp {
            id: OpId::new(),
            parent: self.history.head(),
            kind,
            cursor_before,
            cursor_after: self.buffer.cursor(),
            extra_cursors_before: Some(extra_before),
            extra_cursors_after: Some(cursor_set::secondary_cursor_positions(
                &self.secondary_cursors,
            )),
        };
        self.apply_edit_op(op, tab_size);
        true
    }
}

/// 选区停在某行开头时，那一行还没有选中任何内容，不算在内。
fn covered(pos: Pos, selection: Option<&Selection>) -> Block {
    match selection.filter(|s| !s.is_empty()).map(|s| s.range()) {
        Some((start, end)) if end.1 == 0 && end.0 > start.0 => start.0..=end.0 - 1,
        Some((start, end)) => start.0..=end.0,
        None => pos.0..=pos.0,
    }
}

/// 一行内容的范围，不含换行符。
fn content_range(buffer: &TextBuffer, row: usize) -> Range<usize> {
    let start = buffer.rope().line_to_char(row);
    start..start + line(buffer, row).chars().count()
}

fn line(buffer: &TextBuffer, row: usize) -> String {
    let line = buffer.line_slice(row).map(slice_to_cow).unwrap_or_default();
    let content = line.trim_end_matches(['\n', '\r']);
    content.to_string()
}

fn text(buffer: &TextBuffer, range: Range<usize>) -> String {
    buffer.rope().slice(range).to_string()
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/lines.rs"]
mod tests;
