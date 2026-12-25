use super::super::state::{Revert, ScrollTarget};
use super::super::Workbench;
use crate::app::EventResult;
use crate::core::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crate::core::Command;
use crate::kernel::notes::{NoteAction, Side};
use crate::kernel::services::adapters::KeybindingContext;
use crate::kernel::services::ports::FileChange;
use crate::kernel::{Action as KernelAction, EditorAction};
use crate::ui::core::geom::{Pos, Rect};
use crate::views::{review_button_at, review_side_at, ReviewButton, ReviewRow};
use std::io::Write;
use std::path::{Path, PathBuf};

/// 左右键一次滚几列。
const SIDEWAYS_STEP: isize = 4;

impl Workbench {
    pub(in super::super) fn open_review(&mut self) {
        if self.git.repo().is_none() && !self.review.is_of_commit() {
            self.notify("This folder is not in a git repository".to_string());
            return;
        }
        // 开着的列表收起来，不然会盖在审阅上面。
        self.dispatch_kernel(KernelAction::RunCommand(Command::CloseOverlay));
        let tab = self.active_editor_tab();
        let place = tab.and_then(|tab| Some((tab.path.clone()?, tab.buffer.cursor().0)));
        self.review.open(place);
        self.poll_review();
    }

    /// 显示 `path` 改动前的第 `row` 行；审阅没开着就先打开。
    pub(in super::super) fn show_old_code(&mut self, path: PathBuf, row: usize) {
        if !self.review.is_open {
            self.open_review();
        }
        self.review.look_for = Some((path, row));
        self.find_old_code();
    }

    /// 文件读好了就滚到要看的那一行。
    pub(in super::super) fn find_old_code(&mut self) {
        if !self.review.is_loaded {
            return;
        }
        let Some((path, row)) = self.review.look_for.take() else {
            return;
        };
        if !self.review.show_old_line(&path, row) {
            let file = self.store.state().relative_label(&path);
            self.notify(match self.review.is_of_commit() {
                true => format!("This commit does not change {file}"),
                false => format!("{file} has no uncommitted changes now"),
            });
        }
    }

    /// 把选中的几行放进批注；没有选就是正在看的那处改动。
    fn note_in_review(&mut self) {
        let places = self.review.places_to_note();
        if places.is_empty() {
            self.notify("Nothing to write a note about here".to_string());
            return;
        }
        self.dispatch_note(NoteAction::Add(places));
    }

