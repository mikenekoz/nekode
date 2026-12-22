use crate::core::edit::{Edit, Motion, Target};
use crate::core::text_window::column_of;
use crate::core::Command;
use crate::kernel::Effect;
use crate::models::{Granularity, Revision};

use super::action::EditorAction;
use super::state::{
    DiskState, EditorPaneState, EditorState, EditorTabState, ReloadCause, ReloadRequest,
    SearchBarMode, SearchBarState, TabId,
};
use super::viewport::ScreenRow;
use super::ParsedSyntax;

impl EditorState {
    pub fn dispatch_action(&mut self, action: EditorAction) -> (bool, Vec<Effect>) {
        self.before_vim();
        let (changed, mut effects) = match action {
            EditorAction::OpenFile {
                pane,
                path,
                content,
            } => self.open_file(pane, path, content),
            EditorAction::GotoByteOffset { pane, byte_offset } => {
                self.goto_byte_offset(pane, byte_offset)
            }
            EditorAction::RestoreView { pane, cursor, top } => {
                self.with_active_tab(pane, |tab, _| tab.restore_view(cursor, top))
            }
            EditorAction::SetActiveTab { pane, index } => self.set_active_tab(pane, index),
            EditorAction::SetViewportSize {
                pane,
                width,
                height,
            } => self.set_viewport_size(pane, width, height),
            EditorAction::InsertText { pane, text } => self.insert_text(pane, &text),
            EditorAction::PutText { pane, text, put } => self.put_text(pane, &text, put),
            EditorAction::SetCommittedText { tab_id, text } => self
                .with_tab(tab_id, |tab, tab_size| {
                    tab.set_committed_text(text, tab_size)
                }),
            EditorAction::ToggleChange { pane, line } => {
                self.with_active_tab(pane, |tab, tab_size| tab.toggle_change(line, tab_size))
            }
            EditorAction::RevertChange { pane, line } => {
                self.with_active_tab(pane, |tab, tab_size| tab.revert_change(line, tab_size))
            }
            EditorAction::ReplaceRanges { tab_id, edits } => {
                self.with_tab(tab_id, |tab, tab_size| tab.replace_ranges(edits, tab_size))
            }
            EditorAction::OnRow { pane, row, command } => self.run_on_row(pane, row, command),
            EditorAction::PutRows {
                pane,
                row,
                register,
                before,
            } => self.put_rows(pane, row, register, before),
            EditorAction::Preview { pane, edits } => {
                self.with_active_tab(pane, |tab, _| tab.show_preview(edits))
            }
            EditorAction::SetSearch { pane, query } => {
                if let Some(pane) = self.panes.get_mut(pane) {
                    pane.search_bar.search_next(query);
                }
                (false, Vec::new())
            }
            EditorAction::StopHighlighting { pane } => {
                let pane = self.panes.get_mut(pane);
                (
                    pane.is_some_and(|p| p.search_bar.stop_highlighting()),
                    Vec::new(),
                )
            }
            EditorAction::EndWithNewline { tab_id } => {
                self.with_tab(tab_id, |tab, tab_size| tab.end_with_newline(tab_size))
            }
            EditorAction::InsertSnippet {
                tab_id,
                range,
                snippet,
                others,
            } => self.with_tab(tab_id, |tab, tab_size| {
                tab.insert_snippet(range, &snippet, others, tab_size)
            }),
            EditorAction::PlaceCursor {
                pane,
                row,
                col,
                granularity,
            } => self.place_cursor(pane, row, col, granularity),
            EditorAction::AddCursorAt { pane, row, col } => self.add_cursor_at(pane, row, col),
            EditorAction::ExtendSelection { pane, row, col } => {
                self.extend_selection(pane, row, col)
            }
            EditorAction::EndSelectionGesture { pane } => self.end_selection_gesture(pane),
            EditorAction::Scroll { pane, delta_lines } => self.scroll(pane, delta_lines),
            EditorAction::ScrollTo { pane, line } => self.scroll_view(pane, |tab| {
                ScreenRow::text(line.min(tab.buffer.len_lines().saturating_sub(1)))
            }),
            EditorAction::SetExtraRows { pane, rows } => {
                self.with_active_tab(pane, |tab, tab_size| tab.set_extra_rows(rows, tab_size))
            }
            EditorAction::ScrollHorizontal {
                pane,
                delta_columns,
            } => self.scroll_horizontal(pane, delta_columns),
            EditorAction::SearchBarInput { pane, text } => self.search_bar_input(pane, &text),
            EditorAction::Saved {
                pane,
                path,
                success,
                revision,
            } => self.saved(pane, path, success, revision),
            EditorAction::CloseTabs { pane, tab_ids } => self.close_tabs(pane, &tab_ids),
            EditorAction::MoveTab {
                pane,
                tab_id,
                to_index,
            } => self.move_tab(pane, tab_id, to_index),
            EditorAction::FileReloaded { content, request } => self.file_reloaded(request, content),
            EditorAction::SyntaxParsed { tab_id, parsed } => self.syntax_parsed(tab_id, parsed),
            EditorAction::FileExternallyModified { path } => self.file_externally_modified(path),
            EditorAction::ReloadFailed {
                request,
                is_missing,
            } => self.reload_failed(request, is_missing),
            EditorAction::FileExternallyDeleted { path } => self.file_externally_deleted(path),
        };

        self.after_vim();
        effects.extend(self.next_parse_jobs());
        (changed | self.refresh_searches(), effects)
    }

