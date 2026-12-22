//! 在审阅里选几行，写进批注。

use super::{ReadFile, ReviewState};
use crate::kernel::notes::{moved_rows, Place, Side};
use crate::models::Hunk;
use crate::views::{ReviewFile, ReviewRow, ReviewSelection};
use ropey::Rope;
use std::ops::Range;
use std::sync::Arc;

/// 正在选的几行。两头是 `ReviewState::rows` 里的序号，那边重排时靠 [`Bookmark`] 找回来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Selecting {
    anchor: usize,
    pub(super) head: usize,
    side: Side,
}

/// 选区的两头在哪个文件的哪一行。重新读文件、换布局、展开之后用它找回选区。
pub(super) struct Bookmark {
    file: Arc<ReadFile>,
    side: Side,
    anchor: (Side, usize),
    head: (Side, usize),
}

impl ReviewState {
    pub(in crate::app::workbench) fn selection(&self) -> Option<ReviewSelection> {
        let Selecting { anchor, head, side } = self.selecting?;
        Some(ReviewSelection {
            first: anchor.min(head),
            last: anchor.max(head),
            side: self.side_by_side.then_some(side),
        })
    }

    pub(in crate::app::workbench) fn clear_selection(&mut self) -> bool {
        self.pressed = None;
        self.selecting.take().is_some()
    }

    /// 选的是别处就不选了，只留下和正在看的那处改动有关的。
    pub(in crate::app::workbench) fn keep_selection_here(&mut self) {
        let is_here = |row: &ReviewRow| row.hunk().is_some() && row.hunk() == self.current;
        let selected = self.selection();
        if selected.is_some_and(|at| !self.rows[at.first..=at.last].iter().any(is_here)) {
            self.clear_selection();
        }
    }

    /// 鼠标按在第 `row` 行的某一边。拖动了才开始选，只点一下不算。
    pub(in crate::app::workbench) fn press(&mut self, row: usize, side: Side) {
        self.clear_selection();
        self.pressed = Some((row, side));
    }

    pub(in crate::app::workbench) fn release(&mut self) {
        self.pressed = None;
    }

    pub(in crate::app::workbench) fn is_dragging(&self) -> bool {
        self.pressed.is_some()
    }

    /// 拖到了第 `row` 行。出了这个文件就停在它的边上。
    pub(in crate::app::workbench) fn drag_to(&mut self, row: usize) {
        let Some((anchor, side)) = self.pressed else {
            return;
        };
        let file = self.rows.get(anchor).and_then(|row| row.file());
        let mut rows = file_lines(&self.rows, file);
        let (Some(first), last) = (rows.next(), rows.next_back()) else {
            return;
        };
        let head = row.clamp(first, last.unwrap_or(first));
        self.selecting = Some(Selecting { anchor, head, side });
        self.current = self.rows[head].hunk().or(self.current);
    }

    /// 屏幕上第 `y` 行（从正文最上面数起）是长条上的哪一行。
    pub(in crate::app::workbench) fn row_on_screen(&self, y: usize) -> usize {
        // 最上面一行被文件名盖着。
        let y = y.clamp(1, self.height.max(2) - 1);
        (self.top + y).min(self.rows.len().saturating_sub(1))
    }

    /// 从正在看的那处改动的第一行开始选；它不在屏幕上时从最上面看得见的一行开始。
    pub(in crate::app::workbench) fn start_selecting(&mut self) {
        let side = match self.current_hunk() {
            Some((_, hunk)) if hunk.new.is_empty() => Side::Before,
            _ => Side::Now,
        };
        // 最上面一行被文件名盖着。
        let visible = self.top + 1..(self.top + self.height).min(self.rows.len());
        let can_start = |row: &usize| self.has_side(*row, side);
        let in_hunk = |row: &usize| self.rows[*row].hunk() == self.current;
        let mut in_current = visible.clone().filter(|_| self.current.is_some());
        let start = in_current.find(|row| in_hunk(row) && can_start(row));
        if let Some(row) = start.or_else(|| visible.clone().find(can_start)) {
            self.selecting = Some(Selecting {
                anchor: row,
                head: row,
                side,
            });
        }
    }

