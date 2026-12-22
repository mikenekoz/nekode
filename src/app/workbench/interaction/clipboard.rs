use super::super::state::Step;
use super::super::Workbench;
use crate::app::EventResult;
use crate::core::perf;
use crate::core::Command;
use crate::kernel::services::adapters::{ClipboardService, KeybindingContext};
use crate::kernel::{Action as KernelAction, EditorAction};
use crate::tui::osc52;

/// 粘贴到单行输入框的内容：第一个非空行，去掉控制字符。
fn single_line_paste(text: &str) -> String {
    text.split(['\r', '\n'])
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}

impl Workbench {
    pub(in super::super) fn handle_paste(&mut self, text: &str) -> EventResult {
        let _scope = perf::scope("input.paste");
        self.vim.record(Step::Pasted(text.to_string()));
        if self.store.state().ui.context_menu.visible {
            self.dispatch_kernel(KernelAction::ContextMenuClose);
        }
        let ui = &self.store.state().ui;
        let is_asking = ui.input_dialog.visible || ui.confirm_dialog.is_some();
        if self.is_writing_note() && !is_asking && self.pictures.viewing.is_none() {
            self.paste_into_note(text);
            return EventResult::Consumed;
        }
        if self.pictures.viewing.is_some() || self.review.is_open {
            return EventResult::Ignored;
        }
        // 弹窗盖在编辑器上面：粘贴给弹窗里的输入框，绝不能漏进下面的文件。
        let ui = &self.store.state().ui;
        if ui.input_dialog.visible {
            for ch in single_line_paste(text).chars() {
                self.dispatch_kernel(KernelAction::InputDialogAppend(ch));
            }
            return EventResult::Consumed;
        }
        if ui.confirm_dialog.is_some() {
            return EventResult::Consumed;
        }

        self.leave_hovered_tree();
        let context = self.keybinding_context();
        if context == KeybindingContext::Editor {
            if self.store.state().ui.completion.visible {
                self.dispatch_kernel(KernelAction::CompletionClose);
            }
            let pane = self.active_editor_pane();
            // 不少终端在粘贴内容里用 `\r` 表示换行。
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            self.dispatch_editor(EditorAction::InsertText { pane, text });
            self.schedule_lsp_refresh(&Command::Paste, true);
            return EventResult::Consumed;
        }
        if self.type_into_line(context, &single_line_paste(text)) {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        }
    }

    pub(in super::super) fn maybe_warn_clipboard_unavailable(&mut self) {
        let available = self
            .kernel_services
            .get::<ClipboardService>()
            .is_some_and(ClipboardService::is_available);
        if available || self.clipboard_unavailable_warned {
            return;
        }
        self.push_log_line(
            "[clipboard] Clipboard unavailable. Linux: install wl-clipboard (wl-copy/wl-paste) or xclip/xsel. Paste via terminal (Ctrl+Shift+V).",
        );
        self.clipboard_unavailable_warned = true;
    }

    pub(in super::super) fn set_clipboard_text(&mut self, text: &str) {
        let Some(service) = self.kernel_services.get_mut::<ClipboardService>() else {
            self.maybe_warn_clipboard_unavailable();
            return;
        };
        match service.set_text(text) {
            Ok(()) => {
                // 系统剪贴板可能是远程机器上的那个，再送一份给用户面前的终端。
                if osc52::Osc52Env::detect().clipboard_may_be_remote() {
                    if let Err(err) = osc52::copy_to_clipboard(text) {
                        self.push_log_line(&format!("[clipboard:osc52] {err}"));
                    }
                }
            }
            Err(err) => {
                self.maybe_warn_clipboard_unavailable();
                match osc52::copy_to_clipboard(text) {
                    Ok(()) => self.push_log_line("[clipboard] Copied via OSC52 fallback."),
                    Err(osc52_err) => {
                        self.push_log_line(&format!("[clipboard] {err}"));
                        self.push_log_line(&format!("[clipboard:osc52] {osc52_err}"));
                        self.notify(format!("Could not copy: {err}"));
                    }
                }
            }
        }
    }

    /// 用户可能会来查原因的事（剪贴板不可用、拒绝越界的文件操作等），写进日志文件。
    pub(in super::super) fn push_log_line(&self, line: &str) {
        tracing::warn!(target: "nekode::workbench", "{line}");
    }
}
