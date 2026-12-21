//! 工作台与语言服务器之间的往来：同步文档、排期刷新、鼠标停留时的悬停说明。

use super::Workbench;
use crate::core::Command;
use crate::kernel::editor::EditorTabState;
use crate::kernel::language::adapter::adapter_for_tab;
use crate::kernel::language::LanguageRuntimeContext;
use crate::kernel::lsp_registry::is_lsp_source_path;
use crate::kernel::services::adapters::lsp::HoverRequestOptions;
use crate::kernel::services::adapters::LspService;
use crate::kernel::services::ports::config::LspInputTimingConfig;
use crate::kernel::services::ports::lsp::position_at_char;
use crate::kernel::services::ports::{LspPosition, LspPositionEncoding, LspRange, LspTextChange};
use crate::kernel::{Action as KernelAction, FocusTarget};
use crate::models::OpKind;
use rustc_hash::FxHashSet;
use std::path::Path;
use std::time::{Duration, Instant};

/// 一条命令之后隔多久重新请求；`None` 表示这条命令不影响它。
#[derive(Debug, Default, PartialEq, Eq)]
struct RefreshDelays {
    inlay_hints: Option<Duration>,
    folding_range: Option<Duration>,
}

fn refresh_delays(cmd: &Command, timing: &LspInputTimingConfig) -> RefreshDelays {
    let typing = &timing.identifier_debounce_ms;
    let deleting = &timing.delete_debounce_ms;
    let (inlay_hints, folding_range) = match cmd {
        // 写完一个词或一条语句，马上刷新。
        Command::InsertChar(ch)
            if timing.boundary_immediate && timing.boundary_chars.contains(*ch) =>
        {
            (0, Some(0))
        }
        Command::InsertChar(_)
        | Command::InsertNewline
        | Command::InsertTab
        | Command::Outdent
        | Command::ToggleComment
        | Command::MoveLineUp
        | Command::MoveLineDown
        | Command::DuplicateLineUp
        | Command::DuplicateLineDown
        | Command::DeleteLine
        | Command::DeleteToLineEnd
        | Command::DeleteSelection
        | Command::Undo
        | Command::Redo
        | Command::Paste
        | Command::Cut => (typing.inlay_hints, Some(typing.folding_range)),
        Command::DeleteBackward | Command::DeleteForward => {
            (deleting.inlay_hints, Some(deleting.folding_range))
        }
        // inlay hint 只请求了屏幕上那几行，滚动之后要补上新露出来的。
        Command::CursorUp
        | Command::CursorDown
        | Command::ScrollUp
        | Command::ScrollDown
        | Command::PageUp
        | Command::PageDown => (typing.inlay_hints, None),
        _ => return RefreshDelays::default(),
    };
    RefreshDelays {
        inlay_hints: Some(Duration::from_millis(inlay_hints)),
        folding_range: folding_range.map(Duration::from_millis),
    }
}

/// 最近一次编辑对应的增量；一次改了多处时没有，要发全文。
fn last_change(tab: &EditorTabState, encoding: LspPositionEncoding) -> Option<LspTextChange> {
    let op_id = tab
        .last_edit_op_id
        .filter(|op_id| *op_id == tab.history.head())?;
    let (start, deleted, inserted) = match &tab.history.get_op(&op_id)?.kind {
        OpKind::Insert { char_offset, text } => (*char_offset, "", text.as_str()),
        OpKind::Delete { start, deleted, .. } => (*start, deleted.as_str(), ""),
        OpKind::Replace {
            start,
            deleted,
            inserted,
            ..
        } => (*start, deleted.as_str(), inserted.as_str()),
        OpKind::Batch { .. } => return None,
    };
    // 改动点之前的内容没变，所以可以在改完的文本上换算起点。
    let start = position_at_char(tab.buffer.rope(), start, encoding);
    Some(LspTextChange {
        range: Some(LspRange {
            start,
            end: position_after(start, deleted, encoding),
        }),
        text: inserted.to_string(),
    })
}

