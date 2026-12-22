use crate::core::Command;
use crate::kernel::Effect;
use crate::models::{cursor_set, Granularity, SecondaryCursor, Selection};

use super::action::EditorAction;
use super::state::{
    DiskState, EditorPaneState, EditorState, EditorTabState, ReloadCause, ReloadRequest,
    SearchBarMode, SearchBarState, TabId,
};
use super::viewport;
use super::ParsedSyntax;

#[derive(Clone, Copy, Debug)]
struct SecondaryCursorSnapshot {
    cursor_char: usize,
    selection: Option<(usize, usize)>,
    goal_col: Option<usize>,
}

fn snapshot_secondary_cursors(tab: &EditorTabState) -> Vec<SecondaryCursorSnapshot> {
    tab.secondary_cursors
        .iter()
        .map(|c| {
            let cursor_char = tab.buffer.pos_to_char(c.pos);
            let selection = c.selection.as_ref().filter(|s| !s.is_empty()).map(|s| {
                (
                    tab.buffer.pos_to_char(s.anchor()),
                    tab.buffer.pos_to_char(s.cursor()),
                )
            });
            SecondaryCursorSnapshot {
                cursor_char,
                selection,
                goal_col: c.goal_col,
            }
        })
        .collect()
}

fn apply_secondary_cursors_after_edit(
    tab: &mut EditorTabState,
    snapshots: Vec<SecondaryCursorSnapshot>,
    start_char: usize,
    end_char: usize,
    inserted_len: usize,
) -> Vec<(usize, usize)> {
    let mut secondaries: Vec<SecondaryCursor> = Vec::with_capacity(snapshots.len());

    for snapshot in snapshots {
        let new_cursor_char = cursor_set::adjust_char_offset_after_edit(
            snapshot.cursor_char,
            start_char,
            end_char,
            inserted_len,
        );

        let new_selection = snapshot
            .selection
            .map(|(anchor_char, cursor_char)| {
                let anchor_char = cursor_set::adjust_char_offset_after_edit(
                    anchor_char,
                    start_char,
                    end_char,
                    inserted_len,
                );
                let cursor_char = cursor_set::adjust_char_offset_after_edit(
                    cursor_char,
                    start_char,
                    end_char,
                    inserted_len,
                );
                (anchor_char, cursor_char)
            })
            .and_then(|(anchor_char, cursor_char)| {
                if anchor_char == cursor_char {
                    return None;
                }
                let anchor = tab.buffer.cursor_pos_from_char_offset(anchor_char);
                let cursor = tab.buffer.cursor_pos_from_char_offset(cursor_char);
                let mut sel = Selection::new(anchor, Granularity::Char);
                sel.update_cursor(cursor, tab.buffer.rope());
                Some(sel)
            });

        let pos = tab.buffer.cursor_pos_from_char_offset(new_cursor_char);
        secondaries.push(SecondaryCursor {
            pos,
            selection: new_selection,
            goal_col: snapshot.goal_col,
        });
    }

    tab.secondary_cursors = secondaries;
    tab.merge_cursors();

    cursor_set::secondary_cursor_positions(&tab.secondary_cursors)
}

