use crate::core::{perf, text_input, Command};
use crate::kernel::editor::DiskState;
use crate::kernel::language::{
    adapter::{adapter_for_tab, SyntaxFacts},
    CompletionNormalizationSnapshot, LanguageId, LanguageRuntimeContext,
};
use crate::kernel::services::ports::lsp::char_at_position;
use crate::kernel::services::ports::{LspCompletionTriggerContext, LspPosition};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::palette;
use super::state::{
    CommandLineState, CompletionRequestContext, EditorTarget, InputDialogState, Notice,
    PendingAction, PendingEditorNavigation,
};
use super::{Action, AppState, EditorAction, Effect, FocusTarget, InputDialogKind, OverlayKind};

mod completion;
mod confirm_dialog;
mod context_menu;
mod editor_command;
mod explorer;
mod explorer_command;
mod input_dialog;
pub(crate) mod intel;
mod lsp_command;
mod search;
mod search_command;
mod unsaved;
mod util;

use intel::completion::{language_runtime_context, should_close_completion_on_editor_action};
pub use intel::completion_rank::CompletionRanker;
use util::find_open_tab;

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
        Action::LspHoverResponse { .. } => "kernel.action.lsp_hover_response",
        Action::LspHoverImplementationPreview { .. } => {
            "kernel.action.lsp_hover_implementation_preview"
        }
        Action::LspHoverDefinitionPreview { .. } => "kernel.action.lsp_hover_definition_preview",
        Action::LspDefinition { .. } => "kernel.action.lsp_definition",
        Action::LspReferences { .. } => "kernel.action.lsp_references",
        Action::LspCodeActions { .. } => "kernel.action.lsp_code_actions",
        Action::LspSymbols { .. } => "kernel.action.lsp_symbols",
        Action::LspSignatureHelp { .. } => "kernel.action.lsp_signature_help",
        Action::LspApplyWorkspaceEdit { .. } => "kernel.action.lsp_apply_workspace_edit",
        Action::LspServerCapabilities { .. } => "kernel.action.lsp_server_capabilities",
        Action::LspServerPhase { .. } => "kernel.action.lsp_server_phase",
        Action::LspProgress { .. } => "kernel.action.lsp_progress",
        Action::SearchMessage(_) => "kernel.action.search_message",
        Action::SearchStarted { .. } => "kernel.action.search_started",
        Action::DirLoaded { .. } => "kernel.action.dir_loaded",
        Action::DirLoadError { .. } => "kernel.action.dir_load_error",
        _ => "kernel.action.other",
    }
}

