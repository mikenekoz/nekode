//! 对正文的一处改动。
//!
//! 一次编辑可以改很多处，写成一串 [`TextChange`]，依次应用：每处的位置都以前面几处已经
//! 改完为准。通常从后往前排，这样前面的位置不会被推走。

use compact_str::CompactString;
use ropey::Rope;
use std::ops::Range;

/// 从 `start`（字符偏移）开始，把 `deleted` 换成 `inserted`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChange {
    pub start: usize,
    pub deleted: CompactString,
    pub inserted: CompactString,
}

impl TextChange {
    /// 被换掉的部分的终点。
    pub fn end(&self) -> usize {
        self.start + self.deleted.chars().count()
    }

    /// 换上去的部分的终点。
    pub fn new_end(&self) -> usize {
        self.start + self.inserted.chars().count()
    }

    pub fn apply(&self, rope: &mut Rope) {
        rope.remove(self.start..self.end());
        rope.insert(self.start, &self.inserted);
    }

    pub fn inverse(&self) -> Self {
        Self {
            start: self.start,
            deleted: self.inserted.clone(),
            inserted: self.deleted.clone(),
        }
    }

    /// `offset` 处的光标在改动之后的位置。换掉的内容里的光标不会跑到新内容后面去，
    /// 正好插在光标上的内容则把它往后推。
    pub fn shift(&self, offset: usize) -> usize {
        let (end, new_end) = (self.end(), self.new_end());
        if offset >= end {
            offset - end + new_end
        } else if offset > self.start {
            offset.min(new_end)
        } else {
            offset
        }
    }
}

/// 所有改动一共碰到了 `after` 里的哪些字符。
pub fn changed_span(changes: &[TextChange]) -> Option<Range<usize>> {
    changes.iter().fold(None, |span, change| {
        let (start, end) = (change.start, change.new_end());
        Some(match span {
            Some(Range { start: s, end: e }) => {
                change.shift(s).min(start)..change.shift(e).max(end)
            }
            None => start..end,
        })
    })
}

/// 依次看每处改动，连同改动时的正文。`after` 是全部改完的正文。
///
/// 只保证 `start` 之前的内容和改动时一致，换算位置够用了，也不用真的退回去。
pub fn replay(after: &Rope, changes: &[TextChange], mut visit: impl FnMut(&Rope, &TextChange)) {
    let Some((first, rest)) = changes.split_first() else {
        return;
    };
    let mut rope = after.clone();
    for change in rest.iter().rev() {
        change.inverse().apply(&mut rope);
    }
    visit(&rope, first);
    for change in rest {
        visit(&rope, change);
        change.apply(&mut rope);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/models/text_change.rs"]
mod tests;
