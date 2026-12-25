use crate::core::edit::Motion;
use crate::core::{perf, Command};
use crate::kernel::completion::{rules_for, CodeContext};
use crate::kernel::editor::DiskState;
use crate::kernel::lsp_status::{LspProgressUpdate, LspServerPhase};
use crate::kernel::services::ports::{LspClientKey, LspCompletionTriggerContext};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::state::{EditorTarget, InputDialogState, Notice, PendingAction};
use super::{Action, AppState, EditorAction, Effect, FocusTarget, InputDialogKind, OverlayKind};

mod command_line;
mod completion;
mod confirm_dialog;
mod context_menu;
mod editor_command;
mod ex;
mod explorer;
mod explorer_command;
mod input_dialog;
pub(crate) mod intel;
mod lsp_command;
mod lsp_waiting;
mod navigation;
mod notes;
mod overlay;
mod unsaved;
mod util;
mod vim;

pub use ex::{SubstituteAnswer, Substituting};
use intel::completion::should_close_completion_on_editor_action;
pub use intel::completion_rank::CompletionRanker;
use intel::signature_help::is_in_call;
use util::update;

/// 临时提示在状态栏上停留多久。
const NOTICE_DURATION: Duration = Duration::from_secs(5);

/// 一次派发的结果：要执行的副作用，以及状态有没有变。
pub struct DispatchResult {
    pub effects: Vec<Effect>,
    pub state_changed: bool,
}

impl DispatchResult {
    /// 没有副作用，只说明状态有没有变。
    fn changed(state_changed: bool) -> Self {
        Self {
            effects: Vec::new(),
            state_changed,
        }
    }
}

impl From<Effect> for DispatchResult {
    fn from(effect: Effect) -> Self {
        Some(effect).into()
    }
}

impl From<Option<Effect>> for DispatchResult {
    fn from(effect: Option<Effect>) -> Self {
        Self {
            effects: Vec::from_iter(effect),
            state_changed: false,
        }
    }
}

impl From<(bool, Vec<Effect>)> for DispatchResult {
    fn from((state_changed, effects): (bool, Vec<Effect>)) -> Self {
        Self {
            effects,
            state_changed,
        }
    }
}

fn perf_action_label(action: &Action) -> &'static str {
    match action {
        Action::RunCommand(_) => "kernel.action.run_command",
        Action::Editor(_) => "kernel.action.editor",
        Action::LspCompletion { .. } => "kernel.action.lsp_completion",
        Action::LspCompletionResolved { .. } => "kernel.action.lsp_completion_resolved",
        Action::LspInlayHints { .. } => "kernel.action.lsp_inlay_hints",
        Action::LspFoldingRanges { .. } => "kernel.action.lsp_folding_ranges",
        Action::LspDiagnostics { .. } => "kernel.action.lsp_diagnostics",
        Action::LspHoverClear => "kernel.action.lsp_hover_clear",
        Action::LspHover { .. } => "kernel.action.lsp_hover",
        Action::LspHoverCard { .. } => "kernel.action.lsp_hover_card",
        Action::LspHoverTypes { .. } => "kernel.action.lsp_hover_types",
        Action::LspHoverUsages { .. } => "kernel.action.lsp_hover_usages",
        Action::LspHoverFollow { .. } => "kernel.action.lsp_hover_follow",
        Action::LspHoverBack { .. } => "kernel.action.lsp_hover_back",
        Action::LspDefinition { .. } => "kernel.action.lsp_definition",
        Action::LspReferences { .. } => "kernel.action.lsp_references",
        Action::LspCodeActions { .. } => "kernel.action.lsp_code_actions",
        Action::LspSymbols { .. } => "kernel.action.lsp_symbols",
        Action::LspWorkspaceSymbols { .. } => "kernel.action.lsp_workspace_symbols",
        Action::LspSignatureHelp { .. } => "kernel.action.lsp_signature_help",
        Action::LspAnswerOutdated { .. } => "kernel.action.lsp_answer_outdated",
        Action::LspApplyWorkspaceEdit { .. } => "kernel.action.lsp_apply_workspace_edit",
        Action::LspServerCapabilities { .. } => "kernel.action.lsp_server_capabilities",
        Action::LspNotReadyToAnswer { .. } => "kernel.action.lsp_not_ready_to_answer",
        Action::LspLoading { .. } => "kernel.action.lsp_loading",
        Action::LspServerPhase { .. } => "kernel.action.lsp_server_phase",
        Action::LspProgress { .. } => "kernel.action.lsp_progress",
        Action::SearchMessage(_) => "kernel.action.search_message",
        Action::DirLoaded { .. } => "kernel.action.dir_loaded",
        Action::DirLoadError { .. } => "kernel.action.dir_load_error",
        _ => "kernel.action.other",
    }
}

