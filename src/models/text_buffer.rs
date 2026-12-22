//! 正文，以及主光标和它的选区。

use super::cursor::Pos;
use super::{Selection, TextChange};
use compact_str::CompactString;
use ropey::{Rope, RopeSlice};
use std::borrow::Cow;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// 从 RopeSlice 获取字符串，优先零拷贝
pub fn slice_to_cow(slice: RopeSlice<'_>) -> Cow<'_, str> {
    match slice.as_str() {
        Some(s) => Cow::Borrowed(s),
        None => Cow::Owned(slice.to_string()),
    }
}

/// 一行的内容，不含换行符。
pub(super) fn line_content(rope: &Rope, row: usize) -> RopeSlice<'_> {
    let line = rope.line(row);
    let len = line.len_chars();
    let is = |back: usize, ch: char| len >= back && line.char(len - back) == ch;
    let breaks = match is(1, '\n') {
        true if is(2, '\r') => 2,
        true => 1,
        false => 0,
    };
    line.slice(..len - breaks)
}

/// 每个字符占一个字节，列数和字符数就是一回事，很长的行也不用逐个数。
fn is_ascii(line: RopeSlice<'_>) -> bool {
    line.len_bytes() == line.len_chars()
}

pub(super) fn line_grapheme_len(rope: &Rope, row: usize) -> usize {
    let line = line_content(rope, row);
    match is_ascii(line) {
        true => line.len_chars(),
        false => slice_to_cow(line).graphemes(true).count(),
    }
}

#[derive(Clone, Default)]
pub struct TextBuffer {
    rope: Rope,
    cursor: Pos,
    selection: Option<Selection>,
}

impl TextBuffer {
    pub fn from_text(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            ..Self::default()
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn cursor(&self) -> Pos {
        self.cursor
    }

    pub fn set_cursor(&mut self, row: usize, col: usize) {
        self.cursor = (row, col);
    }

    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    pub fn set_selection(&mut self, selection: Option<Selection>) {
        self.selection = selection;
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    pub fn has_selection(&self) -> bool {
        self.selection.as_ref().is_some_and(|s| !s.is_empty())
    }

    pub fn get_selection_text(&self) -> Option<String> {
        let selection = self.selection.as_ref().filter(|s| !s.is_empty())?;
        let (start, end) = selection.range();
        let range = self.pos_to_char(start)..self.pos_to_char(end);
        Some(self.rope.slice(range).to_string())
    }

    /// 这个文件用哪种换行符，看第一行就知道。
    pub fn line_break(&self) -> &'static str {
        let first = self.rope.line(0);
        match first.len_chars().checked_sub(2).map(|at| first.slice(at..)) {
            Some(end) if end == "\r\n" => "\r\n",
            _ => "\n",
        }
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// 一行的内容，不含换行符。
    pub fn line(&self, row: usize) -> Cow<'_, str> {
        slice_to_cow(line_content(&self.rope, row))
    }

    pub fn line_slice(&self, row: usize) -> Option<RopeSlice<'_>> {
        self.rope.get_line(row)
    }

    pub fn line_grapheme_len(&self, row: usize) -> usize {
        line_grapheme_len(&self.rope, row)
    }

    pub fn cursor_char_offset(&self) -> usize {
        self.pos_to_char(self.cursor)
    }

    pub fn pos_to_char(&self, (row, col): Pos) -> usize {
        let line = line_content(&self.rope, row);
        let chars = match is_ascii(line) {
            true => col.min(line.len_chars()),
            false => {
                let line = slice_to_cow(line);
                let before = line.graphemes(true).take(col);
                before.flat_map(str::chars).count()
            }
        };
        self.rope.line_to_char(row) + chars
    }

    /// 落在一个字素或换行符中间时，取它前面的位置。
    pub(crate) fn char_to_pos(&self, char_offset: usize) -> Pos {
        let char_offset = char_offset.min(self.rope.len_chars());
        let row = self.rope.char_to_line(char_offset);
        let chars = char_offset - self.rope.line_to_char(row);
        let line = line_content(&self.rope, row);
        if is_ascii(line) {
            return (row, chars.min(line.len_chars()));
        }
        let line = slice_to_cow(line);
        let mut end = 0;
        let whole = line.graphemes(true).take_while(|grapheme| {
            end += grapheme.chars().count();
            end <= chars
        });
        (row, whole.count())
    }

    /// 把 `range`（字符偏移）换成 `inserted` 的改动；还没有应用。
    pub fn change(&self, range: Range<usize>, inserted: &str) -> TextChange {
        TextChange {
            start: range.start,
            deleted: CompactString::from(slice_to_cow(self.rope.slice(range))),
            inserted: CompactString::from(inserted),
        }
    }

    /// 光标和选区不会跟着动，要由调用者放到新位置。
    pub fn apply(&mut self, changes: &[TextChange]) {
        for change in changes {
            change.apply(&mut self.rope);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/models/text_buffer.rs"]
mod tests;
