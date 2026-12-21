use crate::core::Command;
use crate::kernel::state::EditorTarget;
use crate::kernel::{Effect, FocusTarget, OverlayKind, SearchResultItem};
use std::path::PathBuf;

use super::DispatchResult;

/// 滚轮或翻页键一次滚动几行。
const SCROLL_ROWS: isize = 3;

impl super::Store {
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
            Command::GlobalSearchStart if kind == OverlayKind::Search => {
                return self.start_global_search()
            }
            Command::GlobalSearchStart => false,
            _ => unreachable!("non-search command passed to reduce_search_command"),
        };
        DispatchResult::changed(changed)
    }

    fn start_global_search(&mut self) -> DispatchResult {
        if !self.state.search.begin_search() {
            return DispatchResult::changed(false);
        }
        DispatchResult {
            effects: vec![Effect::StartGlobalSearch {
                root: self.state.workspace_root.clone(),
                pattern: self.state.search.query.clone(),
                // 界面上没有这两个开关：固定按字面量搜索，不分大小写。
                case_sensitive: false,
                use_regex: false,
            }],
            state_changed: true,
        }
    }

    fn open_selected(&mut self, kind: OverlayKind) -> DispatchResult {
        let target = match kind {
            OverlayKind::CodeActions => return self.apply_selected_code_action(),
            OverlayKind::Search => self.selected_search_target(),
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
            Some((path, target)) => self.open_location(path, target),
            None => DispatchResult::changed(false),
        }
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
        let mat = file.matches.get(match_index)?;
        Some((file.path.clone(), EditorTarget::ByteOffset(mat.start)))
    }

    fn apply_selected_code_action(&mut self) -> DispatchResult {
        let Some(action) = self.state.code_actions.selected().cloned() else {
            return DispatchResult::changed(false);
        };
        self.state.code_actions.clear();
        self.state.ui.focus = FocusTarget::Editor;

        let mut effects = Vec::new();
        if let Some(edit) = action.edit {
            self.apply_workspace_edit(edit, &mut effects);
        }
        if let Some(command) = action.command {
            effects.push(Effect::LspExecuteCommand {
                command: command.command,
                arguments: command.arguments,
            });
        }
        DispatchResult {
            effects,
            state_changed: true,
        }
    }
}
