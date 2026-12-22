//! `:s` 执行之前，在正文里画出换完的样子。

use crate::kernel::editor::PreviewSpan;
use std::ops::Range;

/// 屏幕上的一段字是哪来的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    /// 原来就有的，没有动。
    Kept,
    /// 找到了，还没说换成什么。
    Found,
    /// 换上去的。
    New,
    /// 要删掉的。
    Gone,
}

/// 换完之后这一行是什么样。
#[derive(Debug, Default)]
pub(super) struct PreviewLine {
    pub text: String,
    /// 每一段在 `text` 里的范围，和它在原文里从哪里开始。
    parts: Vec<(Range<usize>, Origin, usize)>,
}

impl PreviewLine {
    pub fn new(line: &str, spans: &[PreviewSpan<'_>]) -> Self {
        let mut shown = Self::default();
        let mut from = 0;
        for span in spans {
            let (start, end) = (span.start.min(line.len()), span.end.min(line.len()));
            if start < from {
                continue;
            }
            shown.push(&line[from..start], Origin::Kept, from);
            match span.new {
                Some("") => shown.push(&line[start..end], Origin::Gone, start),
                Some(new) => shown.push(&new.replace('\n', "↵"), Origin::New, start),
                None => shown.push(&line[start..end], Origin::Found, start),
            }
            from = end;
        }
        shown.push(&line[from..], Origin::Kept, from);
        shown
    }

    fn push(&mut self, text: &str, origin: Origin, at: usize) {
        if !text.is_empty() {
            let start = self.text.len();
            self.text.push_str(text);
            self.parts.push((start..self.text.len(), origin, at));
        }
    }

    /// `text` 的第 `byte` 个字节是哪来的，在原文的第几个字节。
    pub fn origin_of(&self, byte: usize) -> (Origin, usize) {
        let index = self.parts.partition_point(|(range, ..)| range.end <= byte);
        match self.parts.get(index) {
            Some((_, Origin::New, at)) => (Origin::New, *at),
            Some((range, origin, at)) => (*origin, at + byte - range.start),
            None => (Origin::Kept, byte),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/preview.rs"]
mod tests;
