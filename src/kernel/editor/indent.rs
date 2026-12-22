//! 文件里已有的内容用什么缩进。

use crate::kernel::language::IndentUnit;
use ropey::Rope;

/// 最多看这么多行，其中缩进的行看够了就停。
const MAX_LINES: usize = 2000;
const MAX_INDENTED_LINES: usize = 200;
/// 比这还深的多半是为了和上一行对齐，不是缩进了一级。
const WIDEST_LEVEL: usize = 8;

/// 用同一种字符缩进的行。
#[derive(Default)]
struct Usage {
    lines: usize,
    /// 比上一行深了几个字符，各出现过多少次。
    steps: [usize; WIDEST_LEVEL + 1],
}

impl Usage {
    fn add(&mut self, depth: usize, previous: usize) {
        self.lines += 1;
        if let Some(count) = self.steps.get_mut(depth.saturating_sub(previous)) {
            *count += 1;
        }
    }

    /// 出现最多的一级是几个字符，不少于 `least`；一样多时取小的。
    fn level(&self, least: usize) -> Option<u8> {
        let levels = (least..=WIDEST_LEVEL).rev();
        let level = levels.max_by_key(|level| self.steps[*level])?;
        (self.steps[level] > 0).then_some(level as u8)
    }
}

/// 看不出来时返回 `None`，比如还没有一行是缩进的。
pub(super) fn used_in(rope: &Rope) -> Option<IndentUnit> {
    let (mut tabs, mut spaces) = (Usage::default(), Usage::default());
    let mut previous = (0, 0);
    for line in rope.lines().take(MAX_LINES) {
        let leading = |ch| line.chars().take_while(|c| *c == ch).count();
        let depth = (leading('\t'), leading(' '));
        if line.chars().all(char::is_whitespace) {
            continue;
        }
        // 单个空格多半是块注释里的星号，不算缩进。
        match depth {
            (0, 0 | 1) => {}
            (0, depth) => spaces.add(depth, previous.1),
            (depth, _) => tabs.add(depth, previous.0),
        }
        previous = depth;
        if tabs.lines + spaces.lines >= MAX_INDENTED_LINES {
            break;
        }
    }
    match spaces.lines > tabs.lines {
        true => spaces.level(2).map(IndentUnit::Spaces),
        false => tabs.level(1).map(IndentUnit::Tabs),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/indent.rs"]
mod tests;