    pub(in crate::app::workbench) fn is_selecting(&self) -> bool {
        self.selecting.is_some()
    }

    /// 选区的一头往下（负数往上）移几行，只在这个文件里走。
    pub(in crate::app::workbench) fn extend_selection(&mut self, lines: isize) {
        let Some(Selecting { head, side, .. }) = self.selecting else {
            return;
        };
        let file = self.rows[head].file();
        let count = lines.unsigned_abs();
        let rows = file_lines(&self.rows, file).filter(|row| self.has_side(*row, side));
        let next = match lines > 0 {
            true => rows.filter(|row| *row > head).take(count).last(),
            false => rows.rev().filter(|row| *row < head).take(count).last(),
        };
        if let Some(next) = next {
            self.move_head(next);
        }
    }

    pub(in crate::app::workbench) fn extend_pages(&mut self, pages: isize) {
        self.extend_selection(pages * (self.height as isize - 2).max(1));
    }

    /// 换另一头来移动，这样开头也能调。
    pub(in crate::app::workbench) fn swap_selection_ends(&mut self) {
        if let Some(selecting) = &mut self.selecting {
            std::mem::swap(&mut selecting.anchor, &mut selecting.head);
            let head = selecting.head;
            self.move_head(head);
        }
    }

    /// 左右对照时改选另一边；那一边没有代码就不换。
    pub(in crate::app::workbench) fn select_side(&mut self, side: Side) {
        let Some(selection) = self.selection().filter(|_| self.side_by_side) else {
            return;
        };
        let mut rows = selection.first..=selection.last;
        if rows.any(|row| self.has_side(row, side)) {
            if let Some(selecting) = &mut self.selecting {
                selecting.side = side;
            }
        }
    }

    fn move_head(&mut self, row: usize) {
        if let Some(selecting) = &mut self.selecting {
            selecting.head = row;
        }
        self.current = self.rows[row].hunk().or(self.current);
        if row <= self.top {
            self.top = row.saturating_sub(1);
        } else if row >= self.top + self.height {
            self.top = row + 1 - self.height;
        }
    }

    /// 这一行在 `side` 那边有没有代码。上下排时不分左右，是代码就行。
    fn has_side(&self, row: usize, side: Side) -> bool {
        match self.rows[row] {
            ReviewRow::Line { old, new, .. } if self.side_by_side => match side {
                Side::Before => old.is_some(),
                Side::Now => new.is_some(),
            },
            ReviewRow::Line { .. } => true,
            _ => false,
        }
    }

    /// 要写进批注的代码：选中的几行，没有选就是正在看的那处改动。
    pub(in crate::app::workbench) fn places_to_note(&self) -> Vec<(Place, Rope)> {
        match self.selection() {
            Some(selection) => self.selected_places(selection),
            None => {
                let Some((file, Hunk { old, new })) = self.current_hunk() else {
                    return Vec::new();
                };
                // 改过的取现在的样子；整个删掉的只有原来的。
                let (side, rows) = match new.is_empty() {
                    true => (Side::Before, old.clone()),
                    false => (Side::Now, new.clone()),
                };
                place(file, side, rows).into_iter().collect()
            }
        }
    }

