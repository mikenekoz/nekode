use crate::core::Command;
use crate::kernel::completion::{rules_for, CodeContext};
use crate::kernel::lsp_registry::is_lsp_source_path;
use crate::kernel::services::ports::LspCompletionTriggerContext;
use crate::kernel::Effect;

use super::intel::completion::refresh_completion_items;
use super::intel::signature_help::{is_in_call, triggers_signature_help};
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

    /// 复制代码时带上文件和行号，贴给别人或 AI 就知道是哪一段。
    pub(super) fn copy_with_location(&mut self) -> DispatchResult {
        let Some(tab) = self.state.active_tab() else {
            return DispatchResult::changed(false);
        };
        let file = tab.path.as_deref();
        let file = file.map_or_else(|| tab.title.clone(), |path| self.state.relative_label(path));
        let (places, texts): (Vec<_>, Vec<_>) = tab.lines_with_location(&file).into_iter().unzip();
        let notice = match places.as_slice() {
            [place] => format!("Copied {place}"),
            places => format!("Copied {} places in {file}", places.len()),
        };
        let mut result = self.set_notice(notice, false);
        result.effects = vec![Effect::SetClipboardText(texts.join("\n"))];
        result
    }

    // 下面两个函数在每次按键时运行。语法树只在 `CodeContext::at_cursor` 里查一次；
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
        let at = CodeContext::at_cursor(tab);

        let source_path = tab.path.as_deref().filter(|path| is_lsp_source_path(path));
        let capabilities = source_path.and_then(|path| self.state.lsp_capabilities(path));
        let should_complete = source_path.is_some()
            && capabilities.is_none_or(|c| c.completion)
            && rules_for(tab.language()).is_triggered_by(
                ch,
                &at,
                capabilities.map_or(&[], |c| c.completion_triggers.as_slice()),
            );
        // 逗号在参数列表里很常见，签名提示没开着时不为它弹出来。
        let had_signature = self.state.ui.signature_help.is_active();
        let should_show_signature = source_path.is_some()
            && capabilities.is_none_or(|c| c.signature_help)
            && (ch != ',' || had_signature)
            && triggers_signature_help(
                ch,
                capabilities.map_or(&[], |c| c.signature_help_triggers.as_slice()),
            );
        let keeps_signature =
            ch != ')' && (should_show_signature || had_signature) && is_in_call(&at);

        if should_complete {
            if let Some(target) = self.lsp_target(|c| c.completion) {
                self.state.ui.hover.clear();
                self.state.ui.completion.close();
                let trigger = LspCompletionTriggerContext::trigger_character(ch);
                result
                    .effects
                    .push(self.request_completion(target, trigger));
                result.state_changed = true;
            }
        } else {
            let completion = &mut self.state.ui.completion;
            let request = completion.request.as_ref();
            if request.is_some_and(|request| request.tab(&self.state.editor).is_some()) {
                result.state_changed |=
                    refresh_completion_items(completion, &at, &mut result.effects);
            }
        }

        if !keeps_signature {
            result.state_changed |= self.state.ui.signature_help.close();
        } else if should_show_signature {
            result.effects.extend(self.request_signature_help());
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
        let request = completion.request.as_ref();
        let request = request.or(completion.pending_request.as_ref());
        let is_completing =
            request.is_some_and(|request| request.tab(&self.state.editor).is_some());
        if !is_completing && !signature_help.is_active() {
            return result;
        }

        let at = CodeContext::at_cursor(tab);
        if is_completing {
            result.state_changed |= if rules_for(tab.language()).completes_at(&at) {
                refresh_completion_items(completion, &at, &mut result.effects)
            } else {
                completion.close()
            };
        }
        if signature_help.is_active() && !is_in_call(&at) {
            result.state_changed |= signature_help.close();
        }
        result
    }
}
