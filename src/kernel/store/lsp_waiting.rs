//! 服务器还在加载工程时问的跳转和引用：先记下，能答了再替用户问一遍。

use super::DispatchResult;
use crate::core::Command;
use crate::kernel::services::ports::LspClientKey;
use crate::kernel::state::WaitingQuestion;

impl super::Store {
    /// 新的问题顶替旧的。已经加载完就不用等，答什么就是什么。
    pub(super) fn wait_if_loading(&mut self, command: &Command) {
        if matches!(command, Command::LspDefinition | Command::LspReferences) {
            let question = self.question(command.clone());
            self.state.lsp.waiting = question.filter(|asked| self.is_loading(&asked.server));
        }
    }

    fn question(&self, command: Command) -> Option<WaitingQuestion> {
        let target = self.lsp_target(|_| true)?;
        Some(WaitingQuestion {
            command,
            server: self.state.lsp_client_key(&target.path)?,
            cursor: self.state.active_tab()?.buffer.cursor(),
            request: target.popup_request(),
            is_unanswered: false,
        })
    }

    fn is_loading(&self, server: &LspClientKey) -> bool {
        let status = self.state.lsp.server_status.get(server);
        status.is_some_and(|status| !status.knows_the_project())
    }

    /// 没答上来，等服务器有进展。
    pub(super) fn keep_waiting(&mut self, command: Command) -> DispatchResult {
        let waiting = self.state.lsp.waiting.take();
        let waiting = waiting.or_else(|| self.question(command));
        self.state.lsp.waiting = waiting.map(|question| WaitingQuestion {
            is_unanswered: true,
            ..question
        });
        DispatchResult::changed(true)
    }

    /// `server` 有了进展，把它没答上来的再问一遍。
    pub(super) fn ask_waiting(&mut self, server: &LspClientKey) -> DispatchResult {
        let waiting = self.state.lsp.waiting.as_ref();
        let Some(waiting) = waiting.filter(|question| question.server == *server) else {
            return DispatchResult::changed(false);
        };
        // 正在答的那次，加载完之后的答案就是准的，不用再等。
        if !waiting.is_unanswered && self.is_loading(server) {
            return DispatchResult::changed(false);
        }
        let wanted = self.state.awaited_question();
        let wanted = wanted.filter(|question| question.is_unanswered);
        let command = wanted.map(|question| question.command.clone());
        self.state.lsp.waiting = None;
        match command {
            Some(command) => self.reduce_lsp_command(command),
            None => DispatchResult::changed(true),
        }
    }

    /// `server` 停了，不会再答。
    pub(super) fn stop_waiting(&mut self, server: &LspClientKey) {
        self.state
            .lsp
            .waiting
            .take_if(|question| question.server == *server);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/lsp_waiting.rs"]
mod tests;
