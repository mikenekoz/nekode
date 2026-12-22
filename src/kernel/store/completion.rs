use crate::kernel::services::ports::lsp::char_edits;
use crate::kernel::{Action, EditorAction, Effect};

use super::intel::completion::completion_replace_range;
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
        let item = completion.selected_item().filter(|_| completion.visible);
        let Some(item) = item.cloned() else {
            return DispatchResult::changed(false);
        };
        let request = completion.request.clone();
        let tab = request
            .as_ref()
            .and_then(|request| request.tab(&self.state.editor));
        let Some((request, tab)) = request.as_ref().zip(tab) else {
            return DispatchResult::changed(self.state.ui.completion.close());
        };

        if let Some(language) = tab.language() {
            self.completion_ranker
                .record(language, &item.raw.label, item.raw.kind);
        }

        let encoding = self.state.lsp_position_encoding(&request.path);
        let range = completion_replace_range(tab, request.version, &item.raw, encoding);
        let action = EditorAction::InsertSnippet {
            tab_id: tab.id,
            snippet: item.insertion.placed(
                &tab.line_indent_before(range.start),
                tab.buffer.line_break(),
                tab.indent_unit(),
            ),
            range,
            others: char_edits(tab.buffer.rope(), &item.raw.additional_text_edits, encoding),
        };
        self.state.ui.completion.close();
        let (_, mut effects) = self.state.editor.dispatch_action(action);
        if let Some(command) = item.raw.command {
            effects.push(Effect::LspExecuteCommand {
                path: request.path.clone(),
                command,
            });
        }
        DispatchResult {
            effects,
            state_changed: true,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/completion_popup.rs"]
mod tests;
