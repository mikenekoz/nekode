//! 选区，可以按字符、单词或整行来选。

use super::cursor::Pos;
use super::text_buffer::{line_content, line_grapheme_len, slice_to_cow};
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;
use unicode_xid::UnicodeXID;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Granularity {
    Char,
    Word,
    Line,
}

#[derive(Debug, Clone)]
pub struct Selection {
    anchor: Pos,
    cursor: Pos,
    granularity: Granularity,
    /// 一开始点中的那个词或那一行，往哪边拖都要留在选区里。
    origin: (Pos, Pos),
}

impl Selection {
    /// 从 `anchor` 选到 `cursor`。
    pub fn between(anchor: Pos, cursor: Pos) -> Self {
        Self {
            anchor,
            cursor,
            granularity: Granularity::Char,
            origin: (anchor, anchor),
        }
    }

    /// 选中 `pos` 处的词或整行；按字符选时是一个空选区，等着往外拖。
    pub fn from_pos(pos: Pos, granularity: Granularity, rope: &Rope) -> Self {
        let origin = unit_at(pos, granularity, rope);
        Self {
            anchor: origin.0,
            cursor: origin.1,
            granularity,
            origin,
        }
    }

    pub fn anchor(&self) -> Pos {
        self.anchor
    }

    pub fn cursor(&self) -> Pos {
        self.cursor
    }

    /// 拖到 `pos`，它所在的词或行整个选上。
    pub fn extend_to(&mut self, pos: Pos, rope: &Rope) {
        let (start, end) = unit_at(pos, self.granularity, rope);
        (self.anchor, self.cursor) = match pos < self.origin.0 {
            true => (self.origin.1, start),
            false => (self.origin.0, end.max(self.origin.1)),
        };
    }

    pub fn range(&self) -> (Pos, Pos) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.cursor
    }

    pub fn contains(&self, pos: Pos) -> bool {
        let (start, end) = self.range();
        start <= pos && pos < end
    }

    /// 在 `row` 行上选中的列；一直选到行尾之后时，终点是 `usize::MAX`。
    pub fn columns_in_row(&self, row: usize) -> Option<(usize, usize)> {
        let (start, end) = self.range();
        if !(start.0..=end.0).contains(&row) {
            return None;
        }
        let from = if row == start.0 { start.1 } else { 0 };
        let to = if row == end.0 { end.1 } else { usize::MAX };
        (from < to).then_some((from, to))
    }
}

/// `pos` 所在的词或行的两端。
fn unit_at(pos: Pos, granularity: Granularity, rope: &Rope) -> (Pos, Pos) {
    let row = pos.0;
    match granularity {
        Granularity::Char => (pos, pos),
        Granularity::Word => {
            let (start, end) = word_bounds_at(&slice_to_cow(line_content(rope, row)), pos.1);
            ((row, start), (row, end))
        }
        Granularity::Line => ((row, 0), (row, line_grapheme_len(rope, row))),
    }
}

/// `col` 处的词；标点和空白各自连成一段。
fn word_bounds_at(line: &str, col: usize) -> (usize, usize) {
    #[derive(PartialEq, Eq, Clone, Copy)]
    enum Kind {
        Identifier,
        Whitespace,
        Other,
    }
    let kind_of = |grapheme: &str| match grapheme.chars().next() {
        Some(ch) if ch.is_whitespace() => Kind::Whitespace,
        Some(ch) if ch.is_xid_continue() || ch == '_' => Kind::Identifier,
        _ => Kind::Other,
    };
    let kinds: Vec<Kind> = line.graphemes(true).map(kind_of).collect();
    let Some(kind) = kinds.get(col) else {
        return (kinds.len(), kinds.len());
    };
    let before = kinds[..col].iter().rev().take_while(|other| *other == kind);
    let after = kinds[col..].iter().take_while(|other| *other == kind);
    (col - before.count(), col + after.count())
}

#[cfg(test)]
#[path = "../../tests/unit/models/selection.rs"]
mod tests;