fn perf_command_label(command: &Command) -> &'static str {
    match *command {
        Command::InsertChar(_) => "kernel.command.insert_char",
        Command::DELETE_BACKWARD => "kernel.command.delete_backward",
        Command::DELETE_FORWARD => "kernel.command.delete_forward",
        Command::DELETE_SELECTION => "kernel.command.delete_selection",
        Command::Move(Motion::Left, 1) => "kernel.command.cursor_left",
        Command::Move(Motion::Right, 1) => "kernel.command.cursor_right",
        Command::Move(Motion::Up, 1) => "kernel.command.cursor_up",
        Command::Move(Motion::Down, 1) => "kernel.command.cursor_down",
        Command::LspCompletion => "kernel.command.lsp_completion",
        Command::LspInlayHints => "kernel.command.lsp_inlay_hints",
        Command::LspFoldingRange => "kernel.command.lsp_folding_range",
        Command::LspHover => "kernel.command.lsp_hover",
        Command::LspSignatureHelp => "kernel.command.lsp_signature_help",
        Command::EditorSearchBarBackspace => "kernel.command.editor_search_backspace",
        Command::Find => "kernel.command.find",
        Command::FindNext => "kernel.command.find_next",
        Command::FindPrev => "kernel.command.find_prev",
        Command::Save => "kernel.command.save",
        Command::OpenFile => "kernel.command.open_file",
        Command::CloseTab => "kernel.command.close_tab",
        Command::FocusEditor => "kernel.command.focus_editor",
        Command::FocusExplorer => "kernel.command.focus_explorer",
        Command::FocusSearch => "kernel.command.focus_search",
        Command::OpenDiagnostics => "kernel.command.open_diagnostics",
        Command::NextProblem => "kernel.command.next_problem",
        Command::PrevProblem => "kernel.command.prev_problem",
        Command::NextChange => "kernel.command.next_change",
        Command::PrevChange => "kernel.command.prev_change",
        Command::CloseOverlay => "kernel.command.close_overlay",
        Command::Escape => "kernel.command.escape",
        _ => "kernel.command.other",
    }
}

pub struct Store {
    state: AppState,
    completion_ranker: CompletionRanker,
}

impl Store {
    pub fn new(state: AppState) -> Self {
        Self {
            state,
            completion_ranker: CompletionRanker::default(),
        }
    }

    /// 用上次保存的补全排序记录。
    pub fn with_completion_ranker(mut self, ranker: CompletionRanker) -> Self {
        self.completion_ranker = ranker;
        self
    }

    /// 打开居中浮层并聚焦它，返回是否发生变化。所有 LSP 列表 / 诊断 / 搜索结果
    /// 都经此入口呈现，替代旧的常驻底部面板。
    fn open_overlay(&mut self, kind: OverlayKind) -> bool {
        let mut changed = self.state.ui.overlay.open(kind);
        if self.state.ui.focus != FocusTarget::Overlay {
            self.state.ui.focus = FocusTarget::Overlay;
            changed = true;
        }
        changed
    }

    fn open_file(&mut self, path: PathBuf, content: String) -> DispatchResult {
        let mut result: DispatchResult = self
            .state
            .editor
            .dispatch_action(EditorAction::OpenFile {
                path: path.clone(),
                content,
            })
            .into();

        let waiting = &mut self.state.ui.pending_editor_nav;
        if let Some(nav) = waiting.take_if(|nav| nav.path == path) {
            let (changed, effects) = self.goto(&path, nav.target);
            result.state_changed |= changed;
            result.effects.extend(effects);
        }

        self.show_known_problems(&path);
        self.schedule_lsp_requests_for_opened_file(&path, &mut result.effects);
        result
    }

