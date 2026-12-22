//! 跳转到文件里的某个位置，以及在跳转过的位置之间来回。

use super::util::find_open_tab;
use super::DispatchResult;
use crate::kernel::jumps::Place;
use crate::kernel::services::ports::lsp::char_at_position;
use crate::kernel::services::ports::LspPosition;
use crate::kernel::state::{EditorTarget, PendingEditorNavigation};
use crate::kernel::{EditorAction, Effect, FocusTarget};
use std::path::{Path, PathBuf};

impl super::Store {
    /// 跳到 `path` 的某个位置，没有给位置就只打开文件。现在的位置记下来，以便后退。
    pub(super) fn jump_to(
        &mut self,
        path: PathBuf,
        target: Option<EditorTarget>,
    ) -> DispatchResult {
        if let Some(here) = self.here() {
            self.state.jumps.leave(here);
        }
        self.go_to(path, target)
    }

    /// 去列表里选中的地方。审阅开着就收起来，不然会挡住。
    pub(super) fn open_from_list(
        &mut self,
        path: PathBuf,
        target: Option<EditorTarget>,
    ) -> DispatchResult {
        let mut result = self.jump_to(path, target);
        result.effects.push(Effect::CloseReview);
        result
    }

    /// 跳到当前文件的某一行，从 0 数起。
    pub(super) fn jump_to_line(&mut self, line: usize, column: Option<usize>) -> DispatchResult {
        match self.active_path() {
            Some(path) => self.jump_to(path, Some(EditorTarget::Line { line, column })),
            None => DispatchResult::changed(false),
        }
    }

    pub(super) fn go_to_change(&mut self, forward: bool) -> DispatchResult {
        let next = self
            .state
            .active_tab()
            .and_then(|tab| tab.next_change(tab.buffer.cursor().0, forward));
        match next {
            Some(line) => self.jump_to_line(line, None),
            None => self.show_notice("No changes since the last commit".to_string()),
        }
    }

    pub(super) fn step_jump(&mut self, backward: bool) -> DispatchResult {
        let here = self.here();
        let Some(place) = self.state.jumps.step(backward, here) else {
            return DispatchResult::changed(false);
        };
        let target = EditorTarget::Line {
            line: place.line,
            column: Some(place.column),
        };
        self.go_to(place.path, Some(target))
    }

    pub(super) fn active_path(&self) -> Option<PathBuf> {
        self.state.active_tab()?.path.clone()
    }

    pub(super) fn here(&self) -> Option<Place> {
        let (line, column) = self.state.active_tab()?.buffer.cursor();
        let path = self.active_path()?;
        Some(Place { path, line, column })
    }

    fn go_to(&mut self, path: PathBuf, target: Option<EditorTarget>) -> DispatchResult {
        let pane = self.state.ui.editor_layout.active_pane;
        let focus_changed = self.state.ui.focus != FocusTarget::Editor;
        self.state.ui.focus = FocusTarget::Editor;

        let Some((pane, index)) = find_open_tab(&self.state.editor, pane, &path) else {
            self.state.ui.pending_editor_nav = target.map(|target| PendingEditorNavigation {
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
        if let Some(target) = target {
            let (changed, effects) = self.goto(pane, &path, target);
            result.state_changed |= changed;
            result.effects.extend(effects);
        }
        result.state_changed |= focus_changed;
        result
    }

    /// 把当前标签页（就是 `path`）的光标移到目标处。
    pub(super) fn goto(
        &mut self,
        pane: usize,
        path: &Path,
        target: EditorTarget,
    ) -> (bool, Vec<Effect>) {
        let encoding = self.state.lsp_position_encoding(path);
        let Some(tab) = self.state.editor.pane(pane).and_then(|p| p.active_tab()) else {
            return (false, Vec::new());
        };
        let rope = tab.buffer.rope();
        let byte_offset = match target {
            EditorTarget::ByteOffset(offset) => offset,
            EditorTarget::Found(place) => place.locate(&rope.to_string()),
            EditorTarget::Line { line, column } => {
                // 文件可能已经比记下位置的时候短了。
                let line = line.min(rope.len_lines() - 1);
                let is_indent = |ch: &char| matches!(ch, ' ' | '\t');
                let indent = || rope.line(line).chars().take_while(is_indent).count();
                let column = column.unwrap_or_else(indent);
                rope.char_to_byte(tab.buffer.pos_to_char((line, column)))
            }
            EditorTarget::Lsp { line, column } => {
                let position = LspPosition {
                    line,
                    character: column,
                };
                rope.char_to_byte(char_at_position(rope, position, encoding))
            }
        };
        self.state
            .editor
            .dispatch_action(EditorAction::GotoByteOffset { pane, byte_offset })
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/navigation.rs"]
mod tests;
