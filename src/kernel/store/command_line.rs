//! 底部 `:` 命令行的开关、选择和执行。

use super::DispatchResult;
use crate::core::Command;
use crate::kernel::command_line::CommandLineState;
use crate::kernel::FocusTarget;

impl super::Store {
    pub(super) fn reduce_command_line(&mut self, command: Command) -> DispatchResult {
        if command == Command::OpenCommandLine {
            self.state.ui.command_line = CommandLineState::open();
            self.state.ui.focus = FocusTarget::CommandLine;
            return DispatchResult::changed(true);
        }
        let line = &mut self.state.ui.command_line;
        if !line.active {
            return DispatchResult::changed(false);
        }
        let changed = match command {
            Command::CommandLineMoveUp => line.move_selection(-1),
            Command::CommandLineMoveDown => line.move_selection(1),
            // 空行退格关闭命令行（vim 习惯）。
            Command::CommandLineBackspace => line.backspace() || self.close_command_line(),
            Command::CommandLineClose => self.close_command_line(),
            Command::CommandLineConfirm => return self.run_command_line(),
            _ => unreachable!("not a command line command"),
        };
        DispatchResult::changed(changed)
    }

    /// 关掉命令行，焦点回到编辑区。
    pub(super) fn close_command_line(&mut self) -> bool {
        let line = std::mem::take(&mut self.state.ui.command_line);
        if self.state.ui.focus == FocusTarget::CommandLine {
            self.state.ui.focus = FocusTarget::Editor;
        }
        line.active
    }

    /// 执行选中的候选；没有候选时把输入当作命令名。
    pub(super) fn run_command_line(&mut self) -> DispatchResult {
        let mut line = std::mem::take(&mut self.state.ui.command_line);
        self.close_command_line();
        let input = line.input.trim();
        let command = if line.selected < line.matches.len() {
            line.matches.swap_remove(line.selected).command
        } else {
            Command::from_name(input)
        };
        let mut result = match command {
            Command::Custom(name) => self.show_notice(format!("No such command: {name}")),
            command => self.dispatch_command(command),
        };
        result.state_changed = true;
        result
    }
}