impl EditorState {
    pub fn dispatch_action(&mut self, action: EditorAction) -> (bool, Vec<Effect>) {
        let (changed, mut effects) = match action {
            EditorAction::OpenFile {
                pane,
                path,
                content,
            } => self.open_file(pane, path, content),
            EditorAction::GotoByteOffset { pane, byte_offset } => {
                self.goto_byte_offset(pane, byte_offset)
            }
            EditorAction::SetActiveTab { pane, index } => self.set_active_tab(pane, index),
            EditorAction::SetViewportSize {
                pane,
                width,
                height,
            } => self.set_viewport_size(pane, width, height),
            EditorAction::InsertText { pane, text } => self.insert_text(pane, &text),
            EditorAction::ApplyTextEditToTab {
                pane,
                tab_index,
                start_byte,
                end_byte,
                text,
            } => self.apply_text_edit_to_tab(pane, tab_index, start_byte, end_byte, &text),
            EditorAction::ReplaceRangeChars {
                pane,
                start_char,
                end_char,
                text,
            } => self.replace_range_chars(pane, start_char, end_char, &text),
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
            EditorAction::ScrollHorizontal {
                pane,
                delta_columns,
            } => self.scroll_horizontal(pane, delta_columns),
            EditorAction::SearchBarInput { pane, text } => self.search_bar_input(pane, &text),
            EditorAction::Saved {
                pane,
                path,
                success,
                head,
            } => self.saved(pane, path, success, head),
            EditorAction::CloseTabs { pane, tab_ids } => self.close_tabs(pane, &tab_ids),
            EditorAction::MoveTab {
                pane,
                tab_id,
                to_index,
            } => self.move_tab(pane, tab_id, to_index),
            EditorAction::FileReloaded { content, request } => self.file_reloaded(request, content),
            EditorAction::SyntaxParsed { tab_id, parsed } => self.syntax_parsed(tab_id, parsed),
            EditorAction::FileExternallyModified { path } => self.file_externally_modified(path),
            EditorAction::FileExternallyDeleted { path } => self.file_externally_deleted(path),
        };

        effects.extend(self.next_parse_jobs());
        (changed | self.refresh_searches(), effects)
    }

    pub fn apply_command(&mut self, pane: usize, command: Command) -> (bool, Vec<Effect>) {
        let (changed, mut effects) = match command {
            Command::NextTab => self.next_tab(pane),
            Command::PrevTab => self.prev_tab(pane),
            Command::Find => self.toggle_search_bar(pane),
            Command::Replace => self.show_search_bar(pane, SearchBarMode::Replace),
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
            cmd => self.forward_to_active_tab(pane, cmd),
        };

        effects.extend(self.next_parse_jobs());
        (changed | self.refresh_searches(), effects)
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
            viewport::clamp_and_follow(&mut active.viewport, &active.buffer, tab_size);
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
            let prev_offset = tab.viewport.line_offset;
            let prev_h = tab.viewport.horiz_offset;
            viewport::clamp_and_follow(&mut tab.viewport, &tab.buffer, tab_size);
            changed |=
                tab.viewport.line_offset != prev_offset || tab.viewport.horiz_offset != prev_h;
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
        let changed = tab.insert_text(text, tab_size);
        (changed, Vec::new())
    }

    fn apply_text_edit_to_tab(
        &mut self,
        pane: usize,
        tab_index: usize,
        start_byte: usize,
        end_byte: usize,
        text: &str,
    ) -> (bool, Vec<Effect>) {
        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.tabs.get_mut(tab_index) else {
            return (false, Vec::new());
        };
        Self::apply_text_edit_to_tab_state(tab_size, tab, start_byte, end_byte, text)
    }

    fn apply_text_edit_to_tab_state(
        tab_size: u8,
        tab: &mut super::state::EditorTabState,
        start_byte: usize,
        end_byte: usize,
        text: &str,
    ) -> (bool, Vec<Effect>) {
        if text.is_empty() && start_byte == end_byte {
            return (false, Vec::new());
        }

        let is_multi_cursor = tab.is_multi_cursor();
        let extra_before =
            is_multi_cursor.then(|| cursor_set::secondary_cursor_positions(&tab.secondary_cursors));
        let secondary_before = if is_multi_cursor {
            snapshot_secondary_cursors(tab)
        } else {
            Vec::new()
        };

        let rope = tab.buffer.rope();
        let len_bytes = rope.len_bytes();
        let start_byte = start_byte.min(len_bytes);
        let end_byte = end_byte.min(len_bytes);
        let mut start_char = rope.byte_to_char(start_byte);
        let mut end_char = rope.byte_to_char(end_byte);
        if start_char > end_char {
            std::mem::swap(&mut start_char, &mut end_char);
        }

        let parent = tab.history.head();
        let mut op = tab
            .buffer
            .replace_range_op_adjust_cursor(start_char, end_char, text, parent);

        if is_multi_cursor {
            let inserted_len = text.chars().count();
            let extra_after = apply_secondary_cursors_after_edit(
                tab,
                secondary_before,
                start_char,
                end_char,
                inserted_len,
            );
            op.extra_cursors_before = extra_before;
            op.extra_cursors_after = Some(extra_after);
            op.cursor_after = tab.buffer.cursor();
        }

        tab.apply_edit_op(op, tab_size);
        (true, Vec::new())
    }

