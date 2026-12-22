//! 以整行为单位的编辑：缩进、注释、移动、复制。
//!
//! 每个光标或选区覆盖若干行，相邻的行并成一段。所有光标的改动合成一次编辑，
//! 一次撤销就能还原，光标和选区跟着原来的内容走。

use super::edit::cursors_at;
use super::state::EditorTabState;
use crate::core::Command;
use crate::kernel::language::{IndentUnit, LanguageId};
use crate::models::{Cursor, Pos, Selection, TextBuffer, TextChange};
use std::ops::{Range, RangeInclusive};

type Block = RangeInclusive<usize>;

/// 在一行里删掉几个字符再插入一段文字。
struct RowEdit {
    change: TextChange,
    /// 光标正好在插入的地方时，是否被推到后面。
    pushes_cursor: bool,
}

impl RowEdit {
    /// `is_start` 表示这是选区的起点：它留在原处，让插入的文字也落在选区里。
    fn moved(&self, offset: usize, is_start: bool) -> usize {
        let stays = is_start || !self.pushes_cursor;
        match stays && offset == self.change.start {
            true => offset,
            false => self.change.shift(offset),
        }
    }
}

impl EditorTabState {
    /// 执行按行编辑的命令。不是这类命令时返回 `None`，否则返回内容是否变了。
    pub(super) fn edit_lines(&mut self, command: &Command, tab_size: u8) -> Option<bool> {
        let changed = match command {
            // Tab 在代码片段里是跳到下一个占位符；没有选区时只是输入一个 Tab。
            Command::InsertTab if self.snippet_session.is_none() && self.has_any_selection() => {
                let rows: Vec<usize> = self.covered_rows().collect();
                self.indent_rows(&rows, 1, tab_size)
            }
            Command::Outdent if self.snippet_move_prev(tab_size) => true,
            Command::Outdent => {
                let rows: Vec<usize> = self.covered_rows().collect();
                self.outdent_rows(&rows, 1, tab_size)
            }
            Command::MoveLineUp => self.move_lines_up(tab_size),
            Command::MoveLineDown => self.move_lines_down(tab_size),
            Command::DuplicateLineUp => self.duplicate_lines(false, tab_size),
            Command::DuplicateLineDown => self.duplicate_lines(true, tab_size),
            _ => return None,
        };
        Some(changed)
    }

    pub(super) fn indent_rows(&mut self, rows: &[usize], levels: usize, tab_size: u8) -> bool {
        let unit = self.indent_unit().text().repeat(levels);
        let edits = rows.iter().filter_map(|&row| {
            let blank = self.buffer.line(row).trim().is_empty();
            (!blank).then(|| self.row_edit(row, 0, 0, &unit))
        });
        let edits = edits.collect();
        self.edit_rows(edits, tab_size)
    }

    /// 去掉几级缩进：按每一行自己的写法，去掉 Tab 或者空格。
    pub(super) fn outdent_rows(&mut self, rows: &[usize], levels: usize, tab_size: u8) -> bool {
        let (tabs, spaces) = match self.indent_unit() {
            IndentUnit::Tabs(tabs) => (tabs, tab_size),
            IndentUnit::Spaces(spaces) => (1, spaces),
        };
        let edits = rows.iter().filter_map(|&row| {
            let line = self.buffer.line(row);
            let leading = |ch: char, most: u8| {
                let same = line.chars().take_while(|c| *c == ch);
                same.take(usize::from(most) * levels).count()
            };
            let remove = match leading('\t', tabs) {
                0 => leading(' ', spaces),
                tabs => tabs,
            };
            (remove > 0).then(|| self.row_edit(row, 0, remove, ""))
        });
        let edits = edits.collect();
        self.edit_rows(edits, tab_size)
    }

