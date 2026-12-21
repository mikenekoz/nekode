use std::collections::BTreeMap;
use std::ops::Bound::{Excluded, Unbounded};
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::list_selection::{ListPanel, ListSelectionState};

/// 从重到轻排列，`min` 得到最严重的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProblemSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

impl ProblemSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Information => "info",
            Self::Hint => "hint",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProblemRange {
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

// 字段顺序就是排序顺序。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProblemItem {
    pub path: PathBuf,
    pub range: ProblemRange,
    pub severity: ProblemSeverity,
    pub message: String,
    pub source: Option<String>,
}

#[derive(Debug, Default)]
pub struct ProblemsState {
    list: ListSelectionState<ProblemItem>,
    /// 每个文件在列表里占的连续区间，更新一个文件时不必重排整列。
    ranges_by_path: BTreeMap<PathBuf, Range<usize>>,
}

impl ProblemsState {
    pub fn items(&self) -> &[ProblemItem] {
        self.list.items()
    }

    /// 某个文件的诊断，按位置排序。
    pub fn for_path(&self, path: &Path) -> &[ProblemItem] {
        self.ranges_by_path
            .get(path)
            .map_or(&[], |range| &self.list.items()[range.clone()])
    }

    /// 某个目录下（含子目录）所有文件的诊断。
    pub fn under_dir(&self, dir: &Path) -> &[ProblemItem] {
        // 路径按组件排序，同一目录下的文件必然相邻。
        let mut ranges = self
            .ranges_by_path
            .range((Excluded(dir.to_path_buf()), Unbounded))
            .take_while(|(path, _)| path.starts_with(dir))
            .map(|(_, range)| range);
        let Some(first) = ranges.next() else {
            return &[];
        };
        let end = ranges.last().map_or(first.end, |range| range.end);
        &self.list.items()[first.start..end]
    }

    pub fn selected(&self) -> Option<&ProblemItem> {
        self.list.selected()
    }

    pub fn list(&self) -> &dyn ListPanel {
        &self.list
    }

    pub fn list_mut(&mut self) -> &mut dyn ListPanel {
        &mut self.list
    }

    pub fn update_path(&mut self, path: PathBuf, mut items: Vec<ProblemItem>) -> bool {
        items.sort();

        debug_assert!(items.iter().all(|item| item.path == path));

        let existing_range = self.ranges_by_path.get(&path).cloned();
        let changed = match existing_range.as_ref() {
            Some(range) => &self.list.items()[range.clone()] != items.as_slice(),
            None => !items.is_empty(),
        };

        if !changed {
            return false;
        }

        let new_len = items.len();
        if let Some(range) = existing_range {
            let old_len = range.end.saturating_sub(range.start);
            self.list.edit_items(|list| {
                list.splice(range.clone(), items);
            });

            if new_len == 0 {
                self.ranges_by_path.remove(&path);
            } else {
                self.ranges_by_path
                    .insert(path.clone(), range.start..range.start + new_len);
            }

            let delta = new_len as isize - old_len as isize;
            self.shift_ranges_after(&path, delta);
        } else if new_len > 0 {
            let insert_at = self.insert_index_for_path(&path);
            self.list.edit_items(|list| {
                list.splice(insert_at..insert_at, items);
            });
            self.ranges_by_path
                .insert(path.clone(), insert_at..insert_at + new_len);
            self.shift_ranges_after(&path, new_len as isize);
        }

        true
    }

    fn insert_index_for_path(&self, path: &Path) -> usize {
        self.ranges_by_path
            .range((Excluded(path.to_path_buf()), Unbounded))
            .next()
            .map(|(_, range)| range.start)
            .unwrap_or(self.list.items().len())
    }

    fn shift_ranges_after(&mut self, path: &Path, delta: isize) {
        if delta == 0 {
            return;
        }

        let shifted_keys: Vec<PathBuf> = self
            .ranges_by_path
            .range((Excluded(path.to_path_buf()), Unbounded))
            .map(|(key, _)| key.clone())
            .collect();
        for key in shifted_keys {
            if let Some(range) = self.ranges_by_path.get_mut(&key) {
                range.start = offset_index(range.start, delta);
                range.end = offset_index(range.end, delta);
            }
        }
    }
}

fn offset_index(index: usize, delta: isize) -> usize {
    if delta >= 0 {
        index + delta as usize
    } else {
        let amount = (-delta) as usize;
        debug_assert!(index >= amount);
        index.saturating_sub(amount)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/problems.rs"]
mod tests;
