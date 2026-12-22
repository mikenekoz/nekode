use super::super::Workbench;
use crate::app::EventResult;
use crate::core::event::{KeyCode, KeyEvent, KeyModifiers};
use crate::core::perf;
use crate::core::Command;
use crate::kernel::services::adapters::{KeybindingContext, KeybindingService};
use crate::kernel::{Action as KernelAction, EditorAction, FocusTarget, OverlayKind};
use std::time::{Duration, Instant};

/// 选用补全之后，隔多久把使用次数写进磁盘。
const COMPLETION_RANK_SAVE_DELAY: Duration = Duration::from_secs(2);

/// 按键是在打字时，打出来的字符。
fn typed_char(event: &KeyEvent) -> Option<char> {
    match event.code {
        KeyCode::Char(ch)
            if event.modifiers.is_empty() || event.modifiers == KeyModifiers::SHIFT =>
        {
            Some(ch)
        }
        _ => None,
    }
}

/// 管理文件的命令。指针只是停在文件树上时，这些键归编辑器：那里 `Ctrl+C`、`Ctrl+D` 另有用处。
fn manages_files(command: &Command) -> bool {
    matches!(
        command,
        Command::ExplorerNewFile
            | Command::ExplorerNewFolder
            | Command::ExplorerRename
            | Command::ExplorerDelete
            | Command::ExplorerCut
            | Command::ExplorerCopy
            | Command::ExplorerPaste
    )
}

impl Workbench {
    /// 用户有了新动作：停下等着触发的刷新，收起悬停说明。返回界面是否变了。
    pub(in super::super) fn record_user_input(&mut self) -> bool {
        self.last_input_at = Instant::now();
        self.ui.hover_popup.last_request = None;
        self.ui.hover_popup.last_anchor = None;
        self.lsp_sync.debounce = Default::default();
        self.with_lsp(|service| service.cancel_hover());
        self.store.state().ui.hover.is_active() && self.dispatch_kernel(KernelAction::LspHoverClear)
    }

    pub(in super::super) fn handle_key_event(&mut self, event: &KeyEvent) -> EventResult {
        let _scope = perf::scope("input.key");

        let ui = &self.store.state().ui;
        if ui.context_menu.visible {
            let action = match event.code {
                KeyCode::Up => Some(KernelAction::ContextMenuMoveSelection { delta: -1 }),
                KeyCode::Down => Some(KernelAction::ContextMenuMoveSelection { delta: 1 }),
                KeyCode::Enter => Some(KernelAction::ContextMenuConfirm),
                KeyCode::Esc => Some(KernelAction::ContextMenuClose),
                _ => None,
            };
            if let Some(action) = action {
                self.dispatch_kernel(action);
                return EventResult::Consumed;
            }
            // 其他键收起菜单之后照常生效。
            self.dispatch_kernel(KernelAction::ContextMenuClose);
        }

        let ui = &self.store.state().ui;
        if ui.input_dialog.visible {
            let action = match event.code {
                KeyCode::Enter => Some(KernelAction::InputDialogAccept),
                KeyCode::Esc => Some(KernelAction::InputDialogCancel),
                KeyCode::Backspace => Some(KernelAction::InputDialogBackspace),
                KeyCode::Left => Some(KernelAction::InputDialogCursorLeft),
                KeyCode::Right => Some(KernelAction::InputDialogCursorRight),
                _ => typed_char(event).map(KernelAction::InputDialogAppend),
            };
            if let Some(action) = action {
                self.dispatch_kernel(action);
            }
            return EventResult::Consumed;
        }
        if let Some(dialog) = &ui.confirm_dialog {
            let key = match event.code {
                KeyCode::Char(ch) => KeyCode::Char(ch.to_ascii_lowercase()),
                key => key,
            };
            let chosen = dialog.choices.iter().position(|choice| choice.key == key);
            if let Some(index) = chosen {
                self.dispatch_kernel(KernelAction::ConfirmDialogChoose(index));
            } else if key == KeyCode::Esc {
                self.dispatch_kernel(KernelAction::ConfirmDialogCancel);
            }
            return EventResult::Consumed;
        }
        if self.pictures.viewing.is_some() && self.handle_picture_key(event) {
            return EventResult::Consumed;
        }
        if self.review.is_open && self.handle_review_key(event) {
            return EventResult::Consumed;
        }
        let ui = &self.store.state().ui;
        if ui.completion.visible && self.handle_completion_key(event) {
            return EventResult::Consumed;
        }

        let mut command = self.command_for(event);
        let is_for_tree = command
            .as_ref()
            .is_some_and(|command| !manages_files(command));
        if (!is_for_tree || typed_char(event).is_some()) && self.leave_hovered_tree() {
            command = self.command_for(event);
        }
        let context = self.keybinding_context();
        if let Some(command) = command {
            self.run_key_command(command);
            return EventResult::Consumed;
        }

        let Some(ch) = typed_char(event) else {
            return EventResult::Ignored;
        };
        let handled = match (ch, context) {
            ('1'..='9', _) if self.open_recent_file(ch as usize - '1' as usize) => true,
            (_, KeybindingContext::Editor) => {
                self.run_key_command(Command::InsertChar(ch));
                true
            }
            _ => self.type_into_line(context, ch.encode_utf8(&mut [0; 4])),
        };
        if handled {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        }
    }