    fn replace_range_chars(
        &mut self,
        pane: usize,
        start_char: usize,
        end_char: usize,
        text: &str,
    ) -> (bool, Vec<Effect>) {
        if text.is_empty() && start_char == end_char {
            return (false, Vec::new());
        }

        let tab_size = self.config.tab_size;
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };

        let is_multi_cursor = tab.is_multi_cursor();
        let extra_before =
            is_multi_cursor.then(|| cursor_set::secondary_cursor_positions(&tab.secondary_cursors));
        let secondary_before = if is_multi_cursor {
            snapshot_secondary_cursors(tab)
        } else {
            Vec::new()
        };

        let len_chars = tab.buffer.len_chars();
        let mut start_char = start_char.min(len_chars);
        let mut end_char = end_char.min(len_chars);
        if start_char > end_char {
            std::mem::swap(&mut start_char, &mut end_char);
        }

        let parent = tab.history.head();
        let mut op = tab
            .buffer
            .replace_range_op_adjust_cursor(start_char, end_char, text, parent);

        if is_multi_cursor {
            let inserted_len = text.chars().count();
            let extra_after = apply_secondary_cursors_after_edit(
                tab,
                secondary_before,
                start_char,
                end_char,
                inserted_len,
            );
            op.extra_cursors_before = extra_before;
            op.extra_cursors_after = Some(extra_after);
            op.cursor_after = tab.buffer.cursor();
        }

        tab.apply_edit_op(op, tab_size);
        if !is_multi_cursor {
            tab.buffer.clear_selection();
        }
        (true, Vec::new())
    }

    fn place_cursor(
        &mut self,
        pane: usize,
        row: usize,
        col: usize,
        granularity: crate::models::Granularity,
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
        let Some(pane_state) = self.panes.get_mut(pane) else {
            return (false, Vec::new());
        };
        let Some(tab) = pane_state.active_tab_mut() else {
            return (false, Vec::new());
        };

        if delta_lines == 0 {
            return (false, Vec::new());
        }

        tab.viewport.follow_cursor = false;
        let prev = tab.viewport.line_offset;
        let total_lines = tab.buffer.len_lines();
        let max_offset = total_lines.saturating_sub(1);

        if delta_lines > 0 {
            tab.viewport.line_offset =
                (tab.viewport.line_offset + delta_lines as usize).min(max_offset);
        } else {
            tab.viewport.line_offset = tab
                .viewport
                .line_offset
                .saturating_sub((-delta_lines) as usize);
        }

        (tab.viewport.line_offset != prev, Vec::new())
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
        let visible_lines =
            tab.visible_lines_in_viewport(tab.viewport.line_offset, tab.viewport.height.max(1));
        let max_visible_width = visible_lines
            .iter()
            .map(|&row| viewport::line_display_width(&tab.buffer, row, self.config.tab_size))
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
        head: crate::models::OpId,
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
        // 把「写盘那一刻的 HEAD」记为已保存基线，再据此重算 dirty：
        // 当前 HEAD == 写盘 HEAD 时为干净；若期间有真实新编辑则 HEAD 不同、
        // 仍为脏。这样 undo/redo 来回（只 bump 计数器、内容不变）不会再卡住脏标记。
        tab.on_saved_at(head);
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
        if !tab.can_apply_reload(&request) {
            return (false, Vec::new());
        }
        tab.reload_from_content(&content, &config);
        self.open_paths_version = self.open_paths_version.saturating_add(1);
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
