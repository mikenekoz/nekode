//! 工作台与语言服务器之间的往来：同步文档、排期刷新、鼠标停留时的悬停说明。

use super::Workbench;
use crate::core::Command;
use crate::kernel::completion::{rules_for, CodeContext};
use crate::kernel::editor::EditorTabState;
use crate::kernel::lsp_registry::is_lsp_source_path;
use crate::kernel::services::adapters::lsp::LspClient;
use crate::kernel::services::adapters::LspService;
use crate::kernel::services::ports::config::LspInputTimingConfig;
use crate::kernel::services::ports::lsp::position_at_char;
use crate::kernel::services::ports::{LspPosition, LspPositionEncoding, LspRange, LspTextChange};
use crate::kernel::{Action as KernelAction, FocusTarget};
use crate::models::text_change::replay;
use crate::views::hover::HoverLink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// 一条命令之后隔多久重新请求；`None` 表示这条命令不影响它。
#[derive(Debug, Default, PartialEq, Eq)]
struct RefreshDelays {
    inlay_hints: Option<Duration>,
    folding_range: Option<Duration>,
}

/// `edited` 是这条命令有没有改动正文。
fn refresh_delays(cmd: &Command, edited: bool, timing: &LspInputTimingConfig) -> RefreshDelays {
    let typing = &timing.identifier_debounce_ms;
    let deleting = &timing.delete_debounce_ms;
    let (inlay_hints, folding_range) = match *cmd {
        // 写完一个词或一条语句，马上刷新。
        Command::InsertChar(ch)
            if timing.boundary_immediate && timing.boundary_chars.contains(ch) =>
        {
            (0, Some(0))
        }
        Command::DELETE_BACKWARD | Command::DELETE_FORWARD => {
            (deleting.inlay_hints, Some(deleting.folding_range))
        }
        _ if edited => (typing.inlay_hints, Some(typing.folding_range)),
        // inlay hint 只请求了屏幕上那几行，滚动之后要补上新露出来的。
        Command::Move(motion, _) if motion.is_vertical() || motion.is_jump() => {
            (typing.inlay_hints, None)
        }
        Command::ScrollUp | Command::ScrollDown => (typing.inlay_hints, None),
        _ => return RefreshDelays::default(),
    };
    RefreshDelays {
        inlay_hints: Some(Duration::from_millis(inlay_hints)),
        folding_range: folding_range.map(Duration::from_millis),
    }
}

/// 改动处数超过这么多，就不如直接发全文了。
const MAX_INCREMENTAL_CHANGES: usize = 200;

