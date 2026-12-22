//! vim 模式里要动用编辑区以外的东西的动作：命令行、跳转记录、语言服务器、提示。

use super::DispatchResult;
use crate::core::edit::{Edit, Motion, Operator};
use crate::core::vim::{VimCommand, VimMode};
use crate::core::Command;
use crate::kernel::command_line::CommandLineState;
use crate::kernel::EditorAction;
use std::ops::RangeInclusive;

impl super::Store {
    pub(super) fn vim_mode(&self) -> Option<VimMode> {
        let pane = self.state.ui.editor_layout.active_pane;
        self.state.editor.vim_mode(pane)
    }

    pub(super) fn reduce_vim(&mut self, command: VimCommand) -> DispatchResult {
        match command {
            VimCommand::CommandLine { rows } => {
                let input = match (self.vim_mode(), rows) {
                    (Some(VimMode::Visual(_)), _) => "'<,'>".to_string(),
                    (_, Some(rows)) if rows > 1 => format!(".,.+{}", rows - 1),
                    (_, Some(_)) => ".".to_string(),
                    (_, None) => String::new(),
                };
                if matches!(self.vim_mode(), Some(VimMode::Visual(_))) {
                    self.reduce_editor_command(Command::Vim(VimCommand::Escape));
                }
                self.open_command_line(CommandLineState::open_vim(input))
            }
            VimCommand::Play {
                register: ':',
                count,
            } => {
                let mut result = DispatchResult::changed(false);
                let Some(line) = self.state.ui.last_ex_line.clone() else {
                    return result;
                };
                for _ in 0..count {
                    let next = self.run_ex_line(&line);
                    result.state_changed |= next.state_changed;
                    result.effects.extend(next.effects);
                    if self.state.editor.vim.failed {
                        break;
                    }
                }
                result
            }
            command => self.reduce_editor_command(Command::Vim(command)),
        }
    }

    /// 走得远的移动：先记下现在的位置，好用后退键回来。找不到时说一声。
    pub(super) fn move_far(&mut self, command: Command) -> DispatchResult {
        let here = self.here();
        let mut result = self.reduce_editor_command(command.clone());
        let pane = self.state.ui.editor_layout.active_pane;
        let searches = match command {
            Command::Move(motion, _) | Command::Select(motion, _) => {
                matches!(motion, Motion::Search { .. } | Motion::WordAtCaret { .. })
            }
            _ => true,
        };
        let bar = self.state.editor.pane(pane).map(|pane| &pane.search_bar);
        if let Some(bar) = bar.filter(|bar| searches && bar.matches.is_empty()) {
            let message = match (&bar.last_error, bar.query.pattern.as_str()) {
                (Some(error), _) => error.clone(),
                (None, "") => "Nothing was searched for yet".to_string(),
                (None, pattern) => format!("Not found: {pattern}"),
            };
            result.state_changed |= self.set_notice(message, true).state_changed;
        }
        if let Some(here) = here.filter(|here| self.here().is_some_and(|now| now != *here)) {
            self.state.jumps.leave(here);
        }
        result
    }

    /// `=`：交给语言服务器排版碰到的几行。
    pub(super) fn format_touched(&mut self, edit: Edit) -> DispatchResult {
        let pane = self.state.ui.editor_layout.active_pane;
        let Some(rows) = self.state.editor.rows_touched(pane, &edit) else {
            return DispatchResult::changed(false);
        };
        let mut result = self.format_rows(rows);
        if matches!(self.vim_mode(), Some(VimMode::Visual(_))) {
            let left = self.reduce_editor_command(Command::Vim(VimCommand::Escape));
            result.state_changed |= left.state_changed;
        }
        result
    }

    pub(super) fn format_rows(&mut self, rows: RangeInclusive<usize>) -> DispatchResult {
        let Some(tab) = self.state.active_tab() else {
            return DispatchResult::changed(false);
        };
        if rows == (0..=tab.last_row()) {
            return self.dispatch_command(Command::LspFormat);
        }
        if let Some(reason) = self.why_unavailable(&Command::LspFormatSelection) {
            return self.show_notice(reason);
        }
        match self.format_rows_request(rows) {
            Some(request) => request.into(),
            None => self.show_notice("This language server only formats whole files".to_string()),
        }
    }

    /// 在这里要走远了，记下位置。
    pub(super) fn leave_mark_here(&mut self) {
        if let Some(here) = self.here() {
            self.state.jumps.leave(here);
        }
    }

    /// `Esc` 在 vim 模式里：先退回普通模式，没有可退的了，再不标出搜索结果。
    pub(super) fn escape_vim(&mut self) -> DispatchResult {
        let pane = self.state.ui.editor_layout.active_pane;
        let left = self
            .state
            .editor
            .apply_command(pane, Command::Vim(VimCommand::Escape));
        if left.0 {
            return left.into();
        }
        let has_open_changes = self
            .state
            .active_tab()
            .and_then(|tab| tab.changes())
            .is_some_and(|changes| changes.has_open());
        if has_open_changes {
            return self
                .state
                .editor
                .apply_command(pane, Command::CloseChanges)
                .into();
        }
        let action = EditorAction::StopHighlighting { pane };
        self.state.editor.dispatch_action(action).into()
    }
}

/// 要不要按「走得远」来处理。
pub(super) fn goes_far(command: &Command) -> bool {
    match command {
        Command::Move(motion, _) | Command::Select(motion, _) => motion.is_jump(),
        _ => false,
    }
}

/// 交给语言服务器做的编辑。
pub(super) fn formats(command: &Command) -> Option<Edit> {
    match command {
        Command::Edit(edit) if edit.operator == Operator::Format => Some(*edit),
        _ => None,
    }
}
