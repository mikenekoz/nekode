//! 底部 `:` 命令行的开关、选择和执行。

use super::DispatchResult;
use crate::core::Command;
use crate::kernel::command_line::{Choice, CommandLineState};
use crate::kernel::{ex, Effect, FocusTarget};

/// 记住多少条执行过的命令。
const MAX_HISTORY: usize = 200;

impl super::Store {
    pub(super) fn reduce_command_line(&mut self, command: Command) -> DispatchResult {
        if command == Command::OpenCommandLine {
            return self.open_command_line(CommandLineState::open());
        }
        let ui = &mut self.state.ui;
        let line = &mut ui.command_line;
        if !line.active {
            return DispatchResult::changed(false);
        }
        match command {
            // 命令列表里上下选，vim 的命令行里翻历史。
            Command::CommandLineMoveUp | Command::CommandLineMoveDown if line.is_vim => {
                let older = command == Command::CommandLineMoveUp;
                let changed = line.recall(&ui.command_history, older);
                self.follow_command_line(changed)
            }
            Command::CommandLineMoveUp => DispatchResult::changed(line.move_selection(-1)),
            Command::CommandLineMoveDown => DispatchResult::changed(line.move_selection(1)),
            Command::CommandLineComplete => self.edit_command_line(|line| line.complete(1)),
            Command::CommandLineCompletePrevious => {
                self.edit_command_line(|line| line.complete(-1))
            }
            Command::CommandLineCursorLeft => DispatchResult::changed(line.move_left()),
            Command::CommandLineCursorRight => DispatchResult::changed(line.move_right()),
            Command::CommandLineCursorHome => DispatchResult::changed(line.move_to_start()),
            Command::CommandLineCursorEnd => DispatchResult::changed(line.move_to_end()),
            Command::CommandLineDeleteForward => {
                self.edit_command_line(CommandLineState::delete_forward)
            }
            Command::CommandLineDeleteToStart => {
                self.edit_command_line(CommandLineState::delete_to_start)
            }
            // 空行退格关闭命令行（vim 习惯）。
            Command::CommandLineBackspace if line.input.is_empty() => {
                DispatchResult::changed(self.close_command_line())
            }
            Command::CommandLineBackspace => self.edit_command_line(CommandLineState::backspace),
            Command::CommandLineClose => DispatchResult::changed(self.close_command_line()),
            Command::CommandLineConfirm => self.run_command_line(),
            _ => unreachable!("not a command line command"),
        }
    }

    pub(super) fn open_command_line(&mut self, line: CommandLineState) -> DispatchResult {
        self.state.ui.command_line = line;
        self.state.ui.focus = FocusTarget::CommandLine;
        self.follow_command_line(true)
    }

    pub(super) fn edit_command_line(
        &mut self,
        edit: impl FnOnce(&mut CommandLineState) -> bool,
    ) -> DispatchResult {
        let line = &mut self.state.ui.command_line;
        let changed = line.active && edit(line);
        self.follow_command_line(changed)
    }

    /// 输入变了：正在写路径就看看那个文件夹里有什么，正在写替换就预览。
    fn follow_command_line(&mut self, changed: bool) -> DispatchResult {
        let mut result = DispatchResult::changed(changed);
        if changed {
            self.preview_ex();
            let line = &self.state.ui.command_line;
            if let Some(typed) = line.folder_being_typed().filter(|_| line.needs_folder()) {
                let typed = typed.to_string();
                let path = self.resolve_path(&typed.replace("\\ ", " "));
                result.effects.push(Effect::ListFolder { typed, path });
            }
        }
        result
    }

    /// 关掉命令行，焦点回到编辑区。
    pub(super) fn close_command_line(&mut self) -> bool {
        let line = std::mem::take(&mut self.state.ui.command_line);
        if self.state.ui.focus == FocusTarget::CommandLine {
            self.state.ui.focus = FocusTarget::Editor;
        }
        line.active && {
            self.preview_ex();
            true
        }
    }

    /// 执行选中的候选，没有选就执行输入的内容。
    pub(super) fn run_command_line(&mut self) -> DispatchResult {
        if self.state.ui.command_line.enter_folder() {
            return self.follow_command_line(true);
        }
        let line = self.state.ui.command_line.clone();
        self.close_command_line();
        let input = match line.chosen() {
            Some(Choice::Fill(text)) => text,
            _ => &line.input,
        };
        let is_found = matches!(line.chosen(), Some(Choice::Run(_)));
        let history = &mut self.state.ui.command_history;
        // 只记能再执行一遍的，筛选命令列表时打的几个字母不算。
        if !input.trim().is_empty() && (!is_found || ex::parse(input).is_ok()) {
            history.retain(|old| old != input);
            history.push(input.clone());
            let extra = history.len().saturating_sub(MAX_HISTORY);
            history.drain(..extra);
        }
        let mut result = match line.chosen() {
            Some(Choice::Run(command)) => self.dispatch_command(command.clone()),
            _ if input.trim().is_empty() => DispatchResult::changed(true),
            _ => self.run_ex_line(input),
        };
        result.state_changed = true;
        result
    }
}
