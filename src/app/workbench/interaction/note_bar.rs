//! 批注栏里的按键、粘贴和鼠标。

use super::super::Workbench;
use super::key::typed_char;
use crate::app::EventResult;
use crate::core::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crate::core::Command;
use crate::kernel::notes::NoteAction;
use crate::kernel::services::adapters::{ClipboardService, KeybindingContext};
use crate::kernel::{Action as KernelAction, FocusTarget};
use crate::ui::core::geom::Pos;

impl Workbench {
    pub(in super::super) fn is_writing_note(&self) -> bool {
        self.store.state().ui.focus == FocusTarget::NoteBar
    }

    pub(super) fn dispatch_note(&mut self, action: NoteAction) {
        self.dispatch_kernel(KernelAction::Note(action));
    }

    /// 正在写意见时的按键。换文件、进审阅这类命令不归它管，返回 `false`。
    pub(super) fn handle_note_key(&mut self, event: &KeyEvent) -> bool {
        let Some((note, writing)) = self.store.state().notes.writing() else {
            self.run_command(Command::FocusEditor);
            return false;
        };
        let text_len = note.text.len();
        let last_place = note.places.len().checked_sub(1);
        let is_plain = event.modifiers.is_empty() || event.modifiers == KeyModifiers::SHIFT;
        let action = match event.code {
            KeyCode::Enter => match writing.place {
                Some(_) => NoteAction::SelectPlace(None),
                None => NoteAction::Save,
            },
            KeyCode::Esc => NoteAction::Hide,
            KeyCode::Backspace => NoteAction::Backspace,
            KeyCode::Delete => NoteAction::Delete,
            KeyCode::Left if is_plain => NoteAction::CursorLeft,
            KeyCode::Right if is_plain => NoteAction::CursorRight,
            KeyCode::Home => NoteAction::CursorTo(0),
            KeyCode::End => NoteAction::CursorTo(text_len),
            KeyCode::Up | KeyCode::Down if is_plain => {
                let down = event.code == KeyCode::Down;
                match writing.place {
                    Some(place) if down => NoteAction::SelectPlace(
                        Some(place + 1).filter(|next| Some(*next) <= last_place),
                    ),
                    Some(place) => NoteAction::SelectPlace(Some(place.saturating_sub(1))),
                    None => {
                        let layout = self.frame_layout.note_bar.as_ref();
                        let next = layout.and_then(|bar| bar.step_line(note, writing.cursor, down));
                        match next {
                            Some(at) => NoteAction::CursorTo(at),
                            None if down => NoteAction::CursorTo(text_len),
                            // 已经在头一行，再往上就是位置。
                            None => NoteAction::SelectPlace(last_place),
                        }
                    }
                }
            }
            KeyCode::Tab | KeyCode::BackTab if is_plain => return true,
            KeyCode::Char('u') if event.modifiers == KeyModifiers::CONTROL => {
                NoteAction::DeleteToStart
            }
            _ => match typed_char(event) {
                Some(ch) => NoteAction::Input(ch.to_string()),
                None => return self.handle_note_command(event),
            },
        };
        self.dispatch_note(action);
        true
    }

    /// 带修饰键的键多半是全局命令，照常执行；会改到背后文件的不行。
    fn handle_note_command(&mut self, event: &KeyEvent) -> bool {
        match self.command_for(event) {
            Some(Command::Paste) => {
                let service = self.kernel_services.get_mut::<ClipboardService>();
                if let Some(Ok(text)) = service.map(ClipboardService::get_text) {
                    self.paste_into_note(&text);
                }
                true
            }
            Some(
                Command::Undo | Command::Redo | Command::Copy | Command::Cut | Command::SelectAll,
            ) => true,
            // 不用离开批注栏也能翻看代码。
            None if matches!(event.code, KeyCode::PageUp | KeyCode::PageDown) => {
                if !self.review.is_open {
                    let key = (*event).into();
                    if let Some(command) = self.command_in(KeybindingContext::Editor, &key) {
                        self.run_command(command);
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// 意见是一段话，粘贴进来的几行接成一行。
    pub(super) fn paste_into_note(&mut self, text: &str) {
        let lines = text.split(['\r', '\n']).map(str::trim);
        let lines: Vec<_> = lines.filter(|line| !line.is_empty()).collect();
        let text: String = lines
            .join(" ")
            .chars()
            .filter(|ch| !ch.is_control())
            .collect();
        if !text.is_empty() {
            self.dispatch_note(NoteAction::Input(text));
        }
    }

    /// 批注列表里的单键操作。返回有没有用上。
    pub(super) fn handle_notes_list_key(&mut self, key: &str) -> bool {
        match key {
            "e" => self.dispatch_note(NoteAction::EditSelected),
            "d" => self.dispatch_note(NoteAction::DeleteSelected),
            "D" => self.dispatch_note(NoteAction::ClearAll),
            "y" => {
                self.run_command(Command::CopyNotes);
            }
            "j" => {
                self.run_command(Command::SearchResultsMoveDown);
            }
            "k" => {
                self.run_command(Command::SearchResultsMoveUp);
            }
            _ => return false,
        }
        true
    }

    /// 点批注栏就开始打字；点位置选中它，点 × 去掉它。
    pub(in super::super) fn handle_note_bar_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let at = Pos::from(event);
        let writing = self.store.state().notes.writing();
        let (Some(bar), Some((note, writing))) = (&self.frame_layout.note_bar, writing) else {
            return EventResult::Ignored;
        };
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return EventResult::Ignored;
        }
        let mut places = bar.places.iter();
        let action = match places.find(|(row, ..)| row.contains(at)) {
            Some((_, index, remove)) if remove.contains(at) => {
                Some(NoteAction::RemovePlace(*index))
            }
            Some((_, index, _)) => Some(NoteAction::SelectPlace(Some(*index))),
            None => bar.cursor_at(note, at).map(NoteAction::CursorTo),
        };
        self.dispatch_note(NoteAction::Open(writing.id));
        if let Some(action) = action {
            self.dispatch_note(action);
        }
        EventResult::Consumed
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/interaction/note_bar.rs"]
mod tests;
