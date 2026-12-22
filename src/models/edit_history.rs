//! 撤销和重做。只记在内存里，不落盘。

use super::cursor::Pos;
use super::TextChange;
use std::sync::atomic::{AtomicU64, Ordering};

/// 正文的一个状态。撤销回同一处时是同一个值，用来判断内容和磁盘上的是不是一样。
///
/// 刚打开的文件是默认值；之后每次编辑换一个新的，不同文件之间也不重复。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Revision(u64);

impl Revision {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

struct Edit {
    revision: Revision,
    changes: Vec<TextChange>,
    cursors_before: Vec<Pos>,
    cursors_after: Vec<Pos>,
}

/// 撤销或重做一步要做的事：应用这些改动，再把光标放到这里。
#[derive(Debug, PartialEq, Eq)]
pub struct HistoryStep {
    pub changes: Vec<TextChange>,
    /// 第一个是主光标。
    pub cursors: Vec<Pos>,
}

#[derive(Default)]
pub struct EditHistory {
    edits: Vec<Edit>,
    /// 前面这么多个是生效的，后面的是撤销掉的，还可以重做。
    done: usize,
    saved: Revision,
}

impl EditHistory {
    /// 记下一次编辑。撤销掉的那些就不能再重做了。
    pub fn push(
        &mut self,
        changes: Vec<TextChange>,
        cursors_before: Vec<Pos>,
        cursors_after: Vec<Pos>,
    ) {
        self.edits.truncate(self.done);
        self.edits.push(Edit {
            revision: Revision::next(),
            changes,
            cursors_before,
            cursors_after,
        });
        self.done += 1;
    }

    pub fn undo(&mut self) -> Option<HistoryStep> {
        self.done = self.done.checked_sub(1)?;
        let edit = &self.edits[self.done];
        Some(HistoryStep {
            changes: edit.changes.iter().rev().map(TextChange::inverse).collect(),
            cursors: edit.cursors_before.clone(),
        })
    }

    pub fn redo(&mut self) -> Option<HistoryStep> {
        let edit = self.edits.get(self.done)?;
        self.done += 1;
        Some(HistoryStep {
            changes: edit.changes.clone(),
            cursors: edit.cursors_after.clone(),
        })
    }

    pub fn revision(&self) -> Revision {
        let last = self.done.checked_sub(1).map(|index| &self.edits[index]);
        last.map_or(Revision::default(), |edit| edit.revision)
    }

    /// 有没有未保存的修改。
    pub fn is_dirty(&self) -> bool {
        self.revision() != self.saved
    }

    /// `revision` 是写进磁盘的那个状态，写盘期间可能又有了新的编辑，不一定是当前的。
    pub fn mark_saved(&mut self, revision: Revision) {
        self.saved = revision;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/models/edit_history.rs"]
mod tests;