    /// 正在选行时的按键，返回有没有用上。
    fn handle_selecting_key(&mut self, event: &KeyEvent) -> bool {
        let review = &mut self.review;
        match event.code {
            KeyCode::Esc | KeyCode::Char('v') => drop(review.clear_selection()),
            KeyCode::Up | KeyCode::Char('k') => review.extend_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => review.extend_selection(1),
            KeyCode::PageUp | KeyCode::Char('b') => review.extend_pages(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => review.extend_pages(1),
            KeyCode::Home | KeyCode::Char('g') => review.extend_selection(isize::MIN),
            KeyCode::End | KeyCode::Char('G') => review.extend_selection(isize::MAX),
            KeyCode::Left | KeyCode::Char('h') => review.select_side(Side::Before),
            KeyCode::Right | KeyCode::Char('l') => review.select_side(Side::Now),
            KeyCode::Char('o') => review.swap_selection_ends(),
            _ => return false,
        }
        true
    }

    /// 审阅开着时的按键。返回 `false` 表示审阅已收起，这个键照常生效，例如 Ctrl+P。
    pub(super) fn handle_review_key(&mut self, event: &KeyEvent) -> bool {
        match self.command_in(KeybindingContext::Editor, &(*event).into()) {
            Some(Command::AddNote) => {
                self.note_in_review();
                return true;
            }
            Some(command @ (Command::ShowNotes | Command::CopyNotes)) => {
                self.run_command(command);
                return true;
            }
            _ => {}
        }
        let is_plain = event.modifiers.is_empty() || event.modifiers == KeyModifiers::SHIFT;
        if self.review.is_selecting() && is_plain && self.handle_selecting_key(event) {
            return true;
        }
        if self.review.is_of_commit() && is_plain {
            match event.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.run_command(Command::Quit);
                    return true;
                }
                // 历史不能改，说明原因。
                KeyCode::Char('r' | 'u') => {
                    self.run_command(Command::RevertChange);
                    return true;
                }
                _ => {}
            }
        }
        let review = &mut self.review;
        let shift = event.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        match event.code {
            KeyCode::Char('z') if ctrl => self.undo_revert(),
            KeyCode::Char('c') if ctrl => {}
            // 不小心按到的，不要改了后面看不见的文件。
            KeyCode::Backspace | KeyCode::Delete => {}
            _ if ctrl || event.modifiers.contains(KeyModifiers::ALT) => {
                review.close();
                return false;
            }
            KeyCode::Esc | KeyCode::Char('q') => review.close(),
            KeyCode::Up | KeyCode::Char('k') => drop(review.scroll_by(-1)),
            KeyCode::Down | KeyCode::Char('j') => drop(review.scroll_by(1)),
            KeyCode::Char('v') => review.start_selecting(),
            KeyCode::Char('m') => review.toggle_message(),
            KeyCode::Left | KeyCode::Char('h') => review.scroll_sideways(-SIDEWAYS_STEP),
            KeyCode::Right | KeyCode::Char('l') => review.scroll_sideways(SIDEWAYS_STEP),
            KeyCode::PageUp | KeyCode::Char('b') => review.scroll_pages(-1),
            KeyCode::PageDown | KeyCode::Char(' ') => review.scroll_pages(1),
            KeyCode::Home | KeyCode::Char('g') => drop(review.scroll_by(isize::MIN)),
            KeyCode::End | KeyCode::Char('G') => drop(review.scroll_by(isize::MAX)),
            KeyCode::F(7) | KeyCode::Char('n') if !shift => review.step_hunk(1),
            KeyCode::F(7) | KeyCode::Char('p' | 'N') => review.step_hunk(-1),
            KeyCode::BackTab => review.step_file(-1),
            KeyCode::Tab => review.step_file(if shift { -1 } else { 1 }),
            KeyCode::Char('u') => self.undo_revert(),
            KeyCode::Char('r') => self.revert_in_review(),
            KeyCode::Enter => self.open_reviewed(),
            // 不小心按到的字不要打进后面的编辑器。
            KeyCode::Char(_) => {}
            _ => {
                review.close();
                return false;
            }
        }
        true
    }

    pub(in super::super) fn handle_review_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let at = Pos::from(event);
        let under = |area: Option<Rect>| area.filter(|area| area.contains(at));
        let is_click = event.kind == MouseEventKind::Down(MouseButton::Left);
        // 点代码就回到代码。
        if is_click && self.is_writing_note() {
            self.run_command(Command::FocusEditor);
        }
        if self.review.is_dragging() {
            match event.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    self.drag_in_review(at);
                    return EventResult::Consumed;
                }
                MouseEventKind::Up(_) => {
                    self.review.release();
                    return EventResult::Consumed;
                }
                _ => {}
            }
        }
        if let Some(list) = under(self.frame_layout.review_list) {
            let index = self.frame_layout.review_list_top + usize::from(at.y - list.y);
            if is_click && index < self.review.files().count() {
                self.review.show_file(index);
                return EventResult::Consumed;
            }
        }
        match event.kind {
            MouseEventKind::ScrollLeft => {
                self.review.scroll_sideways(-SIDEWAYS_STEP);
                return EventResult::Consumed;
            }
            MouseEventKind::ScrollRight => {
                self.review.scroll_sideways(SIDEWAYS_STEP);
                return EventResult::Consumed;
            }
            _ => {}
        }
        if self.scroll_by_event(ScrollTarget::Review, event) {
            return EventResult::Consumed;
        }

        let Some(body) = under(self.frame_layout.review_body) else {
            return EventResult::Ignored;
        };
        let index = self.review.top + usize::from(at.y - body.y);
        let row = self.review.rows.get(index).copied();
        // 最上面一行一直是文件名，除非那里是提交说明。
        let row = row.map(|row| match row.file().filter(|_| at.y == body.y) {
            Some(file) => ReviewRow::File(file),
            None => row,
        });
        let Some(row) = row else {
            return EventResult::Ignored;
        };
        let hunk = row.hunk().or(self.review.current);
        let changed = std::mem::replace(&mut self.review.current, hunk) != hunk;
        if is_click {
            let mut marks = self.frame_layout.review_notes.iter();
            if let Some(&(_, id)) = marks.find(|(mark, _)| *mark == at) {
                self.dispatch_note(NoteAction::Open(id));
                return EventResult::Consumed;
            }
            let line = Rect::new(body.x, at.y, body.w, 1);
            match row {
                ReviewRow::File(file) => self.review.toggle_file(file),
                ReviewRow::Gap { file, line, .. } => self.review.expand(file, line),
                ReviewRow::Line { file, .. } => {
                    let above = index.checked_sub(1).and_then(|i| self.review.rows.get(i));
                    // 上面那行被文件名盖着，按钮就画在这一行。
                    let is_top = index == self.review.top + 1;
                    let is_first = row.hunk().is_some()
                        && (is_top || above.and_then(|row| row.hunk()) != row.hunk());
                    let change = self.review.file(file).change;
                    let is_read_only = self.review.is_of_commit();
                    match review_button_at(change, is_read_only, line, at.x) {
                        Some(ReviewButton::Note) if is_first => {
                            self.review.keep_selection_here();
                            self.note_in_review();
                        }
                        Some(ReviewButton::Open) if is_first => self.open_reviewed(),
                        Some(ReviewButton::Revert) if is_first => self.revert_in_review(),
                        _ => self.review.press(index, review_side_at(line, at.x)),
                    }
                }
                ReviewRow::About(0) => self.review.toggle_message(),
                ReviewRow::Blank | ReviewRow::About(_) | ReviewRow::Note(_) => {}
            }
        }
        match changed || is_click {
            true => EventResult::Consumed,
            false => EventResult::Ignored,
        }
    }

    /// 拖着选行；拖出上下边就接着滚。
    fn drag_in_review(&mut self, at: Pos) {
        let Some(body) = self.frame_layout.review_body else {
            return;
        };
        if at.y <= body.y {
            self.review.scroll_by(-1);
        } else if at.y >= body.bottom() {
            self.review.scroll_by(1);
        }
        let row = self
            .review
            .row_on_screen(at.y.saturating_sub(body.y).into());
        self.review.drag_to(row);
    }

    /// 在编辑器里打开正在看的地方。
    fn open_reviewed(&mut self) {
        let place = match self.review.current_hunk() {
            Some((file, hunk)) => (file.path.clone(), file.change, hunk.new.start),
            None => match self.review.file_at_top() {
                Some(index) => {
                    let file = self.review.file(index);
                    (file.path.clone(), file.change, 0)
                }
                None => return,
            },
        };
        let (path, change, line) = place;
        if change == FileChange::Deleted {
            let text = match self.review.is_of_commit() {
                true => "This commit deleted this file",
                false => "This file was deleted; press r to bring it back",
            };
            self.notify(text.to_string());
            return;
        }
        self.review.close();
        self.dispatch_kernel(KernelAction::OpenAt { path, line });
    }

    /// 把正在看的这处改动换回上次提交的样子。
    fn revert_in_review(&mut self) {
        // 收起来的先展开给人看，再按一次才换。
        if self.review.unfold_current() {
            return;
        }
        let Some((file, _)) = self.review.current_hunk() else {
            return;
        };
        match file.change {
            FileChange::Added => {
                let text = "This file is new; delete it in the file tree if you do not want it";
                self.notify(text.to_string());
            }
            FileChange::Deleted => {
                let (path, label) = (file.path.clone(), file.label.clone());
                let was_executable = file.was_executable;
                let text = file.diff.as_ref().map(|diff| diff.old.to_string());
                match restore_file(&path, &text.unwrap_or_default(), was_executable) {
                    Ok(()) => self.notify(format!("Restored {label}")),
                    Err(error) => self.notify(format!("Could not restore {label}: {error}")),
                }
                self.review.refresh_soon();
            }
            FileChange::Modified | FileChange::Renamed => {
                let Some(revert) = self.review.revert_of_current() else {
                    return;
                };
                let path = revert.path.clone();
                self.review.pending_revert = Some(revert);
                if !self.apply_pending_revert() {
                    self.runtime.load_file(path);
                }
            }
        }
    }

    /// 文件已经打开时撤回它的改动，这样在编辑器里还能撤销。返回文件是不是打开着。
    pub(in super::super) fn apply_pending_revert(&mut self) -> bool {
        let Some(path) = self
            .review
            .pending_revert
            .as_ref()
            .map(|revert| &revert.path)
        else {
            return false;
        };
        let Some(index) = self.store.state().editor.find_tab(path) else {
            return false;
        };
        let Some(Revert { expected, edit, .. }) = self.review.pending_revert.take() else {
            return false;
        };
        self.dispatch_editor(EditorAction::SetActiveTab { index });
        self.review.refresh_soon();
        let Some(tab) = self.active_editor_tab() else {
            return true;
        };
        if *tab.buffer.rope() != expected {
            self.notify("This file has just changed, please look again".to_string());
            return true;
        }
        let (tab_id, was_saved) = (tab.id, !tab.dirty);
        let edits = vec![edit];
        self.dispatch_editor(EditorAction::ReplaceRanges { tab_id, edits });
        // 本来没有未保存的修改，就把撤回的结果也存好。
        if was_saved {
            self.dispatch_kernel(KernelAction::SaveAsIs(tab_id));
        }
        self.review.reverted.push((tab_id, was_saved));
        self.notify("Reverted, press u to undo".to_string());
        true
    }

    /// 撤销上一次撤回。
    fn undo_revert(&mut self) {
        let Some((tab_id, was_saved)) = self.review.reverted.pop() else {
            return;
        };
        let mut tabs = self.store.state().editor.pane.tabs.iter();
        let Some(index) = tabs.position(|tab| tab.id == tab_id) else {
            return;
        };
        self.dispatch_editor(EditorAction::SetActiveTab { index });
        self.run_command(Command::Undo);
        if was_saved {
            self.dispatch_kernel(KernelAction::SaveAsIs(tab_id));
        }
        self.review.refresh_soon();
    }
}

/// 把删掉的文件写回来。已经又有了同名文件时不动它。
fn restore_file(path: &Path, text: &str, is_executable: bool) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut file = std::fs::File::create_new(path)?;
    file.write_all(text.as_bytes())?;
    if is_executable {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(PermissionsExt::from_mode(0o755))?;
    }
    Ok(())
}