fn perf_command_label(command: &Command) -> &'static str {
    match command {
        Command::InsertChar(_) => "kernel.command.insert_char",
        Command::DeleteBackward => "kernel.command.delete_backward",
        Command::DeleteForward => "kernel.command.delete_forward",
        Command::DeleteSelection => "kernel.command.delete_selection",
        Command::CursorLeft => "kernel.command.cursor_left",
        Command::CursorRight => "kernel.command.cursor_right",
        Command::CursorUp => "kernel.command.cursor_up",
        Command::CursorDown => "kernel.command.cursor_down",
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

    fn open_file(&mut self, pane: usize, path: PathBuf, content: String) -> DispatchResult {
        let mut result: DispatchResult = self
            .state
            .editor
            .dispatch_action(EditorAction::OpenFile {
                pane,
                path: path.clone(),
                content,
            })
            .into();

        let waiting = &mut self.state.ui.pending_editor_nav;
        if let Some(nav) = waiting.take_if(|nav| nav.pane == pane && nav.path == path) {
            let (changed, effects) = self.goto(pane, &path, nav.target);
            result.state_changed |= changed;
            result.effects.extend(effects);
        }

        self.show_known_problems(&path);
        self.schedule_lsp_requests_for_opened_file(pane, &path, &mut result.effects);
        result
    }

    /// 切到这个文件的某个位置；还没打开就先加载，内容到了再跳。
    fn open_location(&mut self, path: PathBuf, target: EditorTarget) -> DispatchResult {
        let pane = self.state.ui.editor_layout.active_pane;
        let focus_changed = self.state.ui.focus != FocusTarget::Editor;
        self.state.ui.focus = FocusTarget::Editor;

        let Some((pane, index)) = find_open_tab(&self.state.editor, pane, &path) else {
            self.state.ui.pending_editor_nav = Some(PendingEditorNavigation {
                pane,
                path: path.clone(),
                target,
            });
            return DispatchResult {
                effects: vec![Effect::LoadFile(path)],
                state_changed: true,
            };
        };

        let mut result: DispatchResult = self
            .state
            .editor
            .dispatch_action(EditorAction::SetActiveTab { pane, index })
            .into();
        let (changed, effects) = self.goto(pane, &path, target);
        result.state_changed |= changed || focus_changed;
        result.effects.extend(effects);
        result
    }

    /// 把当前标签页（就是 `path`）的光标移到目标处。
    fn goto(&mut self, pane: usize, path: &Path, target: EditorTarget) -> (bool, Vec<Effect>) {
        let byte_offset = match target {
            EditorTarget::ByteOffset(offset) => offset,
            EditorTarget::Lsp { line, column } => {
                let encoding = self.state.lsp_position_encoding(path);
                let position = LspPosition {
                    line,
                    character: column,
                };
                let tab = self.state.editor.pane(pane).and_then(|p| p.active_tab());
                tab.map_or(0, |tab| {
                    let rope = tab.buffer.rope();
                    rope.char_to_byte(char_at_position(rope, position, encoding))
                })
            }
        };
        self.state
            .editor
            .dispatch_action(EditorAction::GotoByteOffset { pane, byte_offset })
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
        syntax: Option<SyntaxFacts>,
    ) -> Effect {
        let normalization = self
            .state
            .active_tab()
            .map(|tab| {
                let syntax =
                    syntax.unwrap_or_else(|| adapter_for_tab(tab).syntax().syntax_facts(tab));
                language_runtime_context(&self.state, tab, syntax).completion_snapshot()
            })
            .unwrap_or_else(|| {
                CompletionNormalizationSnapshot::detached(LanguageId::from_path(&target.path))
            });
        self.state.ui.completion.pending_request = Some(CompletionRequestContext {
            pane: target.pane,
            path: target.path.clone(),
            version: target.version,
            normalization,
        });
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

    fn show_notice(&mut self, text: String) -> DispatchResult {
        self.state.ui.notice = Some(Notice {
            text,
            shown_at: Instant::now(),
        });
        DispatchResult::changed(true)
    }

    /// 收起显示够久的临时提示；有变化时返回 `true`。
    pub fn tick(&mut self) -> bool {
        let is_expired = |shown_at: Instant| shown_at.elapsed() >= NOTICE_DURATION;
        let notice = &mut self.state.ui.notice;
        let mut changed = notice.take_if(|n| is_expired(n.shown_at)).is_some();
        for pane in &mut self.state.editor.panes {
            for tab in &mut pane.tabs {
                if matches!(tab.disk_state, DiskState::ReloadedFromDisk { at } if is_expired(at)) {
                    tab.disk_state = DiskState::InSync;
                    changed = true;
                }
            }
        }
        changed
    }

    fn command_closes_completion(&self, cmd: &Command) -> bool {
        if !self.state.ui.completion.is_active() {
            return false;
        }
        self.state.active_tab().is_none_or(|tab| {
            let adapter = adapter_for_tab(tab);
            let syntax = adapter.syntax().syntax_facts(tab);
            adapter.interaction().should_close_on_command(
                cmd,
                &LanguageRuntimeContext::new(tab.language(), tab, syntax),
            )
        })
    }

    /// 光标离开参数列表后收起签名提示。
    fn reconcile_signature_help_visibility(&mut self) -> bool {
        if !self.state.ui.signature_help.is_active() {
            return false;
        }
        let keep_open = self.state.active_tab().is_some_and(|tab| {
            let adapter = adapter_for_tab(tab);
            let syntax = adapter.syntax().syntax_facts(tab);
            adapter
                .interaction()
                .signature_help_should_keep_open(&LanguageRuntimeContext::new(
                    tab.language(),
                    tab,
                    syntax,
                ))
        });
        !keep_open && self.state.ui.signature_help.close()
    }

    fn active_editor_file_path(&self) -> Option<PathBuf> {
        self.state.active_tab()?.path.clone()
    }

    fn sync_explorer_selection_to_path(&mut self, path: &std::path::Path) -> bool {
        let Some(target_id) = self.state.explorer.node_id_for_path(path) else {
            return false;
        };
        if self.state.explorer.selected() == Some(target_id) {
            return false;
        }

        let Some(row) = self
            .state
            .explorer
            .rows
            .iter()
            .position(|row| row.id == target_id)
        else {
            return false;
        };

        self.state.explorer.select_row(row)
    }

    pub fn dispatch(&mut self, action: Action) -> DispatchResult {
        let _action_scope = perf::scope(perf_action_label(&action));
        match action {
            Action::RunCommand(cmd) => {
                let _command_scope = perf::scope(perf_command_label(&cmd));
                let completion_changed =
                    self.command_closes_completion(&cmd) && self.state.ui.completion.close();
                let mut result = self.dispatch_command(cmd);
                result.state_changed |= completion_changed;
                result
            }
            Action::Editor(editor_action) => {
                let prev_active_file = self.active_editor_file_path();
                let completion_changed = if should_close_completion_on_editor_action(&editor_action)
                {
                    self.state.ui.completion.close()
                } else {
                    false
                };

                let saved = match &editor_action {
                    EditorAction::Saved { path, success, .. } => Some((path.clone(), *success)),
                    _ => None,
                };
                let mut result = match editor_action {
                    EditorAction::OpenFile {
                        pane,
                        path,
                        content,
                    } => self.open_file(pane, path, content),
                    other => self.state.editor.dispatch_action(other).into(),
                };

                result.state_changed |= completion_changed;

                let next_active_file = self.active_editor_file_path();
                if next_active_file != prev_active_file {
                    if let Some(path) = next_active_file.as_deref() {
                        result.state_changed |= self.sync_explorer_selection_to_path(path);
                    }
                }
                result.state_changed |= self.reconcile_signature_help_visibility();
                if let Some((path, success)) = saved {
                    let next = self.finish_save(&path, success);
                    result.effects.extend(next.effects);
                    result.state_changed |= next.state_changed;
                }
                result
            }
            Action::OpenPath(path) => DispatchResult {
                effects: vec![Effect::LoadFile(path)],
                state_changed: false,
            },
            Action::EditorConfigUpdated { config } => {
                if self.state.editor.config == config {
                    DispatchResult::changed(false)
                } else {
                    self.state.editor.config = config;
                    DispatchResult::changed(true)
                }
            }
            action @ Action::InputDialogAppend(_)
            | action @ Action::InputDialogBackspace
            | action @ Action::InputDialogCursorLeft
            | action @ Action::InputDialogCursorRight
            | action @ Action::InputDialogAccept
            | action @ Action::InputDialogCancel => self.reduce_input_dialog_action(action),
            Action::SidebarSetWidth { width } => {
                let width = width.max(1);
                let prev = self.state.ui.sidebar_width;
                let next = Some(width);
                self.state.ui.sidebar_width = next;
                DispatchResult::changed(prev != next)
            }
            action @ Action::ContextMenuOpen { .. }
            | action @ Action::ContextMenuClose
            | action @ Action::ContextMenuMoveSelection { .. }
            | action @ Action::ContextMenuSetSelected { .. }
            | action @ Action::ContextMenuConfirm => self.reduce_context_menu_action(action),
            action @ Action::ExplorerSetViewHeight { .. }
            | action @ Action::ExplorerScroll { .. }
            | action @ Action::ExplorerClickRow { .. }
            | action @ Action::ExplorerMovePath { .. }
            | action @ Action::DirLoaded { .. }
            | action @ Action::DirLoadError { .. }
            | action @ Action::ExplorerPathCreated { .. }
            | action @ Action::ExplorerPathDeleted { .. }
            | action @ Action::ExplorerPathRenamed { .. } => self.reduce_explorer_action(action),
            action @ Action::SearchAppend(_)
            | action @ Action::SearchBackspace
            | action @ Action::SearchStarted { .. }
            | action @ Action::SearchMessage(_) => self.reduce_search_action(action),
            Action::ListClickRow { kind, row } => {
                DispatchResult::changed(self.state.overlay_list_mut(kind).click_row(row))
            }
            Action::ListSetViewHeight { kind, height } => {
                DispatchResult::changed(self.state.overlay_list_mut(kind).set_view_height(height))
            }
            action @ Action::LspDiagnostics { .. }
            | action @ Action::HoverProblemsAt { .. }
            | action @ Action::LspHoverClear
            | action @ Action::LspHoverResponse { .. }
            | action @ Action::LspHoverImplementationPreview { .. }
            | action @ Action::LspHoverDefinitionPreview { .. }
            | action @ Action::LspDefinition { .. }
            | action @ Action::LspReferences { .. }
            | action @ Action::LspCodeActions { .. }
            | action @ Action::LspSymbols { .. }
            | action @ Action::LspServerCapabilities { .. }
            | action @ Action::LspInlayHints { .. }
            | action @ Action::LspFoldingRanges { .. }
            | action @ Action::LspCompletion { .. }
            | action @ Action::LspCompletionResolved { .. }
            | action @ Action::LspSignatureHelp { .. }
            | action @ Action::LspApplyWorkspaceEdit { .. } => self.reduce_lsp_action(action),
            Action::SetOutlineVisible(visible) => DispatchResult::changed(
                std::mem::replace(&mut self.state.ui.outline_visible, visible) != visible,
            ),
            Action::LspServerPhase {
                server,
                root,
                phase,
            } => DispatchResult::changed(
                self.state
                    .lsp
                    .server_status_mut(server, root)
                    .set_phase(phase),
            ),
            Action::LspProgress {
                server,
                root,
                token,
                update,
            } => DispatchResult::changed(
                self.state
                    .lsp
                    .server_status_mut(server, root)
                    .update_task(token, update),
            ),
            action @ Action::CompletionClose
            | action @ Action::CompletionMoveSelection { .. }
            | action @ Action::CompletionConfirm => self.reduce_completion_action(action),
            Action::ExplorerDirChanged { path } => {
                let (state_changed, effects) = self.state.explorer.request_dir_reload(path);
                DispatchResult {
                    effects,
                    state_changed,
                }
            }
            Action::CommandLineAppend(ch) => {
                let line = &mut self.state.ui.command_line;
                if !line.active {
                    return DispatchResult::changed(false);
                }
                text_input::insert(&mut line.input, &mut line.cursor, ch);
                line.selected = 0;
                DispatchResult::changed(true)
            }
            Action::SetHoveredTab { pane, index } => {
                let prev = self.state.ui.hovered_tab;
                self.state.ui.hovered_tab = Some((pane, index));
                DispatchResult::changed(prev != self.state.ui.hovered_tab)
            }
            Action::ClearHoveredTab => {
                let prev = self.state.ui.hovered_tab.take();
                DispatchResult::changed(prev.is_some())
            }
            Action::CloseTab { pane, index } => {
                let pane_state = self.state.editor.pane(pane);
                let tab = pane_state.and_then(|pane| pane.tabs.get(index));
                self.close_tabs(pane, tab.map(|tab| tab.id).into_iter().collect())
            }
            Action::ShowConfirmDialog(dialog) => {
                self.state.ui.confirm_dialog = Some(dialog);
                DispatchResult::changed(true)
            }
            Action::ConfirmDialogChoose(index) => self.answer_confirm_dialog(Some(index)),
            Action::ConfirmDialogCancel => self.answer_confirm_dialog(None),
            Action::ShowNotice(text) => self.show_notice(text),
        }
    }

    /// 关掉命令行，焦点回到编辑区。
    fn close_command_line(&mut self) -> bool {
        let was_active = self.state.ui.command_line.active;
        self.state.ui.command_line.reset();
        if self.state.ui.focus == FocusTarget::CommandLine {
            self.state.ui.focus = FocusTarget::Editor;
        }
        was_active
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

        let pane = self.state.ui.editor_layout.active_pane;
        let search_bar_visible = self
            .state
            .editor
            .pane(pane)
            .is_some_and(|pane| pane.search_bar.visible);
        let command = match self.state.active_tab() {
            _ if search_bar_visible => Command::EditorSearchBarClose,
            Some(tab) if tab.is_multi_cursor() => Command::RemoveSecondaryCursors,
            Some(tab) if tab.buffer.selection().is_some() => Command::ClearSelection,
            _ => return DispatchResult::changed(false),
        };
        self.state.editor.apply_command(pane, command).into()
    }

    /// 执行选中的候选；没有候选时把输入当作命令名。
    fn confirm_command_line(&mut self) -> DispatchResult {
        let line = &self.state.ui.command_line;
        if !line.active {
            return DispatchResult::changed(false);
        }
        let input = line.input.trim().to_string();
        let matches = palette::match_items(&input);
        let command = matches
            .get(line.selected)
            .or(matches.last())
            .map(|item| item.command.clone())
            .or_else(|| (!input.is_empty()).then(|| Command::from_name(&input)))
            .filter(|command| !matches!(command, Command::Custom(_)));
        self.close_command_line();

        let mut result = match command {
            Some(command) => self.dispatch_command(command),
            None if input.is_empty() => DispatchResult::changed(true),
            None => self.show_notice(format!("No such command: {input}")),
        };
        result.state_changed = true;
        result
    }

    fn dispatch_command(&mut self, command: Command) -> DispatchResult {
        match command {
            Command::Escape => self.escape(),
            Command::Quit => self.leave(PendingAction::Quit),
            Command::HardReload => self.leave(PendingAction::Restart),
            Command::CloseTab => {
                let pane = self.state.ui.editor_layout.active_pane;
                let tab = self.state.active_tab().map(|tab| tab.id);
                self.close_tabs(pane, tab.into_iter().collect())
            }
            Command::Save => {
                let tab = self.state.active_tab().map(|tab| tab.id);
                self.save_tabs(tab.into_iter().collect(), false, None)
            }
            Command::ReloadSettings => Effect::ReloadSettings.into(),
            Command::OpenSettings => Effect::OpenSettings.into(),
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
            Command::FocusExplorer => {
                self.state.ui.focus = FocusTarget::Explorer;
                self.state.ui.sidebar_visible = true;
                DispatchResult::changed(true)
            }
            Command::FocusSearch => DispatchResult::changed(self.open_overlay(OverlayKind::Search)),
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
            Command::CloseOverlay => DispatchResult::changed(self.close_overlay()),
            Command::OpenCommandLine => {
                self.state.ui.command_line = CommandLineState {
                    active: true,
                    ..Default::default()
                };
                self.state.ui.focus = FocusTarget::CommandLine;
                DispatchResult::changed(true)
            }
            Command::CommandLineClose => DispatchResult::changed(self.close_command_line()),
            Command::CommandLineBackspace => {
                let line = &mut self.state.ui.command_line;
                if !line.active {
                    return DispatchResult::changed(false);
                }
                if text_input::backspace(&mut line.input, &mut line.cursor) {
                    line.selected = 0;
                } else {
                    // 空行退格关闭命令行（vim 习惯）。
                    self.close_command_line();
                }
                DispatchResult::changed(true)
            }
            Command::CommandLineMoveUp => self.move_command_line_selection(-1),
            Command::CommandLineMoveDown => self.move_command_line_selection(1),
            Command::CommandLineConfirm => self.confirm_command_line(),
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
            cmd @ (Command::GlobalSearchStart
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
            cmd => self.reduce_editor_command(cmd),
        }
    }

    /// 候选有几条由渲染时的匹配结果决定，这里只保证不低于 0。
    fn move_command_line_selection(&mut self, delta: isize) -> DispatchResult {
        let line = &mut self.state.ui.command_line;
        let next = line.selected.saturating_add_signed(delta);
        let changed = line.active && next != line.selected;
        if changed {
            line.selected = next;
        }
        DispatchResult::changed(changed)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store_lsp_results.rs"]
mod tests_lsp_results;
