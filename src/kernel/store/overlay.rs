use crate::core::Command;
use crate::kernel::state::{EditorTarget, FoundPlace};
use crate::kernel::{Effect, FocusTarget, OverlayKind, SearchResultItem};
use std::path::PathBuf;

use super::DispatchResult;

/// 滚轮或翻页键一次滚动几行。
const SCROLL_ROWS: isize = 3;

impl super::Store {
    /// 打开「快速打开」，并重新列出工作区里的文件。
    pub(super) fn find_file(&mut self) -> DispatchResult {
        self.state.file_finder.start();
        self.open_overlay(OverlayKind::Files);
        DispatchResult {
            effects: vec![Effect::ListFiles {
                root: self.state.workspace_root.clone(),
            }],
            state_changed: true,
        }
    }

    /// 打开全局搜索。选中了文字就直接找它，否则接着看上次的结果。
    pub(super) fn search_workspace(&mut self) -> DispatchResult {
        let selected = self.state.active_tab().and_then(|tab| tab.selected_words());
        let opened = self.open_overlay(OverlayKind::Search);
        match selected {
            Some(selected) if selected != self.state.search.query => {
                self.state.search.query = selected;
                self.start_global_search()
            }
            _ => DispatchResult::changed(opened),
        }
    }

    /// 改动浮层的输入框，列表随之更新。只有搜索和快速打开有输入框。
    pub(super) fn edit_overlay_query(&mut self, edit: impl FnOnce(&mut String)) -> DispatchResult {
        match self.state.ui.overlay.active {
            Some(OverlayKind::Search) => {
                edit(&mut self.state.search.query);
                self.start_global_search()
            }
            Some(OverlayKind::Files) => {
                self.state.file_finder.edit_query(edit);
                DispatchResult::changed(true)
            }
            _ => DispatchResult::changed(false),
        }
    }

    /// 浮层列表的命令。命令名里的 `SearchResults` 是历史叫法，对所有浮层都生效。
    pub(super) fn reduce_search_command(&mut self, command: Command) -> DispatchResult {
        let kind = match self.state.ui.overlay.active {
            Some(kind) if self.state.ui.focus == FocusTarget::Overlay => kind,
            _ => return DispatchResult::changed(false),
        };
        let list = self.state.overlay_list_mut(kind);

        let changed = match command {
            Command::SearchResultsMoveUp => list.move_selection(-1),
            Command::SearchResultsMoveDown => list.move_selection(1),
            Command::SearchResultsScrollUp => list.scroll(-SCROLL_ROWS),
            Command::SearchResultsScrollDown => list.scroll(SCROLL_ROWS),
            Command::SearchResultsToggleExpand => {
                kind == OverlayKind::Search && self.state.search.toggle_selected_file()
            }
            Command::SearchResultsOpenSelected => return self.open_selected(kind),
            Command::OverlayBackspace => {
                return self.edit_overlay_query(|query| {
                    query.pop();
                })
            }
            _ => unreachable!("non-search command passed to reduce_search_command"),
        };
        DispatchResult::changed(changed)
    }

    fn start_global_search(&mut self) -> DispatchResult {
        let effect = match self.state.search.begin_search() {
            Some(matcher) => Effect::StartGlobalSearch {
                root: self.state.workspace_root.clone(),
                matcher,
            },
            None => Effect::CancelGlobalSearch,
        };
        DispatchResult {
            effects: vec![effect],
            state_changed: true,
        }
    }

    fn open_selected(&mut self, kind: OverlayKind) -> DispatchResult {
        let target = match kind {
            OverlayKind::CodeActions => return self.apply_selected_code_action(),
            OverlayKind::Search => self.selected_search_target(),
            OverlayKind::Files => return self.open_found_file(),
            OverlayKind::Notes => return self.go_to_selected_note(),
            OverlayKind::Problems => self.state.problems.selected().map(|item| {
                let (line, column) = (item.range.start_line, item.range.start_col);
                (item.path.clone(), EditorTarget::Lsp { line, column })
            }),
            OverlayKind::Locations => self.state.locations.selected().map(|item| {
                let (line, column) = (item.line, item.column);
                (item.path.clone(), EditorTarget::Lsp { line, column })
            }),
            OverlayKind::Symbols => self.state.symbols.selected().map(|item| {
                let (line, column) = (item.line, item.column);
                (item.path.clone(), EditorTarget::Lsp { line, column })
            }),
        };
        match target {
            Some((path, target)) => self.open_from_list(path, Some(target)),
            None => DispatchResult::changed(false),
        }
    }

    fn open_found_file(&mut self) -> DispatchResult {
        let finder = &self.state.file_finder;
        let Some(file) = finder.list.selected() else {
            return DispatchResult::changed(false);
        };
        let path = self.state.workspace_root.join(&file.path);
        let target = finder.position().map(|(line, column)| EditorTarget::Line {
            line: line.saturating_sub(1),
            column: column.map(|column| column.saturating_sub(1)),
        });
        self.close_overlay();
        self.open_from_list(path, target)
    }

    /// 选中文件标题时跳到它的第一处匹配。
    fn selected_search_target(&self) -> Option<(PathBuf, EditorTarget)> {
        let search = &self.state.search;
        let (file_index, match_index) = match *search.list.selected()? {
            SearchResultItem::FileHeader { file_index } => (file_index, 0),
            SearchResultItem::MatchLine {
                file_index,
                match_index,
            } => (file_index, match_index),
        };
        let file = search.files.get(file_index)?;
        let found = file.matches.get(match_index)?;
        let place = FoundPlace {
            matcher: search.matcher().ok()?,
            found: found.clone(),
            index: match_index,
            count: file.matches.len(),
        };
        Some((file.path.clone(), EditorTarget::Found(Box::new(place))))
    }

    fn apply_selected_code_action(&mut self) -> DispatchResult {
        let Some(action) = self.state.code_actions.selected().cloned() else {
            return DispatchResult::changed(false);
        };
        self.state.code_actions.clear();
        self.state.ui.focus = FocusTarget::Editor;

        let path = self.state.active_tab().and_then(|tab| tab.path.clone());
        let mut effects = Vec::new();
        if let Some(edit) = action.edit {
            self.apply_workspace_edit(edit, &mut effects);
        }
        if let (Some(command), Some(path)) = (action.command, path) {
            effects.push(Effect::LspExecuteCommand { path, command });
        }
        DispatchResult {
            effects,
            state_changed: true,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/overlay.rs"]
mod tests;
