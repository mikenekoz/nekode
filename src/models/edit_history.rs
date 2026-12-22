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

/// 连着做的同一种小改动合成一步撤销。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// 逐个输入字符。空格之后又开始一个新词，就另起一步。
    TypeWord,
    TypeSpace,
    /// 逐个删除字符。
    Delete,
    Other,
}

impl Kind {
    fn of(changes: &[TextChange]) -> Self {
        let mut kinds = changes.iter().map(|change| {
            let (deleted, inserted) = (&change.deleted, &change.inserted);
            match inserted.chars().next() {
                _ if deleted.contains('\n') || inserted.contains('\n') => Self::Other,
                None => Self::Delete,
                Some(_) if !deleted.is_empty() || inserted.chars().nth(1).is_some() => Self::Other,
                Some(ch) if ch.is_whitespace() => Self::TypeSpace,
                Some(_) => Self::TypeWord,
            }
        });
        let first = kinds.next().unwrap_or(Self::Other);
        match kinds.all(|kind| kind == first) {
            true => first,
            false => Self::Other,
        }
    }

    fn continues(self, previous: Self) -> bool {
        match self {
            Self::TypeWord => previous == Self::TypeWord,
            Self::TypeSpace => matches!(previous, Self::TypeWord | Self::TypeSpace),
            Self::Delete => previous == Self::Delete,
            Self::Other => false,
        }
    }
}

struct Edit {
    revision: Revision,
    /// 同一组的几步，vim 的 `u` 一次撤销完。
    group: Option<u64>,
    kind: Kind,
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
    /// 当初改之前光标在哪里。
    pub origin: Vec<Pos>,
}

#[derive(Default)]
pub struct EditHistory {
    edits: Vec<Edit>,
    /// 前面这么多个是生效的，后面的是撤销掉的，还可以重做。
    done: usize,
    saved: Revision,
    group: Option<u64>,
    groups: u64,
    /// 现在开着几层组，最外面那层才算数。
    depth: usize,
}

impl EditHistory {
    /// 从现在起到 `end_group` 为止的编辑算一组。
    pub fn begin_group(&mut self) {
        if self.depth == 0 {
            self.groups += 1;
            self.group = Some(self.groups);
        }
        self.depth += 1;
    }

    pub fn end_group(&mut self) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 {
            self.group = None;
        }
    }

    /// 记下一次编辑。撤销掉的那些就不能再重做了。
    pub fn push(
        &mut self,
        changes: Vec<TextChange>,
        cursors_before: Vec<Pos>,
        cursors_after: Vec<Pos>,
    ) {
        self.edits.truncate(self.done);
        let kind = Kind::of(&changes);
        // 存过盘的地方要能撤销回去；光标挪过位置，就不算连着的了。
        let is_dirty = self.is_dirty();
        let previous = self.edits.last_mut().filter(|previous| {
            is_dirty
                && kind.continues(previous.kind)
                && previous.cursors_after == cursors_before
                && previous.group == self.group
        });
        if let Some(previous) = previous {
            previous.revision = Revision::next();
            previous.kind = kind;
            previous.changes.extend(changes);
            previous.cursors_after = cursors_after;
            return;
        }
        self.edits.push(Edit {
            revision: Revision::next(),
            group: self.group,
            kind,
            changes,
            cursors_before,
            cursors_after,
        });
        self.done += 1;
    }

    /// 顺带做的改动，光标不动：并进还没存盘的上一步，撤销时一起还原。
    pub fn amend(&mut self, changes: Vec<TextChange>, cursors: Vec<Pos>) {
        let is_dirty = self.is_dirty();
        self.edits.truncate(self.done);
        let Some(previous) = self.edits.last_mut().filter(|_| is_dirty) else {
            return self.push(changes, cursors.clone(), cursors);
        };
        previous.revision = Revision::next();
        previous.kind = Kind::Other;
        previous.changes.extend(changes);
    }

    pub fn undo(&mut self) -> Option<HistoryStep> {
        self.done = self.done.checked_sub(1)?;
        let edit = &self.edits[self.done];
        Some(HistoryStep {
            changes: edit.changes.iter().rev().map(TextChange::inverse).collect(),
            cursors: edit.cursors_before.clone(),
            origin: edit.cursors_before.clone(),
        })
    }

    pub fn redo(&mut self) -> Option<HistoryStep> {
        let edit = self.edits.get(self.done)?;
        self.done += 1;
        Some(HistoryStep {
            changes: edit.changes.clone(),
            cursors: edit.cursors_after.clone(),
            origin: edit.cursors_before.clone(),
        })
    }

    /// 撤销一整组。
    pub fn undo_group(&mut self) -> Option<HistoryStep> {
        let mut step = self.undo()?;
        let group = self.edits[self.done].group;
        while group.is_some() && self.done > 0 && self.edits[self.done - 1].group == group {
            let earlier = self.undo()?;
            step.changes.extend(earlier.changes);
            step.cursors = earlier.cursors;
            step.origin = earlier.origin;
        }
        Some(step)
    }

    pub fn redo_group(&mut self) -> Option<HistoryStep> {
        let mut step = self.redo()?;
        let group = self.edits[self.done - 1].group;
        while group.is_some() && self.edits.get(self.done).is_some_and(|e| e.group == group) {
            let later = self.redo()?;
            step.changes.extend(later.changes);
            step.cursors = later.cursors;
        }
        Some(step)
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
