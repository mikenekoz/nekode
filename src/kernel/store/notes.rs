//! 批注：把代码放进去、写意见、列出来、复制。

use crate::core::event::KeyCode;
use crate::core::text_input;
use crate::core::vim::VimCommand;
use crate::core::Command;
use crate::kernel::editor::EditorTabState;
use crate::kernel::effect::Destination;
use crate::kernel::notes::Notes;
use crate::kernel::notes::{summary, summary_count, NoteAction, NoteId, NoteRow, Place, Side};
use crate::kernel::state::EditorTarget;
use crate::kernel::{Effect, FocusTarget, OverlayKind, PendingAction};

use super::DispatchResult;
use ropey::Rope;
use std::path::Path;

impl super::Store {
    /// 把当前文件里选中的代码放进批注；没有选区就是光标所在的行。
    pub(super) fn add_note(&mut self) -> DispatchResult {
        let Some(tab) = self.state.active_tab() else {
            return self.show_notice("Open a file to write a note about it".to_string());
        };
        let Some(path) = &tab.path else {
            return self.show_notice("Save the file before writing a note about it".to_string());
        };
        let text = tab.buffer.rope();
        let places = tab.blocks().into_iter().map(|rows| {
            let rows = *rows.start()..rows.end() + 1;
            let place = Place::new(path.clone(), Side::Now, text, rows);
            (place, text.clone())
        });
        let places = places.collect();
        self.reduce_note_action(NoteAction::Add(places))
    }

    /// 打开着的文件变了之后，让批注跟着代码走，并更新行号旁的标记。
    pub fn follow_notes(&mut self) {
        let notes = &mut self.state.notes;
        for tab in &mut self.state.editor.pane.tabs {
            // 绝大多数时候没有批注，什么都不用算。
            if notes.is_empty() && tab.note_marks.is_empty() {
                continue;
            }
            if let Some(path) = &tab.path {
                notes.follow(path, tab.buffer.rope());
                tab.note_marks = notes.marks_in(path);
            }
        }
    }

    /// 没打开的文件在磁盘上变成了 `text`。返回画面要不要更新。
    pub fn follow_note_file(&mut self, path: &Path, text: &Rope) -> bool {
        self.state.notes.follow(path, text)
    }

    pub(super) fn reduce_note_action(&mut self, action: NoteAction) -> DispatchResult {
        let notes = &mut self.state.notes;
        let changed = match action {
            NoteAction::Add(mut places) => {
                if places.is_empty() {
                    return DispatchResult::changed(false);
                }
                for (place, _) in &mut places {
                    place.commit = self.state.cited_commit(&place.path);
                }
                self.state.notes.add(places);
                self.focus_note_bar()
            }
            NoteAction::Open(id) => {
                notes.open(id);
                self.focus_note_bar()
            }
            NoteAction::Input(text) => notes.edit(|value, cursor| {
                text_input::insert(value, cursor, &text);
                true
            }),
            NoteAction::Backspace => match notes.writing().and_then(|(_, writing)| writing.place) {
                Some(place) => notes.remove_writing_place(place),
                None => notes.edit(text_input::backspace),
            },
            NoteAction::Delete => match notes.writing().and_then(|(_, writing)| writing.place) {
                Some(place) => notes.remove_writing_place(place),
                None => notes.edit(|value, cursor| text_input::delete(value, *cursor)),
            },
            NoteAction::DeleteToStart => notes.edit(|value, cursor| {
                value.drain(..std::mem::take(cursor));
                true
            }),
            NoteAction::CursorLeft => {
                notes.edit(|value, cursor| text_input::move_left(value, cursor))
            }
            NoteAction::CursorRight => {
                notes.edit(|value, cursor| text_input::move_right(value, cursor))
            }
            NoteAction::CursorTo(at) => notes
                .edit(|value, cursor| text_input::move_to(cursor, value.floor_char_boundary(at))),
            NoteAction::SelectPlace(place) => notes.select_place(place),
            NoteAction::RemovePlace(place) => notes.remove_writing_place(place),
            NoteAction::Save => match notes.save() {
                Ok(()) => {
                    self.leave_visual_mode();
                    return self.close_note_bar(None);
                }
                Err(missing) => return self.show_notice(missing.to_string()),
            },
            NoteAction::Hide => {
                let id = notes.writing().map(|(note, _)| note.id);
                notes.close();
                let kept = id.and_then(|id| notes.get(id));
                let is_draft = kept.is_some_and(|note| note.is_draft);
                return self.close_note_bar(is_draft.then_some("Draft kept in the notes list"));
            }
            NoteAction::EditSelected => match self.selected_note() {
                Some(row) => return self.reduce_note_action(NoteAction::Open(row.id)),
                None => false,
            },
            NoteAction::DeleteSelected => match self.selected_note() {
                Some(NoteRow { id, place: None }) => {
                    let was_open = self.state.notes.writing().is_some();
                    let deleted = self.state.notes.delete(id);
                    if was_open && self.state.notes.writing().is_none() {
                        self.leave_note_bar();
                    }
                    deleted
                }
                Some(NoteRow {
                    id,
                    place: Some(place),
                }) => self.state.notes.remove_place(id, place),
                None => false,
            },
            NoteAction::ClearAll => return self.ask_to_clear_notes(),
        };
        DispatchResult::changed(changed)
    }

