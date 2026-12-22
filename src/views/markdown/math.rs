//! 自己占几行的公式：`$$` 和 `$$` 之间的内容，或者写在 ```` ```math ```` 里。

use super::{line_text, Fence};
use ropey::Rope;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MathBlock {
    /// 写在源码的哪几行，包括两头的 `$$`。
    pub rows: Range<usize>,
    pub latex: String,
}

impl MathBlock {
    /// 从第 `row` 行开始的公式。中间不能有空行，这样少写一个 `$$` 不会吞掉后面的正文。
    pub(super) fn starting_at(rope: &Rope, row: usize) -> Option<Self> {
        let first = line_text(rope, row);
        if let Some(fence) = Fence::parse(&first).filter(|fence| fence.info.trim() == "math") {
            return Self::in_fence(rope, row, &fence);
        }
        let mut latex = first.trim().strip_prefix("$$")?.to_string();
        let mut end = row + 1;
        while !latex.contains("$$") {
            let line = line_text(rope, end);
            if line.trim().is_empty() {
                return None;
            }
            latex.push('\n');
            latex.push_str(line.trim());
            end += 1;
        }
        let latex = latex.strip_suffix("$$")?.trim();
        (!latex.is_empty() && !latex.contains("$$")).then(|| Self {
            rows: row..end,
            latex: latex.to_string(),
        })
    }

    fn in_fence(rope: &Rope, row: usize, fence: &Fence<'_>) -> Option<Self> {
        let mut latex = String::new();
        for end in row + 1..rope.len_lines() {
            let line = line_text(rope, end);
            if Fence::parse(&line).is_some_and(|close| close.closes(fence)) {
                let rows = row..end + 1;
                return (!latex.trim().is_empty()).then_some(Self { rows, latex });
            }
            latex.push_str(line.trim());
            latex.push('\n');
        }
        None
    }
}
