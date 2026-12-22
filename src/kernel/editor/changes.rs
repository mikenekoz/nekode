//! 打开的文件和上次提交相比改了哪里，以及摊开看的旧内容。

use super::state::EditorTabState;
use super::syntax::SyntaxDocument;
use super::viewport::ScreenRow;
use super::{CodeSnippet, HighlightSpan, LanguageId};
use crate::core::text_window::bytes_between;
use crate::models::text_change::{changed_span, TextChange};
use crate::models::{diff_lines, diff_words, line_at, update_diff, Hunk};
use ropey::Rope;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::ops::Range;

/// 旧内容比这还长时不高亮，免得摊开时卡住。
const MAX_OLD_CODE: usize = 512 * 1024;

/// 行号旁边的标记。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineChange {
    Added,
    Modified,
    /// 这一行上面删掉了几行。
    DeletedAbove,
    /// 文件末尾删掉了几行，标在最后一行。
    DeletedBelow,
}

/// 摊开一处改动时多出来的行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldRow<'a> {
    /// 最上面写着改了什么、能做什么的一行。
    Header(&'a Hunk),
    /// 旧内容的第几行。
    Line(usize),
}

#[derive(Debug)]
pub struct TabChanges {
    /// 上次提交里的内容。
    old: Rope,
    hunks: Vec<Hunk>,
    /// 算出 `hunks` 时正文有几行。
    lines: usize,
    /// 摊开的几处，记的是从旧内容的第几行开始：改别的地方时它不会变。
    open: BTreeSet<usize>,
    /// 第一次摊开时才解析；没有语法或者太长时是 `None`。
    old_code: OnceCell<Option<CodeSnippet>>,
    language: Option<LanguageId>,
}

impl TabChanges {
    fn compare(&mut self, now: &Rope) {
        self.hunks = diff_lines(&self.old, now);
        self.after_update(now);
    }

    /// 正文刚经过 `edits`，变成了 `now`。
    fn follow(&mut self, now: &Rope, edits: &[TextChange]) {
        let Some(span) = changed_span(edits) else {
            return;
        };
        let edited = now.char_to_line(span.start)..now.char_to_line(span.end) + 1;
        update_diff(&mut self.hunks, &self.old, now, edited, self.lines);
        self.after_update(now);
    }

    fn after_update(&mut self, now: &Rope) {
        self.lines = now.len_lines();
        let starts: BTreeSet<usize> = self.hunks.iter().map(|hunk| hunk.old.start).collect();
        self.open.retain(|start| starts.contains(start));
    }

    /// 旧内容的第 `row` 行和它的高亮。
    pub fn old_line(
        &self,
        row: usize,
        columns: &Range<u32>,
        tab_size: u8,
    ) -> (Cow<'_, str>, Vec<HighlightSpan>) {
        let code = self.old_code.get_or_init(|| {
            let language = self
                .language
                .filter(|_| self.old.len_bytes() <= MAX_OLD_CODE)?;
            Some(CodeSnippet::new(language, self.old.clone()))
        });
        let text = line_at(&self.old, row);
        let part = bytes_between(&text, columns, tab_size);
        let highlights = code.as_ref().map(|code| code.highlight_row(row, part));
        (text, highlights.unwrap_or_default())
    }

    /// 旧内容的第 `row` 行换成了一行差不多的：旧的哪些字节去掉了，新的哪些是加上的。
    pub fn replaced_words(&self, row: usize, now: &Rope) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
        let hunk = self.hunks.partition_point(|hunk| hunk.old.end <= row);
        let hunk = self.hunks.get(hunk).filter(|hunk| hunk.old.contains(&row));
        // 行数一样时一行对一行，否则对不上。
        match hunk.filter(|hunk| hunk.old.len() == hunk.new.len()) {
            Some(hunk) => {
                let new_row = row - hunk.old.start + hunk.new.start;
                diff_words(&line_at(&self.old, row), &line_at(now, new_row))
            }
            None => Default::default(),
        }
    }

    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    pub fn has_open(&self) -> bool {
        !self.open.is_empty()
    }

    pub fn is_open(&self, hunk: &Hunk) -> bool {
        self.open.contains(&hunk.old.start)
    }
}

impl EditorTabState {
    /// 上次提交里的内容；没有提交过就是 `None`。
    pub(super) fn set_committed_text(&mut self, text: Option<Rope>, tab_size: u8) -> bool {
        let open = self.changes.take().map(|changes| changes.open);
        self.changes = text.map(|old| TabChanges {
            old,
            hunks: Vec::new(),
            lines: 0,
            open: open.unwrap_or_default(),
            old_code: OnceCell::new(),
            language: self.syntax().map(SyntaxDocument::language),
        });
        self.refresh_changes();
        self.keep_cursor_in_view(tab_size);
        true
    }

    /// 从头比较一遍。
    pub(super) fn refresh_changes(&mut self) {
        if let Some(changes) = &mut self.changes {
            changes.compare(self.buffer.rope());
        }
    }

    /// 正文刚经过 `edits`，只看它们碰到的地方。
    pub(super) fn update_changes(&mut self, edits: &[TextChange]) {
        if let Some(changes) = &mut self.changes {
            changes.follow(self.buffer.rope(), edits);
        }
    }

    pub fn changes(&self) -> Option<&TabChanges> {
        self.changes.as_ref()
    }

    /// 标在第 `line` 行的那处改动。删掉的内容标在它后面一行，在文件末尾时标在最后一行。
    pub fn hunk_at(&self, line: usize) -> Option<&Hunk> {
        let hunks = self.changes.as_ref()?.hunks();
        let after = hunks.partition_point(|hunk| self.marked_line(hunk) <= line);
        let hunk = hunks[..after].last()?;
        let is_marked = hunk.new.contains(&line) || self.marked_line(hunk) == line;
        is_marked.then_some(hunk)
    }