/// 从 `start` 开始写下 `text` 之后的位置。
fn position_after(start: LspPosition, text: &str, encoding: LspPositionEncoding) -> LspPosition {
    let newlines = text.matches('\n').count() as u32;
    let last_line = text.rsplit('\n').next().unwrap_or_default();
    let width: u32 = last_line
        .chars()
        .filter(|ch| *ch != '\r')
        .map(|ch| encoding.units(ch))
        .sum();
    LspPosition {
        line: start.line + newlines,
        character: if newlines == 0 {
            start.character + width
        } else {
            width
        },
    }
}

impl Workbench {
    pub(super) fn with_lsp(&mut self, run: impl FnOnce(&mut LspService)) {
        if let Some(service) = self.kernel_services.get_mut::<LspService>() {
            run(service);
        }
    }

    /// 正在编辑的标签页，前提是语言服务器可用且管这种文件。
    fn lsp_editing_tab(&self) -> Option<(&EditorTabState, &Path)> {
        self.kernel_services.get::<LspService>()?;
        if self.store.state().ui.focus != FocusTarget::Editor {
            return None;
        }
        let tab = self.store.state().active_tab()?;
        let path = tab
            .path
            .as_deref()
            .filter(|path| is_lsp_source_path(path))?;
        Some((tab, path))
    }

    /// 焦点在编辑区，上面也没有盖着弹窗。
    fn editor_in_front(&self) -> bool {
        let ui = &self.store.state().ui;
        ui.focus == FocusTarget::Editor
            && !ui.command_line.active
            && !ui.input_dialog.visible
            && ui.confirm_dialog.is_none()
    }

    pub(super) fn sync_lsp(&mut self) {
        let Some(service) = self.kernel_services.get_mut::<LspService>() else {
            return;
        };
        let state = self.store.state();

        if state.editor.open_paths_version != self.lsp_sync.open_paths_version {
            let mut open_paths = FxHashSet::default();
            for tab in state.editor.panes.iter().flat_map(|pane| &pane.tabs) {
                let Some(path) = tab.path.as_ref().filter(|path| is_lsp_source_path(path)) else {
                    continue;
                };
                if !self.lsp_sync.open_paths.contains(path) && !open_paths.contains(path) {
                    service.sync_document(path, tab.edit_version, None, || tab.buffer.text());
                }
                open_paths.insert(path.clone());
            }
            for path in self.lsp_sync.open_paths.difference(&open_paths) {
                service.close_document(path);
            }
            self.lsp_sync.open_paths = open_paths;
            self.lsp_sync.open_paths_version = state.editor.open_paths_version;
        }

        let Some(tab) = state.active_tab() else {
            return;
        };
        let Some(path) = tab.path.as_deref().filter(|path| is_lsp_source_path(path)) else {
            return;
        };
        if service.needs_sync(path, tab.edit_version) {
            let change = last_change(tab, state.lsp_position_encoding(path));
            service.sync_document(path, tab.edit_version, change, || tab.buffer.text());
        }
    }

    pub(super) fn request_hover(&mut self, path: &Path, position: LspPosition) {
        let config = &self.store.state().editor.config.lsp_hover;
        let options = HoverRequestOptions {
            include_definition_source: config.show_definition_source,
            definition_max_lines: config.definition_max_lines_clamped(),
        };
        self.with_lsp(|service| service.request_hover(path, position, options));
    }

    /// 内容或可见范围变了：等手停下来，再重新请求 inlay hint 和折叠范围。
    pub(super) fn schedule_lsp_refresh(&mut self, cmd: &Command) {
        if self.lsp_editing_tab().is_none() {
            return;
        }
        let delays = refresh_delays(cmd, &self.store.state().editor.config.lsp_input_timing);
        let now = Instant::now();
        let debounce = &mut self.lsp_sync.debounce;
        if let Some(delay) = delays.inlay_hints {
            debounce.inlay_hints = Some(now + delay);
        }
        if let Some(delay) = delays.folding_range {
            debounce.folding_range = Some(now + delay);
        }
    }

