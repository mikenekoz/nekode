use crate::kernel::panel::list_selection::{ListPanel, ListSelectionState};
use crate::kernel::services::ports::{FileMatches, GlobalSearchMessage, Match};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct SearchFileResult {
    pub path: PathBuf,
    pub matches: Vec<Match>,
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
    pub active_search_id: Option<u64>,
    pub files_searched: usize,
    pub files_with_matches: usize,
    pub total_matches: usize,
    pub file_count: usize,
    pub files: Vec<SearchFileResult>,
    /// 展开后的结果行：文件标题，以及它下面的各处匹配。
    pub list: ListSelectionState<SearchResultItem>,
    pub last_error: Option<String>,
}

impl SearchState {
    pub fn begin_search(&mut self) -> bool {
        if self.query.is_empty() {
            return false;
        }

        self.searching = true;
        self.active_search_id = None;
        self.files_searched = 0;
        self.files_with_matches = 0;
        self.total_matches = 0;
        self.file_count = 0;
        self.files.clear();
        self.list.clear();
        self.last_error = None;

        true
    }

    pub fn set_active_search_id(&mut self, search_id: u64) -> bool {
        if self.active_search_id == Some(search_id) {
            return false;
        }
        self.active_search_id = Some(search_id);
        true
    }

    pub fn append_query_char(&mut self, ch: char) -> bool {
        // 搜索框无文本光标，编辑恒在末尾，等价 push/pop。
        self.query.push(ch);
        true
    }

    pub fn backspace_query(&mut self) -> bool {
        self.query.pop().is_some()
    }

    pub fn apply_message(&mut self, msg: GlobalSearchMessage) -> bool {
        let search_id = match &msg {
            GlobalSearchMessage::FileMatches { search_id, .. }
            | GlobalSearchMessage::Progress { search_id, .. }
            | GlobalSearchMessage::Complete { search_id, .. }
            | GlobalSearchMessage::Cancelled { search_id }
            | GlobalSearchMessage::Error { search_id, .. } => *search_id,
        };

        if self.active_search_id != Some(search_id) {
            return false;
        }

        match msg {
            GlobalSearchMessage::FileMatches {
                file_matches: FileMatches { path, matches },
                ..
            } => {
                self.total_matches += matches.len();
                self.file_count += 1;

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
                true
            }
            GlobalSearchMessage::Progress {
                files_searched,
                files_with_matches,
                ..
            } => {
                let changed = self.files_searched != files_searched
                    || self.files_with_matches != files_with_matches;
                self.files_searched = files_searched;
                self.files_with_matches = files_with_matches;
                changed
            }
            GlobalSearchMessage::Complete {
                total_files,
                total_matches,
                ..
            } => {
                let changed = self.searching
                    || self.files_searched != total_files
                    || self.total_matches != total_matches;
                self.searching = false;
                self.files_searched = total_files;
                self.total_matches = total_matches;
                changed
            }
            GlobalSearchMessage::Cancelled { .. } => {
                let changed = self.searching;
                self.searching = false;
                changed
            }
            GlobalSearchMessage::Error { message, .. } => {
                let changed =
                    self.searching || self.last_error.as_deref() != Some(message.as_str());
                self.searching = false;
                self.last_error = Some(message);
                changed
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