    fn focus_note_bar(&mut self) -> bool {
        self.state.ui.overlay.close();
        self.state.ui.focus = FocusTarget::NoteBar;
        self.state.ui.completion.close();
        self.state.ui.signature_help.close();
        true
    }

    fn leave_note_bar(&mut self) {
        if self.state.ui.focus == FocusTarget::NoteBar {
            self.state.ui.focus = FocusTarget::Editor;
        }
    }

    /// vim 里选中代码写完批注，和别的操作一样退回普通模式。
    fn leave_visual_mode(&mut self) {
        let has_selection = |tab: &EditorTabState| tab.buffer.selection().is_some();
        if self.state.editor.config.vim_mode && self.state.active_tab().is_some_and(has_selection) {
            let escape = Command::Vim(VimCommand::Escape);
            self.state.editor.apply_command(escape);
        }
    }

    fn close_note_bar(&mut self, notice: Option<&str>) -> DispatchResult {
        self.leave_note_bar();
        match notice {
            Some(notice) => self.set_notice(notice.to_string(), false),
            None => DispatchResult::changed(true),
        }
    }

    pub(super) fn show_notes(&mut self) -> DispatchResult {
        DispatchResult::changed(self.open_overlay(OverlayKind::Notes))
    }

    /// 把写好的批注汇总成一段文字，放进剪贴板。批注都还留着。
    pub(super) fn copy_notes(&mut self) -> DispatchResult {
        let notes = self.state.notes.all();
        let count = summary_count(notes);
        let drafts = notes.len() - count;
        if count == 0 {
            let notice = match drafts {
                0 => "No notes to copy",
                _ => "No notes to copy: the draft is not saved yet",
            };
            return self.show_notice(notice.to_string());
        }
        let text = summary(notes, |place| self.state.place_label(place));
        let s = if count == 1 { "" } else { "s" };
        let left_out = match drafts {
            0 => "",
            _ => ", without the unsaved draft",
        };
        let mut result = self.set_notice(format!("Copied {count} note{s}{left_out}"), false);
        result.effects = vec![Effect::SetClipboardText(text)];
        result
    }

    fn ask_to_clear_notes(&mut self) -> DispatchResult {
        let message = match self.state.notes.all().len() {
            0 => return DispatchResult::changed(false),
            1 => "Delete the only note?".to_string(),
            count => format!("Delete all {count} notes?"),
        };
        let clear = (KeyCode::Char('d'), "Delete", PendingAction::ClearNotes);
        self.open_confirm_dialog(message, [clear])
    }

    pub(super) fn clear_notes(&mut self) -> DispatchResult {
        self.leave_note_bar();
        DispatchResult::changed(self.state.notes.clear())
    }

    fn selected_note(&self) -> Option<NoteRow> {
        self.state.notes.list.selected().copied()
    }

    /// 跳到列表里选中的那处代码。改动前的代码只有审阅里有。
    pub(super) fn go_to_selected_note(&mut self) -> DispatchResult {
        let Some(NoteRow { id, place }) = self.selected_note() else {
            return DispatchResult::changed(false);
        };
        self.go_to_note(id, place.unwrap_or(0))
    }

    fn go_to_note(&mut self, id: NoteId, place: usize) -> DispatchResult {
        let note = self.state.notes.get(id);
        let Some(place) = note.and_then(|note| note.places.get(place)) else {
            return self.show_notice("This note has no code".to_string());
        };
        let (path, side, line) = (place.path.clone(), place.side, place.rows.start);
        let elsewhere = self.window_with(place);
        self.close_overlay();
        if let Some(effect) = elsewhere {
            return DispatchResult {
                effects: vec![effect],
                state_changed: true,
            };
        }
        match side {
            Side::Now => {
                let column = None;
                self.open_from_list(path, Some(EditorTarget::Line { line, column }))
            }
            Side::Before => DispatchResult {
                effects: vec![Effect::ShowOldCode { path, row: line }],
                state_changed: true,
            },
        }
    }
}

impl super::Store {
    /// 这处代码不在现在这个窗口里时，怎么去它在的那个。
    fn window_with(&self, place: &Place) -> Option<Effect> {
        let there = Destination {
            path: place.path.clone(),
            side: place.side,
            row: place.rows.start,
        };
        let viewing = self.state.viewing.as_ref();
        match (&place.commit, viewing) {
            (Some(cited), viewing) => {
                let is_here = viewing.is_some_and(|viewing| viewing.commit.hash == cited.hash);
                (!is_here).then(|| Effect::ReviewCommit {
                    name: cited.hash.clone(),
                    then: Some(there),
                })
            }
            (None, Some(viewing)) => place
                .path
                .starts_with(&viewing.workspace)
                .then_some(Effect::ReturnToWorkspace(there)),
            (None, None) => None,
        }
    }

    /// 换窗口时批注跟着走，写到一半的也是。
    pub fn take_notes(&mut self) -> Notes {
        self.leave_note_bar();
        self.close_overlay();
        std::mem::take(&mut self.state.notes)
    }

    pub fn put_notes(&mut self, notes: Notes) {
        self.state.notes = notes;
        self.follow_notes();
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/notes.rs"]
mod tests;
