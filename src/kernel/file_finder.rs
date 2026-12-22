//! 快速打开：输入名字的一部分，在工作区里找文件。

use super::command_line::parse_position;
use super::panel::list_selection::{ListPanel, ListSelectionState};
use crate::core::fuzzy::fuzzy_match_path;

/// 列表最多显示这么多条；再多也不会有人往下翻。
const MAX_RESULTS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFile {
    /// 相对工作区根目录，用 `/` 分隔。
    pub path: String,
    /// 路径里匹配上的字符的字节位置。
    pub positions: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct FileFinder {
    pub query: String,
    /// 正在列出工作区里的文件。
    pub scanning: bool,
    /// 最近打开的，排在最前。
    recent: Vec<String>,
    /// 其余的文件。
    files: Vec<String>,
    pub list: ListSelectionState<FoundFile>,
}

impl FileFinder {
    /// 重新开始。上次的文件先留着，等新的列出来再换掉。
    pub fn start(&mut self) {
        self.query.clear();
        self.scanning = true;
        self.filter();
    }

    pub fn set_files(&mut self, files: Vec<String>) {
        self.scanning = false;
        self.set_others(files);
        // 已经往下选过的还选着它；没动过的，选新列表里的第一个。
        let has_moved = self.list.selected_index() > 0;
        let selected = self.list.selected().filter(|_| has_moved);
        let selected = selected.map(|file| file.path.clone());
        self.filter();
        let listed = |path| self.list.items().iter().position(|file| file.path == path);
        if let Some(row) = selected.and_then(listed) {
            self.list.select(row);
        }
    }

    /// 换成现在的 `recent`；新的列表还没出来时，上次的也按它排。
    pub fn set_recent(&mut self, recent: Vec<String>) {
        self.recent = recent;
        let files = std::mem::take(&mut self.files);
        self.set_others(files);
        self.filter();
    }

    fn set_others(&mut self, mut files: Vec<String>) {
        files.retain(|file| !self.recent.contains(file));
        self.files = files;
    }

    pub fn edit_query(&mut self, edit: impl FnOnce(&mut String)) {
        edit(&mut self.query);
        self.filter();
    }

    /// 输入末尾的 `:行` 或 `:行:列` 是打开之后要去的地方。
    pub fn position(&self) -> Option<(usize, Option<usize>)> {
        parse_position(self.query.split_once(':')?.1)
    }

    fn filter(&mut self) {
        let name = self.query.split(':').next().unwrap_or_default();
        let mut found: Vec<_> = self
            .recent
            .iter()
            .chain(&self.files)
            .filter_map(|path| Some((fuzzy_match_path(name, path)?, path)))
            .collect();
        if !name.trim().is_empty() {
            // 排序是稳定的：分数和长度都一样时，最近打开的在前。
            found.sort_by_key(|(found, path)| (std::cmp::Reverse(found.score), path.len()));
        }
        found.truncate(MAX_RESULTS);
        self.list.clear();
        self.list.edit_items(|items| {
            items.extend(found.into_iter().map(|(found, path)| FoundFile {
                path: path.clone(),
                positions: found.positions,
            }))
        });
    }
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/file_finder.rs"]
mod tests;
