use crate::kernel::services::ports::lsp::char_at_position;
use crate::kernel::services::ports::{LspTextEdit, LspWorkspaceEdit, LspWorkspaceFileEdit};
use crate::kernel::{Action, Effect};

use super::intel::completion::{
    adjust_completion_multiline_indentation, apply_completion_insertion_cursor,
    completion_replace_range, CompletionInsertion,
};
use super::DispatchResult;

impl super::Store {
    pub(super) fn reduce_completion_action(&mut self, action: Action) -> DispatchResult {
        match action {
            Action::CompletionClose => {
                let had = self.state.ui.completion.close();
                DispatchResult::changed(had)
            }
            Action::CompletionMoveSelection { delta } => {
                let completion = &mut self.state.ui.completion;
                if !completion.visible || completion.visible_len() == 0 {
                    return DispatchResult::changed(false);
                }
                let len = completion.visible_len() as isize;
                let next = (completion.selected as isize + delta).rem_euclid(len) as usize;
                if next == completion.selected {
                    return DispatchResult::changed(false);
                }
                completion.selected = next;
                completion.selection_locked = true;
                DispatchResult {
                    effects: Vec::from_iter(completion.resolve_selected()),
                    state_changed: true,
                }
            }
            Action::CompletionConfirm => self.confirm_completion(),
            _ => unreachable!("non-completion action passed to reduce_completion_action"),
        }
    }

    fn confirm_completion(&mut self) -> DispatchResult {
        let completion = &self.state.ui.completion;
        if !completion.visible || completion.visible_len() == 0 {
            return DispatchResult::changed(false);
        }
        let Some(entry) = completion.selected_item().cloned() else {
            return DispatchResult::changed(false);
        };
        let request = completion.request.clone();
        let tab = request.as_ref().and_then(|request| {
            let tab = self.state.editor.pane(request.pane)?.active_tab()?;
            (tab.path.as_ref() == Some(&request.path)).then_some(tab)
        });
        let Some((request, tab)) = request.as_ref().zip(tab) else {
            return DispatchResult::changed(self.state.ui.completion.close());
        };

        if let Some(language) = tab.language() {
            self.completion_ranker
                .record(language, &entry.label, entry.kind);
        }

        let encoding = self.state.lsp_position_encoding(&request.path);
        let range = completion_replace_range(tab, request.version, &entry.commit.replace, encoding);
        let insertion = adjust_completion_multiline_indentation(
            tab,
            char_at_position(tab.buffer.rope(), range.start, encoding),
            CompletionInsertion::from_plan(entry.commit.insert),
        );
        self.state.ui.completion.close();

        let mut edits = entry.commit.additional_edits;
        edits.push(LspTextEdit {
            range,
            new_text: insertion.text.clone(),
        });
        let mut effects = Vec::new();
        self.apply_workspace_edit(
            LspWorkspaceEdit {
                changes: vec![LspWorkspaceFileEdit {
                    path: request.path.clone(),
                    edits,
                }],
                ..Default::default()
            },
            &mut effects,
        );

        let tab_size = self.state.editor.config.tab_size;
        let tab = self
            .state
            .editor
            .pane_mut(request.pane)
            .and_then(|pane| pane.active_tab_mut());
        if let Some(tab) = tab {
            apply_completion_insertion_cursor(tab, &insertion, tab_size);
        }

        if let Some(command) = entry.commit.command {
            effects.push(Effect::LspExecuteCommand {
                command: command.command,
                arguments: command.arguments,
            });
        }
        DispatchResult {
            effects,
            state_changed: true,
        }
    }
}
