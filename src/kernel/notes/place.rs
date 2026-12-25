//! 批注指着的一段代码，以及代码变了以后去哪里找它。

use crate::models::{diff_lines, line_at, rows_after, Hunk};
use ropey::Rope;
use std::ops::Range;
use std::path::PathBuf;

/// 代码是哪个时候的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// 改动前的，只在审阅里看得到，不会再变。
    Before,
    Now,
}

/// 历史上的哪次提交。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitedCommit {
    pub hash: String,
    pub short: String,
    /// 相对工作区的路径。
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub side: Side,
    /// 看历史提交时引用的，`path` 是那份拷贝里的文件；平时没有。
    pub commit: Option<CitedCommit>,
    /// 现在在哪几行，从 0 数起，至少一行。
    pub rows: Range<usize>,
    /// 写批注时的原文，一行一项，不含换行符。
    pub lines: Vec<String>,
    /// 原文已经找不到了；`rows` 是它原来所在的地方。
    pub is_changed: bool,
}

impl Place {
    pub fn new(path: PathBuf, side: Side, text: &Rope, rows: Range<usize>) -> Self {
        let lines = rows.clone().map(|row| line_at(text, row).into_owned());
        Self {
            path,
            side,
            commit: None,
            lines: lines.collect(),
            rows,
            is_changed: false,
        }
    }

    /// 是工作区里现在的代码，会跟着变。历史上的和改动前的都不会再变了。
    pub fn is_live(&self) -> bool {
        self.side == Side::Now && self.commit.is_none()
    }

    /// 指的是不是同一段代码。
    pub fn is_same(&self, other: &Self) -> bool {
        self.path == other.path && self.side == other.side && self.rows == other.rows
    }

    /// 文件变成了 `text`，`hunks` 是和上次相比哪里不一样。先算出这段代码应该在哪一行，
    /// 原文不在那里，再到改过的地方找。
    pub(super) fn follow(&mut self, text: &Rope, hunks: &[Hunk]) {
        self.rows = rows_after(&self.rows, hunks, text.len_lines());
        let found = nearest(&self.lines, text, self.rows.start, hunks);
        self.is_changed = found.is_none();
        if let Some(row) = found {
            self.rows = row..row + self.lines.len();
        }
    }
}

/// `before` 的这几行，到了 `after` 里在哪几行。
pub fn moved_rows(before: &Rope, after: &Rope, rows: Range<usize>) -> Range<usize> {
    if before.is_instance(after) {
        return rows;
    }
    rows_after(&rows, &diff_lines(before, after), after.len_lines())
}

/// `lines` 在正文里从哪一行开始；有好几处时取离 `row` 最近的。
///
/// 除了 `row` 自己，只看这次改过的地方：挪走的代码一定在那里。没改过的地方就算有一样的几行，
/// 也是本来就在的另一处，像 `}` 和 `return None;` 这样的到处都是。
fn nearest(lines: &[String], text: &Rope, row: usize, hunks: &[Hunk]) -> Option<usize> {
    let (first, rest) = lines.split_first()?;
    let last = text.len_lines().checked_sub(lines.len())?;
    let follows = |row: usize| {
        let mut rest = rest.iter().zip(row + 1..);
        rest.all(|(line, row)| line_at(text, row) == *line)
    };
    let is_here = |row: usize| line_at(text, row) == *first && follows(row);
    if row <= last && is_here(row) {
        return Some(row);
    }
    let changed = hunks.iter().flat_map(|hunk| {
        let first = hunk.new.start.saturating_sub(rest.len());
        first..hunk.new.end.min(last + 1)
    });
    let found = changed.filter(|at| *at <= last && is_here(*at));
    found.min_by_key(|at| at.abs_diff(row))
}