    /// 都已经是注释就去掉注释，否则全部加上。空行不管，除非选中的只有空行。
    pub(super) fn toggle_comment(&mut self, rows: &[usize], tab_size: u8) -> bool {
        let Some((open, close)) = self.language().and_then(|lang| lang.comment_markers()) else {
            return false;
        };
        let lines: Vec<(usize, String)> = rows
            .iter()
            .map(|&row| (row, self.buffer.line(row).into_owned()))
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
                        edits.push(self.row_edit(*row, col, count, ""));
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
                // 空行上两个记号插在同一处，后面那个要先插。
                if !close.is_empty() {
                    let end = line.chars().count();
                    edits.push(RowEdit {
                        pushes_cursor: false,
                        ..self.row_edit(*row, end, 0, &format!(" {close}"))
                    });
                }
                edits.push(self.row_edit(*row, indent, 0, &format!("{open} ")));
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
            let text = self.text_of(content.clone());
            let ending = self.text_of(content.end..block_start);
            let block_end = content_range(&self.buffer, *block.end()).end;
            edits.push(self.buffer.change(start..block_start, ""));
            edits.push(self.buffer.change(block_end..block_end, &(ending + &text)));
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
            let text = self.text_of(below.clone());
            edits.push(
                self.buffer
                    .change(block_start..block_start, &(text + &ending)),
            );
            edits.push(self.buffer.change(block_end..below.end, ""));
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
            let copy = self.text_of(start..end) + self.buffer.line_break();
            edits.push(self.buffer.change(start..start, &copy));
        }
        let shift = |block: usize| {
            let copied = &blocks[..block + usize::from(below)];
            copied.iter().map(|b| b.clone().count() as isize).sum()
        };
        self.shift_blocks(edits, &blocks, shift, tab_size)
    }

    fn text_of(&self, range: Range<usize>) -> String {
        self.buffer.rope().slice(range).to_string()
    }

    /// 光标和选区所在的整行，每一段前面写明 `文件:行号`，贴到别处也知道是哪里的代码。
    /// 一段一项，`(位置, 全文)`。
    pub(in crate::kernel) fn lines_with_location(&self, file: &str) -> Vec<(String, String)> {
        let language = self.language().map(LanguageId::code_fence);
        let language = language.unwrap_or_default();
        let blocks = self.blocks().into_iter().map(|block| {
            let (first, last) = (block.start() + 1, block.end() + 1);
            let place = match first == last {
                true => format!("{file}:{first}"),
                false => format!("{file}:{first}-{last}"),
            };
            let lines: Vec<_> = block.map(|row| self.buffer.line(row)).collect();
            let code = lines.join("\n");
            // 代码里自己有围栏时，外面的要更长才不会提前结束。
            let inner = code.split(|ch| ch != '`').map(str::len).max();
            let fence = "`".repeat(inner.unwrap_or(0).max(2) + 1);
            let text = format!("{place}\n{fence}{language}\n{code}\n{fence}\n");
            (place, text)
        });
        blocks.collect()
    }

    /// 光标和选区覆盖的行，相邻的并成一段，从上到下排列。
    fn blocks(&self) -> Vec<Block> {
        let mut rows: Vec<Block> = self.cursors().iter().map(covered).collect();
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

    pub(super) fn covered_rows(&self) -> impl Iterator<Item = usize> {
        self.blocks().into_iter().flatten()
    }

    /// `col` 和 `remove` 数的是字符。
    fn row_edit(&self, row: usize, col: usize, remove: usize, insert: &str) -> RowEdit {
        let start = self.buffer.rope().line_to_char(row) + col;
        RowEdit {
            change: self.buffer.change(start..start + remove, insert),
            pushes_cursor: true,
        }
    }

    fn edit_rows(&mut self, mut edits: Vec<RowEdit>, tab_size: u8) -> bool {
        if edits.is_empty() {
            return false;
        }
        // 从后往前，前面的改动不影响后面的位置。
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.change.start));
        let selections = self.moved_selections(|offset, is_start| {
            let edits = edits.iter();
            edits.fold(offset, |at, edit| edit.moved(at, is_start))
        });
        let changes = edits.into_iter().map(|edit| edit.change).collect();
        self.commit_lines(changes, |buffer| cursors_at(buffer, &selections), tab_size)
    }

    /// 应用这些改动，并把每段里的光标和选区移动 `shift(段的序号)` 行。
    fn shift_blocks(
        &mut self,
        mut edits: Vec<TextChange>,
        blocks: &[Block],
        shift: impl Fn(usize) -> isize,
        tab_size: u8,
    ) -> bool {
        if edits.is_empty() {
            return false;
        }
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.start));

        let cursors = self.cursors();
        let place = |buffer: &TextBuffer| {
            let last_row = buffer.len_lines() - 1;
            let cursors = cursors.iter().map(|cursor| {
                // 选区的终点可能在段的下一行开头，所以按光标所属的段来移，而不是按它自己那一行。
                let first = *covered(cursor).start();
                let block = blocks.iter().position(|block| block.contains(&first));
                let rows = block.map_or(0, &shift);
                let place = |(row, col): Pos| match row.saturating_add_signed(rows) {
                    // 原来停在下一行开头，而这一段移到了文件末尾，后面没有行了。
                    row if row > last_row => (last_row, buffer.line_grapheme_len(last_row)),
                    row => (row, col),
                };
                Cursor::selecting(place(cursor.tail()), place(cursor.head()))
            });
            cursors.collect()
        };
        self.commit_lines(edits, place, tab_size)
    }

    fn commit_lines(
        &mut self,
        changes: Vec<TextChange>,
        place: impl FnOnce(&TextBuffer) -> Vec<Cursor>,
        tab_size: u8,
    ) -> bool {
        self.cancel_snippet_session();
        self.viewport.follow_cursor = true;
        self.apply_edit(changes, place, tab_size);
        true
    }
}

/// 选区停在某行开头时，那一行还没有选中任何内容，不算在内。
pub(super) fn covered(cursor: &Cursor) -> Block {
    match cursor.selected().map(Selection::range) {
        Some((start, end)) if end.1 == 0 && end.0 > start.0 => start.0..=end.0 - 1,
        Some((start, end)) => start.0..=end.0,
        None => cursor.pos.0..=cursor.pos.0,
    }
}

/// 一行内容的范围，不含换行符。
fn content_range(buffer: &TextBuffer, row: usize) -> Range<usize> {
    let start = buffer.rope().line_to_char(row);
    start..start + buffer.line(row).chars().count()
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/lines.rs"]
mod tests;