    fn selected_places(&self, selection: ReviewSelection) -> Vec<(Place, Rope)> {
        let rows = &self.rows[selection.first..=selection.last];
        let Some(file) = rows.iter().find_map(|row| row.file()) else {
            return Vec::new();
        };
        let lines = rows.iter().filter_map(|row| match *row {
            ReviewRow::Line { old, new, .. } => Some((old, new)),
            _ => None,
        });
        let is_wanted = |side| selection.side.is_none_or(|selected| selected == side);
        // 上下排时，两边都有的行算现在的，只有原来才有的行算改动前的。
        let removed = |(old, new): (Option<usize>, Option<usize>)| {
            old.filter(|_| selection.side.is_some() || new.is_none())
        };
        let before = lines.clone().filter_map(removed);
        let before = before.filter(|_| is_wanted(Side::Before));
        let now = lines.filter_map(|(_, new)| new);
        let now = now.filter(|_| is_wanted(Side::Now));

        let file = self.file(file);
        // 选区跨过几处改动时，改动前的代码分成几段；左右对照时中间没改的也选上了，是一整段。
        let before = runs(before, selection.side.is_some());
        let before = before.into_iter().map(|rows| (Side::Before, rows));
        // 中间折叠起来的几行也算选中了。
        let now = runs(now, true).into_iter().map(|rows| (Side::Now, rows));
        before
            .chain(now)
            .filter_map(|(side, rows)| place(file, side, rows))
            .collect()
    }

    pub(super) fn bookmark(&self) -> Option<Bookmark> {
        let Selecting { anchor, head, side } = self.selecting?;
        let file = self.rows.get(head)?.file()?;
        let line = |row: usize| match *self.rows.get(row)? {
            ReviewRow::Line { old, new, .. } => match (new, old) {
                (Some(new), _) => Some((Side::Now, new)),
                (None, old) => Some((Side::Before, old?)),
            },
            _ => None,
        };
        Some(Bookmark {
            file: self.files.get(file)?.clone(),
            side,
            anchor: line(anchor)?,
            head: line(head)?,
        })
    }

    /// 行重排之后找回选区；那几行不见了就不选了。
    pub(super) fn restore_selection(&mut self, bookmark: Option<Bookmark>) {
        self.selecting = bookmark.and_then(|kept| {
            let path = &kept.file.file.path;
            let file = self.files.iter().position(|read| read.file.path == *path)?;
            let before = kept.file.file.diff.as_ref()?;
            let after = self.files[file].file.diff.as_ref()?;
            let find = |(side, row): (Side, usize)| {
                let row = match side {
                    Side::Before => moved_rows(&before.old, &after.old, row..row + 1).start,
                    Side::Now => moved_rows(&before.new, &after.new, row..row + 1).start,
                };
                self.rows.iter().position(|line| match *line {
                    ReviewRow::Line {
                        file: at, old, new, ..
                    } => {
                        let here = if side == Side::Before { old } else { new };
                        at == file && here == Some(row)
                    }
                    _ => false,
                })
            };
            Some(Selecting {
                anchor: find(kept.anchor)?,
                head: find(kept.head)?,
                side: kept.side,
            })
        });
        // 正按着鼠标时接着从原来的地方拖。
        self.pressed = self
            .pressed
            .and(self.selecting)
            .map(|selecting| (selecting.anchor, selecting.side));
    }
}

/// 一个文件里是代码的那些行的序号。
fn file_lines(
    rows: &[ReviewRow],
    file: Option<usize>,
) -> impl DoubleEndedIterator<Item = usize> + '_ {
    let rows = rows.iter().enumerate();
    let rows =
        rows.filter(move |(_, row)| matches!(row, ReviewRow::Line { .. }) && row.file() == file);
    rows.map(|(index, _)| index)
}

/// 把从小到大的行号并成一段段；`is_whole` 时中间有空缺也算一段。
fn runs(rows: impl Iterator<Item = usize>, is_whole: bool) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for row in rows {
        match runs.last_mut() {
            Some(run) if is_whole || run.end == row => run.end = row + 1,
            _ => runs.push(row..row + 1),
        }
    }
    runs
}

fn place(file: &ReviewFile, side: Side, rows: Range<usize>) -> Option<(Place, Rope)> {
    let diff = file.diff.as_ref()?;
    let text = match side {
        Side::Before => &diff.old,
        Side::Now => &diff.new,
    };
    Some((
        Place::new(file.path.clone(), side, text, rows),
        text.clone(),
    ))
}