    pub fn line_change(&self, line: usize) -> Option<LineChange> {
        let hunk = self.hunk_at(line)?;
        Some(match (hunk.old.is_empty(), hunk.new.is_empty()) {
            (true, _) => LineChange::Added,
            (_, false) => LineChange::Modified,
            _ if hunk.new.start > line => LineChange::DeletedBelow,
            _ => LineChange::DeletedAbove,
        })
    }

    /// `lines` 里改过的行，只看涉及的几处改动。
    pub fn line_changes(&self, lines: Range<usize>) -> Vec<(usize, LineChange)> {
        let hunks = self.changes().map_or(&[][..], TabChanges::hunks);
        let marked = |hunk: &Hunk| {
            let start = self.marked_line(hunk);
            start..hunk.new.end.max(start + 1)
        };
        let first = hunks.partition_point(|hunk| marked(hunk).end <= lines.start);
        let marked = hunks[first..].iter().map(marked);
        marked
            .take_while(|marked| marked.start < lines.end)
            .flat_map(|marked| marked.start.max(lines.start)..marked.end.min(lines.end))
            .filter_map(|line| Some((line, self.line_change(line)?)))
            .collect()
    }

    /// 第 `line` 行属于摊开的改动时，它的哪些字节是加上的；整行都是新的就是空的。
    pub fn added_words(&self, line: usize) -> Option<Vec<Range<usize>>> {
        let changes = self.changes.as_ref().filter(|changes| changes.has_open())?;
        let hunk = self.hunk_at(line)?;
        let is_shown = changes.is_open(hunk) && hunk.new.contains(&line);
        is_shown.then(|| {
            let old_row = hunk.old.start + line - hunk.new.start;
            let is_paired = hunk.old.len() == hunk.new.len();
            let words = is_paired.then(|| changes.replaced_words(old_row, self.buffer.rope()));
            words.unwrap_or_default().1
        })
    }

    /// 改动从哪一行开始标。
    fn marked_line(&self, hunk: &Hunk) -> usize {
        hunk.new.start.min(self.buffer.len_lines() - 1)
    }

    /// 摊开的旧内容在第 `line` 行上面和下面各占几行。
    pub(super) fn old_rows_around(&self, line: usize) -> (usize, usize) {
        let Some(changes) = self.changes.as_ref().filter(|c| !c.open.is_empty()) else {
            return (0, 0);
        };
        let hunk = self.hunk_at(line);
        let hunk = hunk.filter(|hunk| changes.is_open(hunk) && self.marked_line(hunk) == line);
        match hunk {
            Some(hunk) if hunk.new.start > line => (0, 1 + hunk.old.len()),
            Some(hunk) => (1 + hunk.old.len(), 0),
            None => (0, 0),
        }
    }

    /// 屏幕上的这一行是摊开的旧内容时，是其中的哪一行。
    pub fn old_row(&self, row: ScreenRow) -> Option<OldRow<'_>> {
        let (above, _) = self.old_rows_around(row.line);
        let index = match row.part {
            ..0 => above.checked_add_signed(row.part)?,
            // 下面先是图片，再是旧内容。
            part => (part as usize).checked_sub(self.extra_rows_below(row.line) + 1)?,
        };
        let hunk = self.hunk_at(row.line)?;
        Some(match index {
            0 => OldRow::Header(hunk),
            index => OldRow::Line(hunk.old.start + index - 1),
        })
    }

    /// 摊开或收起第 `line` 行处的改动。
    pub(super) fn toggle_change(&mut self, line: usize, tab_size: u8) -> bool {
        let Some(hunk) = self.hunk_at(line).cloned() else {
            return false;
        };
        let marked = self.marked_line(&hunk);
        let was_at_top = self.viewport.top() == ScreenRow::text(marked);
        let Some(changes) = &mut self.changes else {
            return false;
        };
        let start = hunk.old.start;
        let opened = !changes.open.remove(&start) && changes.open.insert(start);
        if opened && was_at_top {
            // 旧内容出现在屏幕最上面那行的上面，跟着滚上去才看得到。
            let (above, _) = self.old_rows_around(marked);
            self.viewport.part_offset = -(above as isize);
        }
        self.keep_cursor_in_view(tab_size);
        true
    }

    /// 收起所有摊开的改动。
    pub(super) fn close_changes(&mut self, tab_size: u8) -> bool {
        let closed = match &mut self.changes {
            Some(changes) => !std::mem::take(&mut changes.open).is_empty(),
            None => false,
        };
        self.keep_cursor_in_view(tab_size);
        closed
    }

    /// 把第 `line` 行处的改动换回上次提交的样子。
    pub(super) fn revert_change(&mut self, line: usize, tab_size: u8) -> bool {
        let (Some(hunk), Some(changes)) = (self.hunk_at(line), &self.changes) else {
            return false;
        };
        let line_break = self.buffer.line_break();
        let edit = hunk.revert(&changes.old, self.buffer.rope(), line_break);
        self.replace_ranges(vec![edit], tab_size)
    }

    /// 从第 `line` 行往后（或往前）的下一处改动从哪一行开始，到头了再从另一头找。
    pub(crate) fn next_change(&self, line: usize, forward: bool) -> Option<usize> {
        let hunks = self.changes.as_ref()?.hunks();
        let mut lines = hunks.iter().map(|hunk| self.marked_line(hunk));
        let next = match forward {
            true => lines.clone().find(|start| *start > line),
            false => lines.clone().rfind(|start| *start < line),
        };
        next.or_else(|| {
            if forward {
                lines.next()
            } else {
                lines.next_back()
            }
        })
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/changes.rs"]
mod tests;