    /// 关闭浮层，焦点回到编辑区。
    fn close_overlay(&mut self) -> bool {
        let mut changed = self.state.ui.overlay.close();
        if self.state.ui.focus == FocusTarget::Overlay {
            self.state.ui.focus = FocusTarget::Editor;
            changed = true;
        }
        changed
    }

    /// 记下这次补全请求；结果回来时据此判断是否还适用。
    fn request_completion(
        &mut self,
        target: lsp_command::LspTarget,
        trigger: LspCompletionTriggerContext,
    ) -> Effect {
        self.state.ui.completion.pending_request = Some(target.popup_request());
        Effect::LspCompletionRequest {
            path: target.path,
            position: target.position,
            trigger,
        }
    }

    /// 弹出输入框；已经有一个时不动它。
    fn open_input_dialog(
        &mut self,
        title: &str,
        value: String,
        kind: InputDialogKind,
    ) -> DispatchResult {
        let dialog = &mut self.state.ui.input_dialog;
        if dialog.visible {
            return DispatchResult::changed(false);
        }
        *dialog = InputDialogState {
            visible: true,
            title: title.to_string(),
            cursor: value.len(),
            value,
            error: None,
            kind: Some(kind),
        };
        DispatchResult::changed(true)
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn completion_ranker(&self) -> &CompletionRanker {
        &self.completion_ranker
    }

    pub fn completion_ranker_is_dirty(&self) -> bool {
        self.completion_ranker.is_dirty()
    }

    pub fn clear_completion_ranker_dirty(&mut self) {
        self.completion_ranker.clear_dirty();
    }

    /// 看历史提交时什么都不能改，返回给用户看的说明。
    fn why_read_only(&self) -> Option<String> {
        let commit = &self.state.viewing.as_ref()?.commit;
        Some(format!("Read-only: this is commit {}", commit.short))
    }

    /// 在状态栏说明某件事为什么没办成。
    fn show_notice(&mut self, text: String) -> DispatchResult {
        self.set_notice(text, true)
    }

    fn set_notice(&mut self, text: String, is_error: bool) -> DispatchResult {
        self.state.ui.notice = Some(Notice {
            text,
            is_error,
            shown_at: Instant::now(),
        });
        DispatchResult::changed(true)
    }

    /// 收起显示够久的临时提示；有变化时返回 `true`。
    pub fn tick(&mut self) -> bool {
        let is_expired = |shown_at: Instant| shown_at.elapsed() >= NOTICE_DURATION;
        let notice = &mut self.state.ui.notice;
        let mut changed = notice.take_if(|n| is_expired(n.shown_at)).is_some();
        for tab in &mut self.state.editor.pane.tabs {
            if matches!(tab.disk_state, DiskState::ReloadedFromDisk { at } if is_expired(at)) {
                tab.disk_state = DiskState::InSync;
                changed = true;
            }
        }
        changed
    }

    fn command_closes_completion(&self, cmd: &Command) -> bool {
        if !self.state.ui.completion.is_active() {
            return false;
        }
        match *cmd {
            Command::InsertChar(ch) => self.state.active_tab().is_none_or(|tab| {
                rules_for(tab.language()).closes_on(ch, &CodeContext::at_cursor(tab))
            }),
            Command::DELETE_BACKWARD
            | Command::DELETE_FORWARD
            | Command::DELETE_SELECTION
            | Command::LspCompletion
            | Command::LspInlayHints
            | Command::LspFoldingRange => false,
            _ => true,
        }
    }

    /// 光标离开参数列表后收起签名提示。
    fn reconcile_signature_help_visibility(&mut self) -> bool {
        if !self.state.ui.signature_help.is_active() {
            return false;
        }
        let tab = self.state.active_tab();
        let keep_open = tab.is_some_and(|tab| is_in_call(&CodeContext::at_cursor(tab)));
        !keep_open && self.state.ui.signature_help.close()
    }

    /// 在资源管理器里选中正在编辑的文件，前提是它所在的目录已经展开。
    fn select_active_file_in_explorer(&mut self) -> bool {
        let path = self.state.active_tab().and_then(|tab| tab.path.as_deref());
        let id = path.and_then(|path| self.state.explorer.node_id_for_path(path));
        let explorer = &mut self.state.explorer;
        let Some(id) = id else {
            return false;
        };
        if explorer.selected() == Some(id) {
            return false;
        }
        let row = explorer.rows.iter().position(|row| row.id == id);
        row.is_some_and(|row| explorer.select_row(row))
    }

    pub fn dispatch(&mut self, action: Action) -> DispatchResult {
        let _action_scope = perf::scope(perf_action_label(&action));
        let active_before = self.state.active_tab().map(|tab| tab.id);
        let mut result = self.reduce(action);
        if self.state.active_tab().map(|tab| tab.id) != active_before {
            result.state_changed |= self.select_active_file_in_explorer();
        }
        // 命令都已经拦过了，这里保证不管从哪里来的，都写不进磁盘。
        if let Some(reason) = self.why_read_only() {
            let count = result.effects.len();
            result.effects.retain(|effect| !effect.writes_files());
            if result.effects.len() < count {
                result.state_changed |= self.show_notice(reason).state_changed;
            }
        }
        // 焦点去了别处，浮层就收起来，免得盖住正在用的地方。
        if self.state.ui.focus != FocusTarget::Overlay {
            result.state_changed |= self.state.ui.overlay.close();
        }
        result
    }

    fn reduce(&mut self, action: Action) -> DispatchResult {
        match action {
            Action::RunCommand(cmd) => {
                let _command_scope = perf::scope(perf_command_label(&cmd));
                self.state.editor.vim.failed = false;
                let completion_changed =
                    self.command_closes_completion(&cmd) && self.state.ui.completion.close();
                let mut result = self.dispatch_command(cmd);
                result.state_changed |= completion_changed;
                result
            }
            Action::Editor(action) => self.dispatch_editor_action(action),
            Action::OpenPath(path) => Effect::LoadFile(path).into(),
            Action::SaveAsIs(tab_id) => self.save_as_is(tab_id),
            Action::EditorConfigUpdated { config } => {
                DispatchResult::changed(update(&mut self.state.editor.config, config))
            }
            action @ (Action::InputDialogAppend(_)
            | Action::InputDialogBackspace
            | Action::InputDialogCursorLeft
            | Action::InputDialogCursorRight
            | Action::InputDialogAccept
            | Action::InputDialogCancel) => self.reduce_input_dialog_action(action),
            Action::SidebarSetWidth { width } => {
                let width = Some(width.max(1));
                DispatchResult::changed(update(&mut self.state.ui.sidebar_width, width))
            }
            action @ (Action::ContextMenuOpen { .. }
            | Action::ContextMenuClose
            | Action::ContextMenuMoveSelection { .. }
            | Action::ContextMenuSetSelected { .. }
            | Action::ContextMenuConfirm) => self.reduce_context_menu_action(action),
            action @ (Action::ExplorerSetViewHeight { .. }
            | Action::ExplorerScroll { .. }
            | Action::ExplorerClickRow { .. }
            | Action::ExplorerMovePath { .. }
            | Action::DirLoaded { .. }
            | Action::DirLoadError { .. }
            | Action::ExplorerPathCreated { .. }
            | Action::ExplorerPathDeleted { .. }
            | Action::ExplorerPathRenamed { .. }) => self.reduce_explorer_action(action),
            Action::OverlayInput(text) => self.edit_overlay_query(|query| query.push_str(&text)),
            Action::RecentFiles(files) => {
                self.state.file_finder.set_recent(files);
                DispatchResult::changed(true)
            }
            Action::FilesListed(files) => {
                self.state.file_finder.set_files(files);
                DispatchResult::changed(true)
            }
            Action::JumpToLine(line) => self.jump_to_line(line, None),
            Action::OpenAt { path, line } => {
                let column = None;
                self.jump_to(path, Some(EditorTarget::Line { line, column }))
            }
            Action::SearchMessage(msg) => {
                self.state.search.apply_message(msg);
                DispatchResult::changed(true)
            }
            Action::ListClickRow { kind, row } => {
                DispatchResult::changed(self.state.overlay_list_mut(kind).click_row(row))
            }
            Action::ListSetViewHeight { kind, height } => {
                DispatchResult::changed(self.state.overlay_list_mut(kind).set_view_height(height))
            }
            Action::LspApplyWorkspaceEdit { .. } if self.state.viewing.is_some() => {
                DispatchResult::changed(false)
            }
            action @ (Action::LspDiagnostics { .. }
            | Action::HoverProblemsAt { .. }
            | Action::LspHoverClear
            | Action::LspHover { .. }
            | Action::LspHoverCard { .. }
            | Action::LspHoverTypes { .. }
            | Action::LspHoverUsages { .. }
            | Action::LspHoverFollow { .. }
            | Action::LspHoverBack { .. }
            | Action::LspDefinition { .. }
            | Action::LspReferences { .. }
            | Action::LspCodeActions { .. }
            | Action::LspSymbols { .. }
            | Action::LspWorkspaceSymbols { .. }
            | Action::LspServerCapabilities { .. }
            | Action::LspInlayHints { .. }
            | Action::LspFoldingRanges { .. }
            | Action::LspCompletion { .. }
            | Action::LspCompletionResolved { .. }
            | Action::LspSignatureHelp { .. }
            | Action::LspAnswerOutdated { .. }
            | Action::LspNotReadyToAnswer { .. }
            | Action::LspApplyWorkspaceEdit { .. }) => self.reduce_lsp_action(action),
            Action::SetOutlineVisible(visible) => {
                DispatchResult::changed(update(&mut self.state.ui.outline_visible, visible))
            }
            Action::LspServerPhase {
                name,
                server,
                root,
                phase,
            } => {
                if matches!(phase, LspServerPhase::Stopped | LspServerPhase::NotFound) {
                    let root = root.clone();
                    self.stop_waiting(&LspClientKey { server, root });
                }
                let status = self.state.lsp.server_status_mut(server, root);
                status.name = name;
                DispatchResult::changed(status.set_phase(phase))
            }
            Action::LspLoading {
                server,
                root,
                is_loading,
            } => {
                let status = self.state.lsp.server_status_mut(server, root.clone());
                status.is_loading = is_loading;
                self.ask_waiting(&LspClientKey { server, root })
            }
            Action::LspProgress {
                server,
                root,
                token,
                update,
            } => {
                // 每一步做完或者开始，都可能已经答得上来了，不必等到全部加载完。
                let is_step = !matches!(update, LspProgressUpdate::Report { .. });
                let status = self.state.lsp.server_status_mut(server, root.clone());
                let changed = status.update_task(token, update);
                let mut result = match is_step {
                    true => self.ask_waiting(&LspClientKey { server, root }),
                    false => DispatchResult::changed(false),
                };
                result.state_changed |= changed;
                result
            }
            Action::Note(action) => self.reduce_note_action(action),
            action @ (Action::CompletionClose
            | Action::CompletionMoveSelection { .. }
            | Action::CompletionConfirm) => self.reduce_completion_action(action),
            Action::ExplorerDirChanged { path } => {
                let (state_changed, effects) = self.state.explorer.request_dir_reload(path);
                DispatchResult {
                    effects,
                    state_changed,
                }
            }
            Action::CommandLineAppend(ch) => self.edit_command_line(|line| {
                line.insert(ch);
                true
            }),
            Action::CommandLineChoose(index) => {
                self.state.ui.command_line.selected = Some(index);
                self.run_command_line()
            }
            Action::FolderListed { typed, entries } => {
                let line = &mut self.state.ui.command_line;
                DispatchResult::changed(line.set_folder(typed, entries))
            }
            Action::CloseTab { index } => {
                let tab = self.state.editor.pane.tabs.get(index);
                self.close_tabs(tab.map(|tab| tab.id).into_iter().collect())
            }
            Action::ShowConfirmDialog(dialog) => {
                self.state.ui.confirm_dialog = Some(dialog);
                DispatchResult::changed(true)
            }
            Action::ConfirmDialogChoose(index) => self.answer_confirm_dialog(Some(index)),
            Action::ConfirmDialogCancel => self.answer_confirm_dialog(None),
            Action::SaveRefused(path) => self.refuse_save(&path),
            Action::ShowNotice(text) => self.show_notice(text),
            Action::ShowInfo(text) => self.set_notice(text, false),
        }
    }

    fn dispatch_editor_action(&mut self, action: EditorAction) -> DispatchResult {
        if let Some(reason) = self.why_read_only().filter(|_| action.changes_text()) {
            return self.fail(reason);
        }
        let active = self.state.active_tab().and_then(|tab| tab.path.as_deref());
        let completion_closed = should_close_completion_on_editor_action(&action, active)
            && self.state.ui.completion.close();
        let saved = match &action {
            EditorAction::Saved { path, success, .. } => Some((path.clone(), *success)),
            _ => None,
        };

        let mut result = match action {
            EditorAction::OpenFile { path, content } => self.open_file(path, content),
            other => self.state.editor.dispatch_action(other).into(),
        };
        result.state_changed |= completion_closed;

        result.state_changed |= self.reconcile_signature_help_visibility();
        if let Some((path, success)) = saved {
            let next = self.finish_save(&path, success);
            result.effects.extend(next.effects);
            result.state_changed |= next.state_changed;
        }
        result
    }

    /// 从最上层开始，一次 Esc 只收起一样东西；都没有就什么也不做。
    fn escape(&mut self) -> DispatchResult {
        if self.close_command_line() || self.close_overlay() {
            return DispatchResult::changed(true);
        }
        if self.state.ui.focus != FocusTarget::Editor {
            self.state.ui.focus = FocusTarget::Editor;
            return DispatchResult::changed(true);
        }

        let search_bar_visible = self.state.editor.pane.search_bar.visible;
        if self.state.editor.config.vim_mode && !search_bar_visible {
            return self.escape_vim();
        }
        let command = match self.state.active_tab() {
            _ if search_bar_visible => Command::EditorSearchBarClose,
            Some(tab) if tab.is_multi_cursor() => Command::RemoveSecondaryCursors,
            Some(tab) if tab.buffer.selection().is_some() => Command::ClearSelection,
            Some(tab) if tab.changes().is_some_and(|c| c.has_open()) => Command::CloseChanges,
            _ => return DispatchResult::changed(false),
        };
        self.state.editor.apply_command(command).into()
    }

    fn dispatch_command(&mut self, command: Command) -> DispatchResult {
        if let Some(reason) = self.why_read_only().filter(|_| command.changes_files()) {
            return self.fail(reason);
        }
        match command {
            Command::Escape => self.escape(),
            Command::Quit => self.leave(PendingAction::Quit),
            Command::HardReload => self.leave(PendingAction::Restart),
            Command::CloseTab => {
                let tab = self.state.active_tab().map(|tab| tab.id);
                self.close_tabs(tab.into_iter().collect())
            }
            Command::Save => {
                let tab = self.state.active_tab().map(|tab| tab.id);
                self.save_tabs(tab.into_iter().collect(), Vec::new(), None)
            }
            Command::ReloadSettings => Effect::ReloadSettings.into(),
            Command::OpenSettings => Effect::OpenSettings.into(),
            Command::ReviewChanges => {
                // 去看改动了，别再从底下跳走。
                self.state.lsp.waiting = None;
                Effect::ReviewChanges.into()
            }
            Command::ReloadFromDisk => self.reload_active_tab(),
            Command::ToggleSidebar => {
                self.state.ui.sidebar_visible = !self.state.ui.sidebar_visible;
                if !self.state.ui.sidebar_visible && self.state.ui.focus == FocusTarget::Explorer {
                    self.state.ui.focus = FocusTarget::Editor;
                }
                DispatchResult::changed(true)
            }
            Command::ToggleOutline => {
                self.state.ui.outline_visible = !self.state.ui.outline_visible;
                DispatchResult::changed(true)
            }
            Command::ToggleMinimap => {
                let config = &mut self.state.editor.config;
                config.minimap = !config.minimap;
                DispatchResult::changed(true)
            }
            Command::FocusExplorer => {
                self.state.ui.focus = FocusTarget::Explorer;
                self.state.ui.sidebar_visible = true;
                DispatchResult::changed(true)
            }
            Command::FocusSearch => self.search_workspace(),
            Command::FocusEditor => {
                let mut changed = self.state.ui.focus != FocusTarget::Editor;
                self.state.ui.focus = FocusTarget::Editor;
                changed |= self.state.ui.completion.close();
                changed |= self.reconcile_signature_help_visibility();
                DispatchResult::changed(changed)
            }
            Command::OpenDiagnostics => {
                DispatchResult::changed(self.open_overlay(OverlayKind::Problems))
            }
            Command::NextProblem => self.go_to_problem(true),
            Command::PrevProblem => self.go_to_problem(false),
            Command::NextChange => self.go_to_change(true),
            Command::PrevChange => self.go_to_change(false),
            Command::CloseOverlay => DispatchResult::changed(self.close_overlay()),
            Command::SaveAndQuit => {
                let quit = Some(Box::new(PendingAction::Quit));
                self.save_tabs(self.unsaved_tabs(|_| true), Vec::new(), quit)
            }
            Command::QuitWithoutSaving => self.quit_without_saving(),
            Command::OpenFile => self.find_file(),
            Command::CopyWithLocation => self.copy_with_location(),
            Command::AddNote => self.add_note(),
            Command::ShowNotes => self.show_notes(),
            Command::CopyNotes => self.copy_notes(),
            Command::JumpBack => self.step_jump(true),
            Command::JumpForward => self.step_jump(false),
            Command::GoToLine { line, column } => {
                self.jump_to_line(line.saturating_sub(1), column.map(|c| c.saturating_sub(1)))
            }
            cmd @ (Command::OpenCommandLine
            | Command::CommandLineClose
            | Command::CommandLineBackspace
            | Command::CommandLineMoveUp
            | Command::CommandLineMoveDown
            | Command::CommandLineComplete
            | Command::CommandLineCompletePrevious
            | Command::CommandLineCursorLeft
            | Command::CommandLineCursorRight
            | Command::CommandLineCursorHome
            | Command::CommandLineCursorEnd
            | Command::CommandLineDeleteForward
            | Command::CommandLineDeleteToStart
            | Command::CommandLineConfirm) => self.reduce_command_line(cmd),
            cmd @ (Command::ExplorerUp
            | Command::ExplorerDown
            | Command::ExplorerActivate
            | Command::ExplorerCollapse
            | Command::ExplorerScrollUp
            | Command::ExplorerScrollDown
            | Command::ExplorerNewFile
            | Command::ExplorerNewFolder
            | Command::ExplorerRename
            | Command::ExplorerDelete
            | Command::ExplorerCut
            | Command::ExplorerCopy
            | Command::ExplorerPaste) => self.reduce_explorer_command(cmd),
            cmd @ (Command::OverlayBackspace
            | Command::SearchResultsMoveUp
            | Command::SearchResultsMoveDown
            | Command::SearchResultsScrollUp
            | Command::SearchResultsScrollDown
            | Command::SearchResultsToggleExpand
            | Command::SearchResultsOpenSelected) => self.reduce_search_command(cmd),
            cmd @ (Command::LspHover
            | Command::LspDefinition
            | Command::LspCompletion
            | Command::LspSignatureHelp
            | Command::LspFormat
            | Command::LspFormatSelection
            | Command::LspRename
            | Command::LspReferences
            | Command::LspDocumentSymbols
            | Command::LspWorkspaceSymbols
            | Command::LspInlayHints
            | Command::LspFoldingRange
            | Command::LspCodeAction) => self.reduce_lsp_command(cmd),
            Command::Vim(cmd) => self.reduce_vim(cmd),
            Command::Custom(name) => self.fail(format!("No such command: {name}")),
            cmd if vim::goes_far(&cmd) || self.confirms_search(&cmd) => self.move_far(cmd),
            cmd => match vim::formats(&cmd) {
                Some(edit) => self.format_touched(edit),
                None => self.reduce_editor_command(cmd),
            },
        }
    }

    /// 在 `/` 后面按了回车。
    fn confirms_search(&self, command: &Command) -> bool {
        matches!(command, Command::FindNext | Command::FindPrev)
            && self.state.editor.pane.search_bar.is_prompting()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store_lsp_results.rs"]
mod tests_lsp_results;