    pub fn apply_command(&mut self, pane: usize, command: Command) -> (bool, Vec<Effect>) {
        self.before_vim();
        let (changed, mut effects) = match command {
            Command::NextTab => self.next_tab(pane),
            Command::PrevTab => self.prev_tab(pane),
            Command::ScrollUp => self.scroll(pane, -1),
            Command::ScrollDown => self.scroll(pane, 1),
            Command::Find => self.toggle_search_bar(pane),
            Command::Replace => self.show_search_bar(pane, SearchBarMode::Replace),
            Command::FindNext | Command::FindPrev if self.is_prompting(pane) => {
                self.confirm_search(pane)
            }
            Command::FindNext => self.step_match(pane, true),
            Command::FindPrev => self.step_match(pane, false),
            Command::EditorSearchBarClose => self.close_search_bar(pane),
            Command::EditorSearchBarReplaceCurrent => self.replace_current(pane),
            Command::EditorSearchBarReplaceAll => self.replace_all(pane),
            Command::EditorSearchBarSwitchField
            | Command::EditorSearchBarToggleCaseSensitive
            | Command::EditorSearchBarToggleRegex
            | Command::EditorSearchBarToggleReplaceMode
            | Command::EditorSearchBarCursorLeft
            | Command::EditorSearchBarCursorRight
            | Command::EditorSearchBarCursorHome
            | Command::EditorSearchBarCursorEnd
            | Command::EditorSearchBarBackspace
            | Command::EditorSearchBarDeleteForward => self.search_bar_command(pane, command),
            Command::Vim(command) => self.run_vim(pane, command),
            Command::Edit(edit) if edit.register.is_some() => self.run_edit(pane, edit),
            Command::Move(motion, count) if !motion.is_plain() => {
                self.move_to_located(pane, motion, count, Command::Move)
            }
            Command::Select(motion, count) if !motion.is_plain() => {
                self.move_to_located(pane, motion, count, Command::Select)
            }
            Command::Copy | Command::Cut => {
                let cuts = command == Command::Cut;
                let done = self.forward_to_active_tab(pane, command);
                self.record_copied(&done.1, cuts);
                done
            }
            cmd => self.forward_to_active_tab(pane, cmd),
        };

        self.after_vim();
        effects.extend(self.next_parse_jobs());
        (changed | self.refresh_searches(), effects)
    }

    fn is_prompting(&self, pane: usize) -> bool {
        let pane = self.pane(pane);
        pane.is_some_and(|pane| pane.search_bar.is_prompting())
    }

    fn confirm_search(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        self.with_search(pane, EditorPaneState::confirm_search)
    }

    fn move_to_located(
        &mut self,
        pane: usize,
        motion: Motion,
        count: usize,
        command: fn(Motion, usize) -> Command,
    ) -> (bool, Vec<Effect>) {
        match self.located(pane, motion, count) {
            Some(motion) => self.forward_to_active_tab(pane, command(motion, count)),
            None => (false, Vec::new()),
        }
    }

    pub(super) fn located_edit(&mut self, pane: usize, edit: Edit) -> Option<Edit> {
        let Target::Motion(motion) = edit.target else {
            return Some(edit);
        };
        let target = Target::Motion(self.located(pane, motion, edit.count)?);
        Some(Edit { target, ..edit })
    }