/// 上一个版本到现在的增量；空的表示要发全文。
fn last_changes(tab: &EditorTabState, encoding: LspPositionEncoding) -> Vec<LspTextChange> {
    let changes = &tab.last_changes;
    let mut out = Vec::new();
    if changes.len() > MAX_INCREMENTAL_CHANGES {
        return out;
    }
    replay(tab.buffer.rope(), changes, |rope, change| {
        let start = position_at_char(rope, change.start, encoding);
        out.push(LspTextChange {
            range: Some(LspRange {
                start,
                end: position_after(start, &change.deleted, encoding),
            }),
            text: change.inserted.to_string(),
        });
    });
    out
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
        // 历史提交的代码还没到齐，这时启动的话，它会当作工程里什么都没有。
        if !self.commit.has_code() {
            return;
        }
        if let Some(service) = self.kernel_services.get_mut::<LspService>() {
            run(service);
        }
    }

    /// 先把看这些文件要用的服务器启动起来。工作区外的不算。
    pub(super) fn prepare_lsp(&mut self, paths: Vec<PathBuf>) {
        let root = self.store.state().workspace_root.clone();
        let paths = paths.iter().map(PathBuf::as_path);
        self.with_lsp(|lsp| lsp.prepare(paths.filter(|path| path.starts_with(&root))));
    }

    /// 只找管 `path` 的那个服务器；没有就什么都不做。
    pub(super) fn with_lsp_client(&mut self, path: &Path, run: impl FnOnce(&mut LspClient)) {
        self.with_lsp(|service| {
            if let Some(client) = service.client_for(path) {
                run(client);
            }
        });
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
        self.store.state().ui.focus == FocusTarget::Editor && self.top_layer().is_none()
    }

    pub(super) fn sync_lsp(&mut self) {
        if !self.commit.has_code() {
            return;
        }
        let Some(service) = self.kernel_services.get_mut::<LspService>() else {
            return;
        };
        let state = self.store.state();
        let tabs = state.editor.pane.tabs.iter();
        let tabs = tabs.filter_map(|tab| {
            let path = tab.path.as_deref();
            Some((path.filter(|path| is_lsp_source_path(path))?, tab))
        });

        if state.editor.open_paths_version != self.lsp_sync.open_paths_version {
            let open_paths = tabs.clone().map(|(path, _)| path.to_path_buf()).collect();
            for path in self.lsp_sync.open_paths.difference(&open_paths) {
                service.close_document(path);
            }
            self.lsp_sync.open_paths = open_paths;
            self.lsp_sync.open_paths_version = state.editor.open_paths_version;
        }

        // 后台的标签页也会变：改名、从磁盘重新读，或者服务器重启后什么都不知道了。
        for (path, tab) in tabs {
            if !service.needs_sync(path, tab.edit_version) {
                continue;
            }
            // 还不知道服务器怎么数列时，只能发全文。
            let capabilities = state.lsp_capabilities(path);
            let changes = capabilities.map(|can| last_changes(tab, can.position_encoding));
            let text = || tab.buffer.text();
            service.sync_document(path, tab.edit_version, changes.unwrap_or_default(), text);
        }
    }

    pub(super) fn request_hover(&mut self, path: &Path, position: LspPosition) {
        let config = &self.store.state().editor.config.lsp_hover;
        let preview_lines = config
            .show_definition_source
            .then(|| config.definition_max_lines_clamped());
        let tabs = self.store.state().editor.pane.tabs.iter();
        let unsaved = tabs.filter(|tab| tab.dirty).filter_map(|tab| {
            let path = tab.path.clone()?;
            Some((path, tab.buffer.rope().clone()))
        });
        let unsaved = unsaved.collect();
        self.with_lsp_client(path, |lsp| {
            lsp.request_hover(path, position, preview_lines, unsaved)
        });
    }

    /// 内容或可见范围变了：等手停下来，再重新请求 inlay hint 和折叠范围。
    pub(super) fn schedule_lsp_refresh(&mut self, cmd: &Command, edited: bool) {
        if self.lsp_editing_tab().is_none() {
            return;
        }
        let delays = refresh_delays(
            cmd,
            edited,
            &self.store.state().editor.config.lsp_input_timing,
        );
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
        // 去别处了就先欠着，回来再刷新。
        if !self.editor_in_front() {
            return;
        }
        let now = Instant::now();
        let debounce = &mut self.lsp_sync.debounce;
        let is_due = |deadline: &mut Instant| *deadline <= now;
        let inlay_hints = debounce.inlay_hints.take_if(is_due);
        let folding_range = debounce.folding_range.take_if(is_due);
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
        let rules = rules_for(tab.language());
        let is_typing = match *cmd {
            Command::InsertChar(ch) => rules.asks_after(ch),
            Command::DELETE_BACKWARD | Command::DELETE_FORWARD => true,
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

        if rules.completes_at(&CodeContext::at_cursor(tab)) {
            self.run_command(Command::LspCompletion);
        }
    }

    /// 点了悬浮窗里 `(x, y)` 处的字；那里没有能点的时返回 `false`。
    pub(super) fn click_hover_link(&mut self, (x, y): (u16, u16)) -> bool {
        let popup = &self.ui.hover_popup;
        let at = popup.viewport.text_at(x, y);
        let link = at.and_then(|(row, column)| popup.text.last().link_at(row, column));
        let Some(link) = link.map(|(link, _)| link.clone()) else {
            return false;
        };
        match link {
            HoverLink::Back(depth) => {
                self.dispatch_kernel(KernelAction::LspHoverBack { depth });
            }
            HoverLink::Symbol { name, path, at } => {
                let state = self.store.state();
                let Some(home) = state.active_tab().and_then(|tab| tab.path.clone()) else {
                    return false;
                };
                let encoding = state.lsp_position_encoding(&home);
                self.dispatch_kernel(KernelAction::LspHoverFollow { name });
                self.with_lsp_client(&home, |lsp| lsp.follow_hover(&path, at, encoding));
            }
        }
        true
    }

    /// 鼠标在代码上停住时显示说明。光标处的说明由 `LspHover` 命令负责。
    pub(super) fn poll_idle_hover(&mut self) -> bool {
        let state = self.store.state();
        let (ui, delay) = (&state.ui, state.editor.config.lsp_hover.delay());
        let occupied =
            ui.completion.is_active() || ui.signature_help.text.is_some() || ui.hover.is_active();
        if occupied
            || ui.focus != FocusTarget::Editor
            || !self.shows_cursor_popups()
            || self.last_input_at.elapsed() < delay
        {
            return false;
        }
        let Some(target) = self.ui.hover_popup.target else {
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