    pub(super) fn poll_lsp_refresh(&mut self) {
        let now = Instant::now();
        let debounce = &mut self.lsp_sync.debounce;
        let is_due = |deadline: &mut Instant| *deadline <= now;
        let inlay_hints = debounce.inlay_hints.take_if(is_due);
        let folding_range = debounce.folding_range.take_if(is_due);
        if !self.editor_in_front() {
            return;
        }
        if inlay_hints.is_some() {
            self.run_command(Command::LspInlayHints);
        }
        if folding_range.is_some() {
            self.run_command(Command::LspFoldingRange);
        }
    }

    /// 打字或删除时顺带请求补全。
    pub(super) fn maybe_trigger_completion(&mut self, cmd: &Command) {
        let Some((tab, path)) = self.lsp_editing_tab() else {
            return;
        };
        let interaction = adapter_for_tab(tab).interaction();
        let is_typing = match cmd {
            Command::InsertChar(ch) => interaction.debounce_triggered_by_char(*ch),
            Command::DeleteBackward | Command::DeleteForward => true,
            _ => false,
        };
        if !is_typing {
            return;
        }

        let pending = self.store.state().ui.completion.pending_request.as_ref();
        if let Some(pending) = pending.filter(|pending| pending.path == path) {
            // 内核刚为触发字符（`.`、`::`）发过；其余情况等前一个回来，不堆积请求。
            let already_asked = pending.version == tab.edit_version;
            if already_asked || !matches!(cmd, Command::InsertChar('.' | ':')) {
                return;
            }
        }

        let syntax = adapter_for_tab(tab).syntax().syntax_facts(tab);
        let runtime = LanguageRuntimeContext::new(tab.language(), tab, syntax);
        if interaction.context_allows_completion(&runtime) {
            self.run_command(Command::LspCompletion);
        }
    }

    /// 鼠标在代码上停住时显示说明。光标处的说明由 `LspHover` 命令负责。
    pub(super) fn poll_idle_hover(&mut self) -> bool {
        let ui = &self.store.state().ui;
        let occupied =
            ui.completion.is_active() || ui.signature_help.visible || ui.hover.is_active();
        if occupied
            || !self.editor_in_front()
            || self.last_input_at.elapsed() < super::HOVER_IDLE_DELAY
        {
            return false;
        }
        let Some(target) = self
            .ui
            .hover_popup
            .target
            .filter(|target| target.pane == ui.editor_layout.active_pane)
        else {
            return false;
        };
        let Some(tab) = self.store.state().active_tab() else {
            return false;
        };

        let row = target.row.min(tab.buffer.len_lines().saturating_sub(1));
        let col = target.col.min(tab.buffer.line_grapheme_len(row));
        let char_offset = tab.buffer.pos_to_char((row, col));
        let has_problem = tab.diagnostics().text_at(char_offset).is_some();
        let request = tab
            .path
            .clone()
            .zip(
                tab.identifier_pos_at((row, col))
                    .and_then(|pos| self.store.state().hover_position(tab, pos)),
            )
            .map(|(path, position)| (path, position, tab.edit_version))
            .filter(|request| self.ui.hover_popup.last_request.as_ref() != Some(request));

        // 诊断是现成的，先显示；语言服务器的说明到了再接在后面。
        let mut shown = false;
        if has_problem {
            self.ui.hover_popup.last_anchor = Some(target.anchor);
            shown = self.dispatch_kernel(KernelAction::HoverProblemsAt { char_offset });
        }
        if let Some(request) = request {
            self.ui.hover_popup.last_anchor = Some(target.anchor);
            self.request_hover(&request.0, request.1);
            self.ui.hover_popup.last_request = Some(request);
        }
        shown
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/workbench/lsp.rs"]
mod tests;