    /// 搜索栏开着时才处理。
    fn with_search(
        &mut self,
        pane: usize,
        run: impl FnOnce(&mut EditorPaneState, u8) -> bool,
    ) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let pane = self.panes.get_mut(pane);
        let pane = pane.filter(|pane| pane.search_bar.visible);
        (pane.is_some_and(|pane| run(pane, tab_size)), Vec::new())
    }

    fn close_search_bar(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        self.with_search(pane, |pane, _| {
            pane.cancel_search();
            pane.search_bar.hide();
            true
        })
    }

    fn show_search_bar(&mut self, pane: usize, mode: SearchBarMode) -> (bool, Vec<Effect>) {
        let Some(pane) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        pane.show_search_bar(mode);
        (true, Vec::new())
    }

    fn toggle_search_bar(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        match self.pane(pane) {
            Some(state) if state.search_bar.visible => self.close_search_bar(pane),
            _ => self.show_search_bar(pane, SearchBarMode::Search),
        }
    }

    fn step_match(&mut self, pane: usize, forward: bool) -> (bool, Vec<Effect>) {
        self.with_search(pane, |pane, tab_size| pane.step_match(forward, tab_size))
    }

    fn search_bar_input(&mut self, pane: usize, text: &str) -> (bool, Vec<Effect>) {
        self.edit_search_bar(pane, |bar| {
            bar.insert(text);
            true
        })
    }

    fn search_bar_command(&mut self, pane: usize, command: Command) -> (bool, Vec<Effect>) {
        self.edit_search_bar(pane, |bar| bar.apply_command(command))
    }

    /// 搜索条件变了就跳到光标之后的第一处，边输入边看得到结果。
    fn edit_search_bar(
        &mut self,
        pane: usize,
        edit: impl FnOnce(&mut SearchBarState) -> bool,
    ) -> (bool, Vec<Effect>) {
        self.with_search(pane, |pane, tab_size| {
            let changed = edit(&mut pane.search_bar);
            pane.return_to_prompt();
            if pane.refresh_search() {
                pane.goto_current_match(tab_size);
            }
            changed
        })
    }

    fn replace_current(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        self.with_search(pane, EditorPaneState::replace_current)
    }

    fn replace_all(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        self.with_search(pane, EditorPaneState::replace_all)
    }

    fn refresh_searches(&mut self) -> bool {
        let refresh = |changed, pane: &mut EditorPaneState| pane.refresh_search() | changed;
        self.panes.iter_mut().fold(false, refresh)
    }

    fn open_file(
        &mut self,
        pane: usize,
        path: std::path::PathBuf,
        content: String,
    ) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let default_height = self.config.default_viewport_height;
        let config = self.config.clone();
        let already_open = self
            .panes
            .iter()
            .flat_map(|pane| pane.tabs.iter())
            .any(|tab| tab.path.as_ref() == Some(&path));

        let tab_id = self.alloc_tab_id();
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };

        let (vw, vh) = pane_state
            .active_tab()
            .map(|t| (t.viewport.width, t.viewport.height))
            .unwrap_or((80, default_height));

        let changed = pane_state.open_file(tab_id, path, &content, &config);
        if changed && !already_open {
            self.open_paths_version = self.open_paths_version.saturating_add(1);
        }

        if let Some(active) = pane_state.active_tab_mut() {
            active.viewport.width = vw;
            active.viewport.height = vh;
            active.keep_cursor_in_view(tab_size);
        }

        (changed, Vec::new())
    }

    fn goto_byte_offset(&mut self, pane: usize, byte_offset: usize) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };

        tab.goto_byte_offset(byte_offset, tab_size);
        (true, Vec::new())
    }

    fn set_active_tab(&mut self, pane: usize, index: usize) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };

        (pane_state.set_active(index), Vec::new())
    }

    fn set_viewport_size(
        &mut self,
        pane: usize,
        width: usize,
        height: usize,
    ) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };

        let mut changed = pane_state.set_viewport_size(width, height);
        for tab in &mut pane_state.tabs {
            let before = (tab.viewport.top(), tab.viewport.horiz_offset);
            tab.keep_cursor_in_view(tab_size);
            changed |= (tab.viewport.top(), tab.viewport.horiz_offset) != before;
        }

        (changed, Vec::new())
    }

    fn next_tab(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        (pane_state.next_tab(), Vec::new())
    }

    fn prev_tab(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        (pane_state.prev_tab(), Vec::new())
    }

    fn close_tabs(&mut self, pane: usize, tab_ids: &[TabId]) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        if !pane_state.close_tabs(tab_ids) {
            return (false, Vec::new());
        }
        self.open_paths_version = self.open_paths_version.saturating_add(1);
        (true, Vec::new())
    }

    fn move_tab(&mut self, pane: usize, tab_id: TabId, to_index: usize) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(from_index) = pane_state.tabs.iter().position(|tab| tab.id == tab_id) else {
            return (false, Vec::new());
        };

        let mut to_index = to_index.min(pane_state.tabs.len());
        if to_index > from_index {
            to_index -= 1;
        }
        if to_index == from_index {
            return (false, Vec::new());
        }

        let active_id = pane_state.tabs[pane_state.active].id;
        let tab = pane_state.tabs.remove(from_index);
        pane_state.tabs.insert(to_index, tab);
        pane_state.active = pane_state
            .tabs
            .iter()
            .position(|tab| tab.id == active_id)
            .unwrap_or(0);
        (true, Vec::new())
    }

    fn forward_to_active_tab(&mut self, pane: usize, command: Command) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };
        tab.apply_command(command, pane, &self.config)
    }

    fn insert_text(&mut self, pane: usize, text: &str) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };
        let pastes_after = tab.vim.on_char && !tab.has_any_selection();
        if pastes_after {
            tab.step_past_chars();
        }
        let changed = tab.insert_text(text, tab_size);
        if pastes_after {
            tab.step_back();
        }
        (changed, Vec::new())
    }

    fn with_tab(
        &mut self,
        tab_id: TabId,
        run: impl FnOnce(&mut EditorTabState, u8) -> bool,
    ) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let mut tabs = self.panes.iter_mut().flat_map(|pane| &mut pane.tabs);
        let tab = tabs.find(|tab| tab.id == tab_id);
        (tab.is_some_and(|tab| run(tab, tab_size)), Vec::new())
    }

    fn place_cursor(
        &mut self,
        pane: usize,
        row: usize,
        col: usize,
        granularity: Granularity,
    ) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };
        let changed = tab.place_cursor(row, col, granularity, tab_size);
        (changed, Vec::new())
    }

    fn add_cursor_at(&mut self, pane: usize, row: usize, col: usize) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };
        let changed = tab.add_cursor_at(row, col, tab_size);
        (changed, Vec::new())
    }

    fn extend_selection(&mut self, pane: usize, row: usize, col: usize) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };
        let changed = tab.extend_selection(row, col, tab_size);
        (changed, Vec::new())
    }

    fn end_selection_gesture(&mut self, pane: usize) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };
        let changed = tab.end_selection_gesture();
        (changed, Vec::new())
    }

    fn scroll(&mut self, pane: usize, delta_lines: isize) -> (bool, Vec<Effect>) {
        self.scroll_view(pane, |tab| tab.row_at(tab.viewport.top(), delta_lines))
    }

    fn scroll_view(
        &mut self,
        pane: usize,
        to: impl FnOnce(&EditorTabState) -> ScreenRow,
    ) -> (bool, Vec<Effect>) {
        let Some(tab) = self.panes.get_mut(pane).and_then(|p| p.active_tab_mut()) else {
            return (false, Vec::new());
        };
        let top = to(tab);
        let moved = top != tab.viewport.top();
        if moved {
            tab.viewport.follow_cursor = false;
            tab.viewport.scroll_to(top);
        }
        (moved, Vec::new())
    }

    fn with_active_tab(
        &mut self,
        pane: usize,
        run: impl FnOnce(&mut EditorTabState, u8) -> bool,
    ) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let tab = self.panes.get_mut(pane).and_then(|p| p.active_tab_mut());
        (tab.is_some_and(|tab| run(tab, tab_size)), Vec::new())
    }

    fn scroll_horizontal(&mut self, pane: usize, delta_columns: isize) -> (bool, Vec<Effect>) {
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };

        if delta_columns == 0 {
            return (false, Vec::new());
        }

        tab.viewport.follow_cursor = false;
        let prev = tab.viewport.horiz_offset;
        let rows = tab.screen_rows(&tab.viewport);
        let max_visible_width = rows
            .iter()
            .filter(|row| row.is_text())
            .map(|row| column_of(&tab.buffer.line(row.line), usize::MAX, self.config.tab_size))
            .max()
            .unwrap_or(0);
        let width = tab.viewport.width.max(1) as u32;
        let max_offset = max_visible_width.saturating_sub(width);

        if delta_columns > 0 {
            tab.viewport.horiz_offset =
                (tab.viewport.horiz_offset + delta_columns as u32).min(max_offset);
        } else {
            tab.viewport.horiz_offset = tab
                .viewport
                .horiz_offset
                .saturating_sub((-delta_columns) as u32);
        }

        (tab.viewport.horiz_offset != prev, Vec::new())
    }

    fn saved(
        &mut self,
        pane: usize,
        path: std::path::PathBuf,
        success: bool,
        revision: Revision,
    ) -> (bool, Vec<Effect>) {
        if !success {
            return (false, Vec::new());
        }
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state
            .tabs
            .iter_mut()
            .find(|t| t.path.as_ref() == Some(&path))
        else {
            return (false, Vec::new());
        };
        tab.on_saved(revision);
        (true, Vec::new())
    }

    fn file_reloaded(&mut self, request: ReloadRequest, content: String) -> (bool, Vec<Effect>) {
        let config = self.config.clone();
        let Some(pane_state) = self.panes.get_mut(request.pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state
            .tabs
            .iter_mut()
            .find(|t| t.path.as_ref() == Some(&request.path))
        else {
            return (false, Vec::new());
        };
        if !tab.accept_reload(&request) {
            let conflicts = matches!(tab.disk_state, DiskState::ConflictExternalModified);
            return (conflicts, Vec::new());
        }
        tab.reload_from_content(&content, &config);
        self.open_paths_version = self.open_paths_version.saturating_add(1);
        (true, Vec::new())
    }

    /// 磁盘上的已经不是手里这份了，存盘之前要问。
    fn reload_failed(&mut self, request: ReloadRequest, is_missing: bool) -> (bool, Vec<Effect>) {
        let tabs = self.panes.iter_mut().flat_map(|pane| &mut pane.tabs);
        let mut tabs = tabs.filter(|tab| tab.path.as_ref() == Some(&request.path));
        let Some(tab) = tabs.find(|tab| tab.is_latest_reload(&request)) else {
            return (false, Vec::new());
        };
        tab.disk_state = match is_missing {
            true => DiskState::MissingOnDisk,
            false => DiskState::ConflictExternalModified,
        };
        (true, Vec::new())
    }

    fn syntax_parsed(&mut self, tab_id: TabId, parsed: ParsedSyntax) -> (bool, Vec<Effect>) {
        let mut tabs = self.panes.iter_mut().flat_map(|pane| &mut pane.tabs);
        let tab = tabs.find(|tab| tab.id == tab_id);
        (tab.is_some_and(|tab| tab.accept_parsed(parsed)), Vec::new())
    }

    /// 正在看的标签页如果语法树落后了，交给后台去解析。
    fn next_parse_jobs(&mut self) -> impl Iterator<Item = Effect> + '_ {
        let tabs = self
            .panes
            .iter_mut()
            .filter_map(|pane| pane.active_tab_mut());
        tabs.filter_map(|tab| {
            let job = tab.next_parse_job()?;
            Some(Effect::ParseSyntax {
                tab_id: tab.id,
                job,
            })
        })
    }

    fn file_externally_modified(&mut self, path: std::path::PathBuf) -> (bool, Vec<Effect>) {
        let mut changed = false;
        let mut effects = Vec::new();
        for (pane, pane_state) in self.panes.iter_mut().enumerate() {
            for tab in &mut pane_state.tabs {
                let Some(tab_path) = tab.path.as_ref() else {
                    continue;
                };
                if !paths_equivalent(tab_path.as_path(), path.as_path()) {
                    continue;
                }
                if !tab.dirty {
                    if let Some(request) = tab.issue_reload_request(pane, ReloadCause::ExternalSync)
                    {
                        effects.push(Effect::ReloadFile(request));
                    }
                } else {
                    tab.disk_state = DiskState::ConflictExternalModified;
                }
                changed = true;
            }
        }
        (changed, effects)
    }

    fn file_externally_deleted(&mut self, path: std::path::PathBuf) -> (bool, Vec<Effect>) {
        let mut changed = false;
        for pane_state in &mut self.panes {
            for tab in &mut pane_state.tabs {
                if tab
                    .path
                    .as_ref()
                    .is_some_and(|tab_path| paths_equivalent(tab_path.as_path(), path.as_path()))
                {
                    tab.disk_state = DiskState::MissingOnDisk;
                    changed = true;
                }
            }
        }
        (changed, Vec::new())
    }
}

fn paths_equivalent(left: &std::path::Path, right: &std::path::Path) -> bool {
    if left == right {
        return true;
    }

    let left = left.canonicalize();
    let right = right.canonicalize();
    match (left, right) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/reducer.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/move_tab.rs"]
mod move_tab_tests;
