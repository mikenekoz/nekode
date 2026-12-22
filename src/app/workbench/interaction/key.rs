use super::super::layer::Layer;
use super::super::state::Step;
use super::super::Workbench;
use crate::app::EventResult;
use crate::core::edit::Motion;
use crate::core::event::{Key, KeyCode, KeyEvent, KeyModifiers};
use crate::core::perf;
use crate::core::vim::{VimCommand, VimMode};
use crate::core::Command;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::services::adapters::{KeybindingContext, KeybindingService};
use crate::kernel::{Action as KernelAction, EditorAction, FocusTarget, OverlayKind};
use std::time::{Duration, Instant};

/// 选用补全之后，隔多久把使用次数写进磁盘。
const COMPLETION_RANK_SAVE_DELAY: Duration = Duration::from_secs(2);
/// 一个宏最多放这么久，免得放自己的宏停不下来。
const MAX_PLAY_TIME: Duration = Duration::from_secs(10);

/// 按键是在打字时，打出来的字符。
pub(super) fn typed_char(event: &KeyEvent) -> Option<char> {
    match event.code {
        KeyCode::Char(ch)
            if event.modifiers.is_empty() || event.modifiers == KeyModifiers::SHIFT =>
        {
            Some(ch)
        }
        _ => None,
    }
}

