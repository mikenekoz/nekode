use crate::kernel::panel::list_selection::{ListPanel, ListSelectionState};
use crate::kernel::services::ports::{FileMatches, FoundLine, GlobalSearchMessage};
use crate::models::{Matcher, SearchQuery};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct SearchFileResult {
    pub path: PathBuf,
    pub matches: Vec<FoundLine>,
    pub expanded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchResultItem {
    FileHeader {
        file_index: usize,
    },
    MatchLine {
        file_index: usize,
        match_index: usize,
    },
}

#[derive(Debug, Default)]
pub struct SearchState {
    pub query: String,
    pub searching: bool,
    pub files_searched: usize,
    /// 匹配太多，后面的没有列出来。
    pub is_truncated: bool,
    pub files: Vec<SearchFileResult>,
    /// 展开后的结果行：文件标题，以及它下面的各处匹配。
    pub list: ListSelectionState<SearchResultItem>,
    pub last_error: Option<String>,
}

impl SearchState {
    /// 清空上次的结果。没有输入或者搜索词不合法时返回 `None`，不用搜索。
    pub fn begin_search(&mut self) -> Option<Matcher> {
        self.searching = false;
        self.files_searched = 0;
        self.is_truncated = false;
        self.files.clear();
        self.list.clear();
        self.last_error = None;
        if self.query.is_empty() {
            return None;
        }
        let matcher = self.matcher();
        self.searching = matcher.is_ok();
        matcher.map_err(|error| self.last_error = Some(error)).ok()
    }

    pub fn matcher(&self) -> Result<Matcher, String> {
        // 界面上没有这两个开关：固定按字面量搜索，不分大小写。
        let query = SearchQuery {
            pattern: self.query.clone(),
            case_sensitive: false,
            is_regex: false,
            whole_word: false,
        };
        query.compile()
    }

    pub fn total_matches(&self) -> usize {
        self.files.iter().map(|file| file.matches.len()).sum()
    }

    pub fn apply_message(&mut self, message: GlobalSearchMessage) {
        match message {
            GlobalSearchMessage::Found {
                files,
                files_searched,
            } => {
                self.files_searched = files_searched;
                for FileMatches { path, matches } in files {
                    let file_index = self.files.len();
                    let match_count = matches.len();
                    self.files.push(SearchFileResult {
                        path,
                        matches,
                        expanded: true,
                    });
                    self.list.edit_items(|rows| {
                        rows.push(SearchResultItem::FileHeader { file_index });
                        rows.extend(match_rows(file_index, match_count));
                    });
                }
            }
            GlobalSearchMessage::Finished { is_truncated } => {
                self.searching = false;
                self.is_truncated = is_truncated;
            }
        }
    }

    /// 选中的是文件标题时，展开或收起它。
    pub fn toggle_selected_file(&mut self) -> bool {
        let Some(SearchResultItem::FileHeader { file_index }) = self.list.selected().copied()
        else {
            return false;
        };
        self.toggle_file(file_index)
    }

    fn toggle_file(&mut self, file_index: usize) -> bool {
        let Some(file) = self.files.get_mut(file_index) else {
            return false;
        };
        let header = SearchResultItem::FileHeader { file_index };
        let Some(header_row) = self.list.items().iter().position(|row| *row == header) else {
            return false;
        };

        file.expanded = !file.expanded;
        let expanded = file.expanded;
        let count = file.matches.len();
        let first = header_row + 1;
        let selected = self.list.selected_index();
        self.list.edit_items(|rows| {
            if expanded {
                rows.splice(first..first, match_rows(file_index, count));
            } else {
                rows.drain(first..first + count);
            }
        });

        // 选中的行跟着内容走；它被收起来了就落到标题上。
        let selected = if selected <= header_row {
            selected
        } else if expanded {
            selected + count
        } else if selected < first + count {
            header_row
        } else {
            selected - count
        };
        self.list.select(selected);
        true
    }
}

fn match_rows(file_index: usize, count: usize) -> impl Iterator<Item = SearchResultItem> {
    (0..count).map(move |match_index| SearchResultItem::MatchLine {
        file_index,
        match_index,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/search.rs"]
mod tests;