    fn command_for(&self, event: &KeyEvent) -> Option<Command> {
        let service = self.kernel_services.get::<KeybindingService>()?;
        let command = service.resolve(self.keybinding_context(), &(*event).into());
        command.cloned()
    }

    /// 指针只是停在文件树上、没有点过时，打字和编辑仍然归编辑器，把焦点还给它。
    /// 否则随手打的字会变成文件树的新建和删除。返回焦点有没有变。
    pub(super) fn leave_hovered_tree(&mut self) -> bool {
        self.interaction.tree_is_hovered
            && self.store.state().ui.focus == FocusTarget::Explorer
            && self.active_editor_tab().is_some()
            && self.run_command(Command::FocusEditor)
    }

    fn run_key_command(&mut self, command: Command) {
        self.interaction.tree_is_hovered &= command != Command::FocusExplorer;
        self.run_command(command.clone());
        self.maybe_trigger_completion(&command);
        self.schedule_lsp_refresh(&command);
    }

    /// 补全列表开着时归它管的键；其余的键照常处理。
    fn handle_completion_key(&mut self, event: &KeyEvent) -> bool {
        let doc = &mut self.ui.completion_doc.viewport;
        let half_page = (doc.page() / 2).max(1);
        match event.code {
            KeyCode::Esc => {
                self.dispatch_kernel(KernelAction::CompletionClose);
            }
            KeyCode::Tab => self.move_completion(1),
            KeyCode::BackTab => self.move_completion(-1),
            KeyCode::Down if event.modifiers.is_empty() => self.move_completion(1),
            KeyCode::Up if event.modifiers.is_empty() => self.move_completion(-1),
            KeyCode::Enter => self.confirm_completion(),
            KeyCode::PageUp => doc.scroll_by(-doc.page()),
            KeyCode::PageDown => doc.scroll_by(doc.page()),
            KeyCode::Char('u' | 'U') if event.modifiers.contains(KeyModifiers::CONTROL) => {
                doc.scroll_by(-half_page)
            }
            KeyCode::Char('d' | 'D') if event.modifiers.contains(KeyModifiers::CONTROL) => {
                doc.scroll_by(half_page)
            }
            _ => return false,
        }
        true
    }

    fn move_completion(&mut self, delta: isize) {
        self.dispatch_kernel(KernelAction::CompletionMoveSelection { delta });
    }

    fn confirm_completion(&mut self) {
        let version = |workbench: &Self| workbench.active_editor_tab().map(|tab| tab.edit_version);
        let before = version(self);
        self.dispatch_kernel(KernelAction::CompletionConfirm);
        self.pending_completion_rank_save_deadline =
            Some(Instant::now() + COMPLETION_RANK_SAVE_DELAY);
        if version(self) != before {
            self.schedule_lsp_refresh(&Command::Paste);
        }
    }

    /// 把文字送进正在输入的那一行：搜索栏、命令行、搜索或快速打开的浮层。没有这样的输入框时返回 `false`。
    pub(super) fn type_into_line(&mut self, context: KeybindingContext, text: &str) -> bool {
        let overlay = self.store.state().ui.overlay.active;
        let takes_input = matches!(overlay, Some(OverlayKind::Search | OverlayKind::Files));
        match context {
            KeybindingContext::EditorSearchBar => {
                let pane = self.active_editor_pane();
                let text = text.to_string();
                self.dispatch_editor(EditorAction::SearchBarInput { pane, text });
            }
            KeybindingContext::CommandLine => {
                for ch in text.chars() {
                    self.dispatch_kernel(KernelAction::CommandLineAppend(ch));
                }
            }
            KeybindingContext::Overlay if takes_input => {
                self.dispatch_kernel(KernelAction::OverlayInput(text.to_string()));
            }
            _ => return false,
        }
        true
    }

    pub(super) fn keybinding_context(&self) -> KeybindingContext {
        let state = self.store.state();
        match state.ui.focus {
            FocusTarget::Explorer => KeybindingContext::SidebarExplorer,
            FocusTarget::Overlay => KeybindingContext::Overlay,
            FocusTarget::CommandLine => KeybindingContext::CommandLine,
            FocusTarget::Editor => {
                let pane = state.editor.pane(state.ui.editor_layout.active_pane);
                if pane.is_some_and(|pane| pane.search_bar.visible) {
                    KeybindingContext::EditorSearchBar
                } else {
                    KeybindingContext::Editor
                }
            }
        }
    }
}
