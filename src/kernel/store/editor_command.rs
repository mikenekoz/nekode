use crate::core::Command;
use crate::kernel::language::{adapter::adapter_for_tab, LanguageRuntimeContext};
use crate::kernel::lsp_registry::is_lsp_source_path;
use crate::kernel::services::ports::LspCompletionTriggerContext;
use crate::kernel::state::{SignatureHelpPopupState, SignatureHelpRequestContext};
use crate::kernel::Effect;

use super::intel::completion::refresh_completion_items;
use super::DispatchResult;

impl super::Store {
    pub(super) fn reduce_editor_command(&mut self, command: Command) -> DispatchResult {
        let pane = self.state.ui.editor_layout.active_pane;
        match command {
            // 界面层把它翻译成具体路径，再派发 `Action::OpenPath`。
            Command::OpenFile => DispatchResult::changed(false),
            Command::InsertChar(ch) => self.insert_char(pane, ch),
            cmd @ (Command::DeleteBackward | Command::DeleteForward | Command::DeleteSelection) => {
                self.delete(pane, cmd)
            }
            cmd => {
                let mut result: DispatchResult = self.state.editor.apply_command(pane, cmd).into();
                result.state_changed |= self.reconcile_signature_help_visibility();
                result
            }
        }
    }

    // 下面两个函数在每次按键时运行。语法树只查一次，结果装在 `runtime` 里供所有判断共用；
    // 服务器能力要沿目录查找工程根，也只查一次。

    fn insert_char(&mut self, pane: usize, ch: char) -> DispatchResult {
        let mut result: DispatchResult = self
            .state
            .editor
            .apply_command(pane, Command::InsertChar(ch))
            .into();
        let Some(tab) = self.state.editor.pane(pane).and_then(|p| p.active_tab()) else {
            return result;
        };
        let adapter = adapter_for_tab(tab);
        let interaction = adapter.interaction();
        let syntax = adapter.syntax().syntax_facts(tab);
        let runtime = LanguageRuntimeContext::new(tab.language(), tab, syntax.clone());

        let source_path = tab.path.as_deref().filter(|path| is_lsp_source_path(path));
        let capabilities = source_path.and_then(|path| self.state.lsp_capabilities(path));
        let should_complete = source_path.is_some()
            && capabilities.is_none_or(|c| c.completion)
            && interaction.completion_triggered_by_insert(
                &runtime,
                ch,
                capabilities.map_or(&[], |c| c.completion_triggers.as_slice()),
            );
        // 逗号在参数列表里很常见，签名提示没开着时不为它弹出来。
        let should_show_signature = source_path.is_some()
            && capabilities.is_none_or(|c| c.signature_help)
            && (ch != ',' || self.state.ui.signature_help.is_active())
            && interaction.signature_help_triggered(
                &runtime,
                ch,
                capabilities.map_or(&[], |c| c.signature_help_triggers.as_slice()),
            );
        let closes_signature = interaction.signature_help_closed_by(ch);
        let keeps_signature = (should_show_signature || self.state.ui.signature_help.is_active())
            && interaction.signature_help_should_keep_open(&runtime);

        if should_complete {
            if let Some(target) = self.lsp_target(|c| c.completion) {
                self.state.ui.hover.clear();
                self.state.ui.completion.close();
                let trigger = LspCompletionTriggerContext::trigger_character(ch);
                let request = self.request_completion(target, trigger, Some(syntax));
                result.effects.push(request);
                result.state_changed = true;
            }
        } else {
            let completion = &mut self.state.ui.completion;
            let in_session = completion.request.as_ref().is_some_and(|request| {
                request.pane == pane && tab.path.as_ref() == Some(&request.path)
            });
            if in_session {
                result.state_changed |= refresh_completion_items(
                    completion,
                    &runtime,
                    interaction,
                    &mut result.effects,
                );
            }
        }

        if closes_signature {
            result.state_changed |= self.state.ui.signature_help.close();
        }
        if should_show_signature {
            if let Some(target) = self.lsp_target(|c| c.signature_help) {
                self.state.ui.signature_help = SignatureHelpPopupState {
                    request: Some(SignatureHelpRequestContext {
                        pane: target.pane,
                        path: target.path.clone(),
                        version: target.version,
                    }),
                    ..Default::default()
                };
                result.effects.push(Effect::LspSignatureHelpRequest {
                    path: target.path,
                    position: target.position,
                });
                result.state_changed = true;
            }
        }
        if !keeps_signature {
            result.state_changed |= self.state.ui.signature_help.close();
        }
        result
    }

    fn delete(&mut self, pane: usize, command: Command) -> DispatchResult {
        let mut result: DispatchResult = self.state.editor.apply_command(pane, command).into();
        let Some(tab) = self.state.editor.pane(pane).and_then(|p| p.active_tab()) else {
            return result;
        };
        let signature_help = &mut self.state.ui.signature_help;
        let completion = &mut self.state.ui.completion;
        let in_session = completion
            .request
            .as_ref()
            .or(completion.pending_request.as_ref())
            .is_some_and(|request| {
                request.pane == pane && tab.path.as_ref() == Some(&request.path)
            });
        if !in_session && !signature_help.is_active() {
            return result;
        }

        let adapter = adapter_for_tab(tab);
        let interaction = adapter.interaction();
        let syntax = adapter.syntax().syntax_facts(tab);
        let runtime = LanguageRuntimeContext::new(tab.language(), tab, syntax);
        if in_session {
            result.state_changed |= if interaction.completion_should_keep_open(&runtime) {
                refresh_completion_items(completion, &runtime, interaction, &mut result.effects)
            } else {
                completion.close()
            };
        }
        if !interaction.signature_help_should_keep_open(&runtime) {
            result.state_changed |= signature_help.close();
        }
        result
    }
}