/// `Esc` 和紧跟着的字符连在一起到达时，看起来和按着 Alt 打这个字符一样。返回那个字符。
fn split_from_escape(event: &KeyEvent) -> Option<KeyEvent> {
    let alone = KeyModifiers::ALT;
    let is_alt = event.modifiers == alone || event.modifiers == alone | KeyModifiers::SHIFT;
    let is_char = matches!(event.code, KeyCode::Char(_));
    (is_char && is_alt).then_some(KeyEvent {
        modifiers: KeyModifiers::NONE,
        ..*event
    })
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

/// 刚才选用的补全在光标处改了什么；`caret` 是选用之前的光标。
fn completed_step(tab: &EditorTabState, caret: usize) -> Option<Step> {
    let mut changes = tab.last_changes.iter();
    let change = changes.find(|change| (change.start..=change.end()).contains(&caret))?;
    // 光标可能停在补全内容中间，例如括号里；选中的占位内容会被接着打的字换掉。
    let left = tab.cursor_ranges().next()?;
    let start = changes.fold(change.start, |at, change| change.shift(at));
    let text: Vec<char> = change.inserted.chars().collect();
    let place = |at: usize| at.saturating_sub(start).min(text.len());
    Some(Step::Completed {
        back: caret - change.start,
        before: text[..place(left.start)].iter().collect(),
        after: text[place(left.end)..].iter().collect(),
    })
}

impl Workbench {
    /// 用户有了新动作：收起悬停说明，鼠标再动才会重新显示。返回界面是否变了。
    pub(in super::super) fn record_user_input(&mut self) -> bool {
        self.last_input_at = Instant::now();
        self.ui.hover_popup.last_request = None;
        self.ui.hover_popup.last_anchor = None;
        self.ui.hover_popup.target = None;
        self.with_lsp(|service| service.cancel_hover());
        self.store.state().ui.hover.is_active() && self.dispatch_kernel(KernelAction::LspHoverClear)
    }

    pub(in super::super) fn handle_key_event(&mut self, event: &KeyEvent) -> EventResult {
        let _scope = perf::scope("input.key");
        self.vim.record(Step::Key(*event));
        let result = self.handle_key(event);
        match self.vim.is_playing() {
            true => self.play_macro(),
            false => result,
        }
    }

    fn handle_key(&mut self, event: &KeyEvent) -> EventResult {
        let layer = self.top_layer();
        let is_handled = match layer {
            Some(Layer::ConfirmDialog) => self.handle_confirm_key(event),
            Some(Layer::InputDialog) => self.handle_input_dialog_key(event),
            Some(Layer::ContextMenu) => self.handle_context_menu_key(event),
            Some(Layer::Picture) => self.handle_picture_key(event),
            Some(Layer::Note) => {
                self.handle_note_key(event) || self.review.is_open && self.handle_review_key(event)
            }
            Some(Layer::Review) => self.handle_review_key(event),
            Some(Layer::CommandLine | Layer::Overlay) | None => false,
        };
        if is_handled {
            return EventResult::Consumed;
        }
        if matches!(layer, Some(Layer::ContextMenu | Layer::Picture)) {
            // 菜单和图片已经收起来了，这个键归下面的那层。
            return self.handle_key(event);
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
        if let Some(commands) = self.vim_commands(event) {
            for command in commands {
                self.run_vim_key(command);
            }
            return EventResult::Consumed;
        }
        let command = command.or_else(|| self.vim_command_elsewhere(event));
        let context = self.keybinding_context();
        if let Some(command) = command {
            self.run_key_command(command);
            return EventResult::Consumed;
        }

        if let Some(key) = split_from_escape(event).filter(|_| self.vim_mode().is_some()) {
            self.handle_key(&KeyEvent {
                code: KeyCode::Esc,
                ..key
            });
            return self.handle_key(&key);
        }
        let Some(ch) = typed_char(event) else {
            return EventResult::Ignored;
        };
        let list = self.store.state().ui.overlay.active;
        let handled = match (ch, context) {
            ('1'..='9', _) if self.open_recent_file(ch as usize - '1' as usize) => true,
            (_, KeybindingContext::Editor) => {
                self.run_key_command(Command::InsertChar(ch));
                true
            }
            (_, KeybindingContext::Overlay) if list == Some(OverlayKind::Notes) => {
                self.handle_notes_list_key(ch)
            }
            _ => self.type_into_line(context, ch.encode_utf8(&mut [0; 4])),
        };
        if handled {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        }
    }

    /// 返回是否用掉了这个键；别的键收起菜单。
    fn handle_context_menu_key(&mut self, event: &KeyEvent) -> bool {
        let action = match event.code {
            KeyCode::Up => Some(KernelAction::ContextMenuMoveSelection { delta: -1 }),
            KeyCode::Down => Some(KernelAction::ContextMenuMoveSelection { delta: 1 }),
            KeyCode::Enter => Some(KernelAction::ContextMenuConfirm),
            KeyCode::Esc => Some(KernelAction::ContextMenuClose),
            _ => None,
        };
        let is_handled = action.is_some();
        self.dispatch_kernel(action.unwrap_or(KernelAction::ContextMenuClose));
        is_handled
    }

    fn handle_input_dialog_key(&mut self, event: &KeyEvent) -> bool {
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
        true
    }

    fn handle_confirm_key(&mut self, event: &KeyEvent) -> bool {
        let key = match event.code {
            KeyCode::Char(ch) => KeyCode::Char(ch.to_ascii_lowercase()),
            key => key,
        };
        let dialog = self.store.state().ui.confirm_dialog.as_ref();
        let chosen =
            dialog.and_then(|dialog| dialog.choices.iter().position(|choice| choice.key == key));
        if let Some(index) = chosen {
            self.dispatch_kernel(KernelAction::ConfirmDialogChoose(index));
        } else if key == KeyCode::Esc {
            self.dispatch_kernel(KernelAction::ConfirmDialogCancel);
        }
        true
    }

    /// 焦点在正文里时 vim 处在什么模式；没有用 vim 时没有。
    pub(in super::super) fn vim_mode(&self) -> Option<VimMode> {
        let pane = self.active_editor_pane();
        let in_text = self.keybinding_context() == KeybindingContext::Editor;
        self.store.state().editor.vim_mode(pane).filter(|_| in_text)
    }

    /// 编辑区里的键归 vim 管时，要执行什么。
    fn vim_commands(&mut self, event: &KeyEvent) -> Option<Vec<Command>> {
        let mode = self.vim_mode()?;
        let mut key = Key::new(event.code, event.modifiers);
        if let Some(service) = self.kernel_services.get::<KeybindingService>() {
            key = service.as_vim_key(key);
            let is_pending = self.vim.keys.is_waiting() && typed_char(event).is_some();
            let bindings = service.bindings(KeybindingContext::Vim);
            let bound = bindings.get(&key.normalized()).filter(|_| !is_pending);
            if let Some(command) = bound.filter(|_| mode != VimMode::Insert) {
                self.vim.keys.cancel();
                return Some(vec![command.clone()]);
            }
        }
        self.vim.keys.press(&key, mode)
    }

    /// vim 模式里，编辑区以外也能用的键。
    fn vim_command_elsewhere(&self, event: &KeyEvent) -> Option<Command> {
        let state = self.store.state();
        let ch = typed_char(event).filter(|_| state.editor.config.vim_mode)?;
        let context = self.keybinding_context();
        let in_tree = context == KeybindingContext::SidebarExplorer;
        let on_start_page = context == KeybindingContext::Editor && state.active_tab().is_none();
        match ch {
            ':' | '：' if in_tree || on_start_page => {
                Some(Command::Vim(VimCommand::CommandLine { rows: None }))
            }
            'j' if in_tree => Some(Command::ExplorerDown),
            'k' if in_tree => Some(Command::ExplorerUp),
            'h' if in_tree => Some(Command::ExplorerCollapse),
            'l' if in_tree => Some(Command::ExplorerActivate),
            _ => None,
        }
    }

    /// 录制和重放在按键这一层，其余的交给编辑器。
    fn run_vim_key(&mut self, command: Command) {
        match command {
            Command::Vim(VimCommand::Record(name)) => self.vim.start_recording(name),
            Command::Vim(VimCommand::StopRecording) => self.vim.stop_recording(),
            Command::Vim(VimCommand::Play { register, count }) => {
                self.run_key_command(command);
                let registers = &self.store.state().editor.vim.registers;
                let text = |name| Some(registers.get(name)?.text());
                self.vim.play(register, count, text);
            }
            command => self.run_key_command(command),
        }
    }

    /// 重放录下来的按键。有一步走不通就停，和 vim 一样。
    fn play_macro(&mut self) -> EventResult {
        let started = Instant::now();
        while let Some(step) = self.vim.next_step() {
            match step {
                Step::Key(event) => {
                    self.handle_key(&event);
                }
                Step::Pasted(text) => {
                    self.handle_paste(&text);
                }
                Step::Completed {
                    back,
                    before,
                    after,
                } => self.complete_again(back, before, after),
            }
            if self.store.state().editor.vim.failed {
                self.vim.stop_playing();
            } else if started.elapsed() > MAX_PLAY_TIME {
                self.vim.stop_playing();
                self.notify("Stopped a macro that ran for too long".to_string());
            }
        }
        EventResult::Consumed
    }

    /// 重放一次补全。
    fn complete_again(&mut self, back: usize, before: String, after: String) {
        let Some(tab) = self.active_editor_tab() else {
            return;
        };
        let caret = tab.buffer.cursor_char_offset();
        let start = caret.saturating_sub(back);
        let tail = after.chars().count();
        let edits = vec![(start..caret, before + &after)];
        let tab_id = tab.id;
        self.dispatch_editor(EditorAction::ReplaceRanges { tab_id, edits });
        if tail > 0 {
            let left = Command::Move(Motion::Left, tail);
            self.run_command(left);
        }
    }

    pub(super) fn command_for(&self, event: &KeyEvent) -> Option<Command> {
        self.command_in(self.keybinding_context(), &(*event).into())
    }

    pub(super) fn command_in(&self, context: KeybindingContext, key: &Key) -> Option<Command> {
        let service = self.kernel_services.get::<KeybindingService>()?;
        service.resolve(context, key).cloned()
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
        let before = self.active_text_version();
        self.run_command(command.clone());
        if !self.vim.is_playing() {
            self.maybe_trigger_completion(&command);
        }
        let edited = self.active_text_version() != before;
        self.schedule_lsp_refresh(&command, edited);
    }

    /// 补全列表开着时归它管的键；其余的键照常处理。
    fn handle_completion_key(&mut self, event: &KeyEvent) -> bool {
        let is_vim = self.store.state().editor.config.vim_mode;
        let doc = &mut self.ui.completion_doc.viewport;
        let half_page = (doc.page() / 2).max(1);
        match event.code {
            KeyCode::Esc => {
                self.dispatch_kernel(KernelAction::CompletionClose);
                // vim 里按一次 Esc 就该回到普通模式。
                return !is_vim;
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
        if event.code != KeyCode::Enter {
            self.vim.forget_last_step();
        }
        true
    }

    fn move_completion(&mut self, delta: isize) {
        self.dispatch_kernel(KernelAction::CompletionMoveSelection { delta });
    }

    fn confirm_completion(&mut self) {
        let before = self.active_text_version();
        let caret = |tab: &EditorTabState| tab.buffer.cursor_char_offset();
        let caret_before = self.active_editor_tab().map(caret);
        self.dispatch_kernel(KernelAction::CompletionConfirm);
        self.pending_completion_rank_save_deadline =
            Some(Instant::now() + COMPLETION_RANK_SAVE_DELAY);
        self.vim.forget_last_step();
        if self.active_text_version() != before {
            let tab = self.active_editor_tab();
            if let Some(step) = tab.and_then(|tab| completed_step(tab, caret_before?)) {
                self.vim.record(step);
            }
            self.schedule_lsp_refresh(&Command::Paste, true);
        }
    }

    /// 正在编辑的是哪个标签页、第几版。
    fn active_text_version(&self) -> Option<(TabId, u64)> {
        let tab = self.active_editor_tab()?;
        Some((tab.id, tab.edit_version))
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
            FocusTarget::NoteBar => KeybindingContext::Global,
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

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/interaction/key.rs"]
mod tests;
