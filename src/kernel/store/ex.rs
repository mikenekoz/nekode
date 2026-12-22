//! 执行 `:` 后面写全了的 vim 命令。

use super::DispatchResult;
use crate::core::edit::{Edit, Operator, Target};
use crate::core::event::KeyCode;
use crate::core::vim::VimCommand;
use crate::core::{env, Command};
use crate::kernel::command_line::{parse_position, CommandLineState};
use crate::kernel::editor::{Clip, EditorTabState, TabId};
use crate::kernel::ex::{self, Address, Base, Ex, ExError, ExLine, Rows, Substitute};
use crate::kernel::{EditorAction, Effect, FocusTarget, PendingAction};
use crate::models::substitute::{compile_vim, translate_vim};
use crate::models::{Replacement, SearchQuery, Substitution};
use regex::Regex;
use ropey::Rope;
use std::ops::RangeInclusive;
use std::path::{Component, Path, PathBuf};

/// 正在一处一处地问要不要换。
#[derive(Debug, Clone)]
pub struct Substituting {
    tab_id: TabId,
    /// 正文是这个版本时找出来的。
    version: u64,
    /// 还没问的，从前到后。
    left: Vec<Replacement>,
    /// 答应了的。最后一起换，撤销时也是一步。
    accepted: Vec<Replacement>,
}

/// 对一处替换的回答。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubstituteAnswer {
    Yes,
    No,
    /// 剩下的全换。
    All,
    /// 换掉这一处就停。
    Last,
}

type Failure = String;

impl super::Store {
    /// 执行一行。中间有一条做不了，后面的就不做了。
    pub(super) fn run_ex_line(&mut self, input: &str) -> DispatchResult {
        let input = input.trim();
        self.state.ui.last_ex_line = Some(input.to_string());
        let lines = match (
            parse_position(input.trim_start_matches(':')),
            ex::parse(input),
        ) {
            (Some((line, column @ Some(_))), _) => {
                return self.dispatch_command(Command::GoToLine { line, column });
            }
            (_, Ok(lines)) => lines,
            (_, Err(ExError::Invalid(message))) => return self.fail(message),
            (_, Err(ExError::Unknown(_))) => {
                return self.dispatch_command(Command::from_name(input));
            }
        };
        let mut result = DispatchResult::changed(false);
        for line in lines {
            match self.run_ex(line) {
                Ok(next) => {
                    result.effects.extend(next.effects);
                    result.state_changed |= next.state_changed;
                }
                Err(message) => {
                    let failed = self.fail(message);
                    result.state_changed |= failed.state_changed;
                    break;
                }
            }
        }
        result
    }

    pub(super) fn fail(&mut self, message: String) -> DispatchResult {
        self.state.editor.vim.failed = true;
        self.set_notice(message, true)
    }

    fn run_ex(&mut self, line: ExLine) -> Result<DispatchResult, Failure> {
        let ExLine { rows, command, .. } = line;
        let active = self.state.active_tab().map(|tab| tab.id);
        Ok(match command {
            // vim 里一整段打字算一步。
            Ex::Run(Command::Undo) if self.state.editor.config.vim_mode => {
                self.reduce_vim(VimCommand::Undo { count: 1 })
            }
            Ex::Run(Command::Redo) if self.state.editor.config.vim_mode => {
                self.reduce_vim(VimCommand::Redo { count: 1 })
            }
            Ex::Run(command) => self.dispatch_command(command),
            Ex::Help => {
                self.state.ui.command_line = CommandLineState::open_help();
                self.state.ui.focus = FocusTarget::CommandLine;
                DispatchResult::changed(true)
            }
            Ex::Set(settings) => return self.change_settings(&settings),
            Ex::Quit { all, force } => match force {
                false => self.leave(PendingAction::Quit),
                true if all => self.run_pending(PendingAction::Quit),
                true => self.quit_without_saving(),
            },
            Ex::WriteAll => self.save_tabs(self.unsaved_tabs(|_| true), Vec::new(), None),
            Ex::Edit { path: None, force } => match (force, active) {
                (true, Some(tab)) => self.run_pending(PendingAction::ReloadTab(tab)),
                _ => self.find_file(),
            },
            Ex::Edit {
                path: Some(path), ..
            } => {
                let path = self.resolve_path(&path);
                match super::util::find_open_tab(&self.state.editor, self.pane(), &path) {
                    Some(_) => self.jump_to(path, None),
                    None => {
                        self.leave_mark_here();
                        Effect::EditFile(path).into()
                    }
                }
            }
            command => {
                let tab = active.ok_or("No open file")?;
                return self.run_ex_on(tab, rows, command);
            }
        })
    }

    fn pane(&self) -> usize {
        self.state.ui.editor_layout.active_pane
    }

    /// 要有打开的文件才能做的。
    fn run_ex_on(
        &mut self,
        tab_id: TabId,
        rows: Rows,
        command: Ex,
    ) -> Result<DispatchResult, Failure> {
        let pane = self.pane();
        let tab = self.state.active_tab().ok_or("No open file")?;
        let last = tab.last_row();
        let (_, column) = tab.buffer.cursor();
        if command == Ex::Goto {
            let line = match &rows {
                Rows::One(address) | Rows::Span(_, address) => self.line_of(tab, address)?,
                Rows::Unsaid => return Ok(DispatchResult::changed(false)),
            };
            let row = line.clamp(1, last + 1) - 1;
            let column = column.min(tab.last_col(row));
            return Ok(self.jump_to_line(row, Some(column)));
        }
        let (first, end) = self.rows_of(tab, &rows)?;
        Ok(match command {
            Ex::Write { path: None, force } => self.save_tab(tab_id, force),
            Ex::Write {
                path: Some(path),
                force,
            } => {
                let part = (rows != Rows::Unsaid).then_some(first..=end);
                self.save_copy(&path, part, force)
            }
            Ex::Close { force } => {
                let tab_ids = vec![tab_id];
                match force {
                    true => self.run_pending(PendingAction::CloseTabs { pane, tab_ids }),
                    false => self.close_tabs(pane, tab_ids),
                }
            }
            Ex::StopHighlighting => self.editor(EditorAction::StopHighlighting { pane }),
            Ex::Operate {
                operator,
                register,
                count,
                times,
            } => {
                let (first, end) = match count {
                    Some(count) => (end, (end + count.max(1) - 1).min(last)),
                    None => (first, end),
                };
                if operator == Operator::Format {
                    return Ok(self.format_rows(first..=end));
                }
                let command = Command::Edit(Edit {
                    operator,
                    target: Target::Rows,
                    count: end - first + 1,
                    register: Some(register),
                });
                let mut result = DispatchResult::changed(false);
                for _ in 0..times {
                    let command = command.clone();
                    let once = self.editor(EditorAction::OnRow {
                        pane,
                        row: first,
                        command,
                    });
                    result.effects.extend(once.effects);
                    result.state_changed |= once.state_changed;
                }
                result
            }
            Ex::Join { spaced } => {
                let count = end - first + 1;
                // 明说了从这一行到这一行，就没有可接的。
                if count == 1 && matches!(rows, Rows::Span(..)) {
                    return Ok(self.jump_to_line(first, Some(column.min(tab.last_col(first)))));
                }
                let command = Command::Vim(VimCommand::Join { count, spaced });
                self.editor(EditorAction::OnRow {
                    pane,
                    row: first,
                    command,
                })
            }
            Ex::Put { register, before } => {
                // `:0pu` 贴在第一行上面。
                let above_all = matches!(&rows, Rows::One(at) if self.line_of(tab, at) == Ok(0));
                self.editor(EditorAction::PutRows {
                    pane,
                    row: end,
                    register,
                    before: before || above_all,
                })
            }
            Ex::Transfer { to, copies } => {
                let to = self.line_of(tab, &to)?;
                if to > last + 1 {
                    return Err(NO_SUCH_LINE.to_string());
                }
                let (edit, row) = transfer(tab.buffer.rope(), last, first..=end, to, copies)?;
                self.replace(tab_id, vec![edit], Some(row), Some(column))
            }
            Ex::Sort {
                reversed,
                unique,
                numeric,
                ignore_case,
            } => {
                // 没写范围就是整个文件。
                let rows = if rows == Rows::Unsaid {
                    0..=last
                } else {
                    first..=end
                };
                if rows.start() == rows.end() {
                    return Ok(DispatchResult::changed(false));
                }
                let mut lines = lines_of(tab.buffer.rope(), &rows);
                sort_lines(&mut lines, numeric, ignore_case);
                if unique {
                    lines.dedup_by(|a, b| match ignore_case {
                        true => a.to_lowercase() == b.to_lowercase(),
                        false => a == b,
                    });
                }
                if reversed {
                    lines.reverse();
                }
                let row = *rows.start();
                let edit = (content_of(tab.buffer.rope(), &rows), lines.join("\n"));
                self.replace(tab_id, vec![edit], Some(row), None)
            }
            Ex::Substitute(substitute) => {
                return self.substitute(tab_id, first..=end, substitute);
            }
            Ex::Global {
                pattern,
                inverted,
                command,
            } => return self.global(tab_id, &rows, &pattern, inverted, *command),
            _ => DispatchResult::changed(false),
        })
    }

    fn editor(&mut self, action: EditorAction) -> DispatchResult {
        self.state.editor.dispatch_action(action).into()
    }

    /// 换掉几段文字，然后把光标放到第 `row` 行；没说第几个字就放在缩进后面。
    fn replace(
        &mut self,
        tab_id: TabId,
        edits: Vec<Replacement>,
        row: Option<usize>,
        column: Option<usize>,
    ) -> DispatchResult {
        let edits = self.with_line_breaks_of(tab_id, edits);
        let mut result = self.editor(EditorAction::ReplaceRanges { tab_id, edits });
        if let (Some(row), Some(tab)) = (row, self.state.active_tab()) {
            let row = row.min(tab.last_row());
            let column = column.unwrap_or_else(|| tab.indent_col(row));
            let rope = tab.buffer.rope();
            let byte_offset = rope.char_to_byte(tab.buffer.pos_to_char((row, column)));
            let pane = self.pane();
            let moved = self.editor(EditorAction::GotoByteOffset { pane, byte_offset });
            result.state_changed |= moved.state_changed;
            result.effects.extend(moved.effects);
        }
        result
    }

    /// 换上去的文字里，换行也用文件自己的那一种。
    fn with_line_breaks_of(&self, tab_id: TabId, mut edits: Vec<Replacement>) -> Vec<Replacement> {
        let tab = self.state.active_tab().filter(|tab| tab.id == tab_id);
        if tab.is_some_and(|tab| tab.buffer.line_break() == "\r\n") {
            for (_, text) in edits.iter_mut().filter(|(_, text)| text.contains('\n')) {
                // 抄来的内容可能已经带着 `\r\n`。
                *text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            }
        }
        edits
    }

    // ==================== 范围 ====================

    /// 第几行，从 1 数起；`:0` 是 0。
    fn line_of(&self, tab: &EditorTabState, address: &Address) -> Result<usize, Failure> {
        let current = tab.buffer.cursor().0.min(tab.last_row()) + 1;
        let base = match &address.base {
            Base::Line(line) => *line,
            Base::Current => current,
            Base::Last => tab.last_row() + 1,
            Base::Mark(name) => tab.mark_row(*name).ok_or("No such mark")? + 1,
            Base::Pattern { pattern, forward } => {
                let regex = self.regex_of(pattern, false)?;
                let last = tab.last_row() + 1;
                let matches = |line: &usize| {
                    let row = (line - 1) % last;
                    regex.is_match(&tab.buffer.line(row))
                };
                let found = match forward {
                    true => (current + 1..=current + last).find(matches),
                    false => (current..current + last).rev().find(matches),
                };
                (found.ok_or_else(|| format!("Not found: {pattern}"))? - 1) % last + 1
            }
        };
        let line = base.checked_add_signed(address.offset);
        line.ok_or_else(|| NO_SUCH_LINE.to_string())
    }

    /// 从哪一行到哪一行，从 0 数起。写反了就换过来。
    fn rows_of(&self, tab: &EditorTabState, rows: &Rows) -> Result<(usize, usize), Failure> {
        let current = Address {
            base: Base::Current,
            offset: 0,
        };
        let (first, last) = match rows {
            Rows::Unsaid => (&current, &current),
            Rows::One(address) => (address, address),
            Rows::Span(first, last) => (first, last),
        };
        let (first, last) = (self.line_of(tab, first)?, self.line_of(tab, last)?);
        let (first, last) = (first.min(last), first.max(last));
        if last > tab.last_row() + 1 {
            return Err(NO_SUCH_LINE.to_string());
        }
        Ok((first.saturating_sub(1), last.saturating_sub(1)))
    }

    // ==================== 替换 ====================

    /// 没写找什么时，用上一次找的。
    fn regex_of(&self, pattern: &str, ignore_case: bool) -> Result<Regex, Failure> {
        if !pattern.is_empty() {
            return compile_vim(pattern, ignore_case);
        }
        let pane = self.state.editor.pane(self.pane());
        let query = pane.map(|pane| &pane.search_bar.query);
        match query.filter(|query| !query.pattern.is_empty()) {
            Some(query) => Ok(query.compile()?.into_regex()),
            None => Err("Nothing was searched for yet".to_string()),
        }
    }

    /// 记下找的是什么，`n` 接着找它。
    fn remember_search(&mut self, pattern: &str, ignore_case: bool) {
        let Some(translated) = translate_vim(pattern).ok().filter(|_| !pattern.is_empty()) else {
            return;
        };
        let query = SearchQuery {
            case_sensitive: !translated.ignore_case.unwrap_or(ignore_case),
            pattern: translated.pattern,
            is_regex: true,
            whole_word: false,
        };
        let pane = self.pane();
        self.editor(EditorAction::SetSearch { pane, query });
    }

    fn substitute(
        &mut self,
        tab_id: TabId,
        rows: RangeInclusive<usize>,
        wanted: Option<Substitute>,
    ) -> Result<DispatchResult, Failure> {
        let wanted = match wanted {
            Some(wanted) => wanted,
            None => {
                let last = self.state.ui.last_substitute.clone();
                // 只写 `:s` 时只重复内容，不带后面的标记。
                Substitute {
                    every_match: false,
                    confirms: false,
                    may_find_nothing: false,
                    ..last.ok_or("No replacement to repeat")?
                }
            }
        };
        let tab = self.state.active_tab().ok_or("No open file")?;
        let rope = tab.buffer.rope().clone();
        let regex = self.regex_of(&wanted.pattern, wanted.ignore_case)?;
        let template = wanted.template.as_deref().unwrap_or_default();
        let found = Substitution::new(regex, template, wanted.every_match);
        let found = found.replacements(&rope, rows);
        self.remember_search(&wanted.pattern, wanted.ignore_case);
        if found.is_empty() {
            if wanted.may_find_nothing {
                return Ok(DispatchResult::changed(false));
            }
            return Err(match wanted.pattern.as_str() {
                "" => "No more matches".to_string(),
                pattern => format!("Not found: {pattern}"),
            });
        }
        Ok(self.finish_substitute(tab_id, wanted, found))
    }

    /// 要换的地方都找到了：按标记只数一数、逐个问，或者直接换。
    fn finish_substitute(
        &mut self,
        tab_id: TabId,
        wanted: Substitute,
        found: Vec<Replacement>,
    ) -> DispatchResult {
        let Some(tab) = self.state.active_tab().filter(|tab| tab.id == tab_id) else {
            return DispatchResult::changed(false);
        };
        let (rope, version) = (tab.buffer.rope().clone(), tab.edit_version);
        let (counts, confirms) = (wanted.counts, wanted.confirms);
        self.state.ui.last_substitute = Some(wanted);
        if counts {
            return self.set_notice(tally("match", "matches", &rope, &found), false);
        }
        if confirms {
            self.state.ui.substituting = Some(Substituting {
                tab_id,
                version,
                left: found,
                accepted: Vec::new(),
            });
            return self.ask_next_substitute();
        }
        self.apply_substitute(tab_id, found)
    }

    fn apply_substitute(&mut self, tab_id: TabId, found: Vec<Replacement>) -> DispatchResult {
        let Some(tab) = self.state.active_tab().filter(|tab| tab.id == tab_id) else {
            return DispatchResult::changed(false);
        };
        let rope = tab.buffer.rope().clone();
        let Some((last, _)) = found.last() else {
            return self.set_notice("Nothing replaced".to_string(), false);
        };
        // 光标停在最后换过的那一行；前面换出来的换行会把它往下推。
        let row = rope.char_to_line(last.end) as isize;
        let added = found.iter().map(|(range, text)| {
            let removed = rope.char_to_line(range.end) - rope.char_to_line(range.start);
            text.matches('\n').count() as isize - removed as isize
        });
        let row = (row + added.sum::<isize>()).max(0) as usize;
        let notice = tally("replacement", "replacements", &rope, &found);
        let mut result = self.replace(tab_id, found, Some(row), None);
        result.state_changed |= self.set_notice(notice, false).state_changed;
        result
    }

    /// 停在下一处，问要不要换。
    fn ask_next_substitute(&mut self) -> DispatchResult {
        let Some(asking) = self.state.ui.substituting.take() else {
            return DispatchResult::changed(false);
        };
        let pane = self.pane();
        let tab = self.state.active_tab();
        let is_same =
            |tab: &&EditorTabState| (tab.id, tab.edit_version) == (asking.tab_id, asking.version);
        let Some(tab) = tab.filter(is_same) else {
            // 别的程序改了文件，找到的位置都不对了。
            self.editor(EditorAction::Preview { pane, edits: None });
            return self.set_notice("The text changed, nothing replaced".to_string(), true);
        };
        let Some((next, rest)) = asking.left.split_first() else {
            self.editor(EditorAction::Preview { pane, edits: None });
            return self.apply_substitute(asking.tab_id, asking.accepted);
        };
        let byte_offset = tab.buffer.rope().char_to_byte(next.0.start);
        let message = match next.1.as_str() {
            "" => "Delete this one?".to_string(),
            text => format!("Replace this one with \"{text}\"?"),
        };
        let message = format!("{message} ({} left)", rest.len() + 1);
        let edits = asking.accepted.iter().chain([next]).cloned().collect();
        self.state.ui.substituting = Some(asking);
        self.editor(EditorAction::GotoByteOffset { pane, byte_offset });
        let edits = Some(edits);
        self.editor(EditorAction::Preview { pane, edits });
        let answer = PendingAction::Substitute;
        let choices = [
            (KeyCode::Char('y'), "Yes", answer(SubstituteAnswer::Yes)),
            (KeyCode::Char('n'), "No", answer(SubstituteAnswer::No)),
            (KeyCode::Char('a'), "All", answer(SubstituteAnswer::All)),
            (KeyCode::Char('l'), "Last", answer(SubstituteAnswer::Last)),
        ];
        self.open_confirm_dialog(message, choices)
    }

    pub(super) fn answer_substitute(&mut self, answer: SubstituteAnswer) -> DispatchResult {
        if let Some(asking) = &mut self.state.ui.substituting {
            let next = asking.left.remove(0);
            match answer {
                SubstituteAnswer::No => {}
                SubstituteAnswer::Yes => asking.accepted.push(next),
                SubstituteAnswer::Last => {
                    asking.accepted.push(next);
                    asking.left.clear();
                }
                SubstituteAnswer::All => {
                    asking.accepted.push(next);
                    asking.accepted.append(&mut asking.left);
                }
            }
        }
        self.ask_next_substitute()
    }

    /// 不再问了：答应过的照样换掉。
    pub(super) fn stop_substituting(&mut self) -> DispatchResult {
        if let Some(asking) = &mut self.state.ui.substituting {
            asking.left.clear();
        }
        self.ask_next_substitute()
    }

    /// 边打 `:s/…/…/` 边在正文里显示换完的样子。
    pub(super) fn preview_ex(&mut self) -> bool {
        let edits = self.previewed();
        let pane = self.pane();
        self.editor(EditorAction::Preview { pane, edits })
            .state_changed
    }

    fn previewed(&self) -> Option<Vec<Replacement>> {
        let line = &self.state.ui.command_line;
        let line = Some(line).filter(|line| line.active)?;
        let ExLine { rows, command, .. } = ex::parse(&line.input).ok()?.into_iter().next()?;
        let Ex::Substitute(Some(wanted)) = command else {
            return None;
        };
        let tab = self.state.active_tab()?;
        let (first, last) = self.rows_of(tab, &rows).ok()?;
        let regex = self.regex_of(&wanted.pattern, wanted.ignore_case).ok()?;
        // 还没写到替换内容时，只标出找到的地方。
        let template = wanted.template.as_deref().unwrap_or("&");
        let found = Substitution::new(regex, template, wanted.every_match);
        Some(found.replacements(tab.buffer.rope(), first..=last))
    }

    /// `:g`：挑出找得到（或找不到）的行，删掉或者在里面替换。
    fn global(
        &mut self,
        tab_id: TabId,
        rows: &Rows,
        pattern: &str,
        inverted: bool,
        command: Ex,
    ) -> Result<DispatchResult, Failure> {
        let tab = self.state.active_tab().ok_or("No open file")?;
        let (first, last) = match rows {
            Rows::Unsaid => (0, tab.last_row()),
            rows => self.rows_of(tab, rows)?,
        };
        let regex = self.regex_of(pattern, false)?;
        let wanted = |row: &usize| {
            let line = tab.buffer.line(*row);
            // 带上换行，`\n` 才找得到；换行后面已经是下一行了。
            let whole = format!("{line}\n");
            let found = regex
                .find(&whole)
                .is_some_and(|found| found.start() <= line.len());
            found != inverted
        };
        let picked: Vec<usize> = (first..=last).filter(wanted).collect();
        let rope = tab.buffer.rope().clone();
        self.remember_search(pattern, false);
        if picked.is_empty() {
            return Err(format!("Not found: {pattern}"));
        }
        let runs = picked.chunk_by(|a, b| a + 1 == *b);
        let runs = runs.map(|run| run[0]..=run[run.len() - 1]);
        if let Ex::Operate { register, .. } = command {
            let end = picked[picked.len() - 1];
            let edits = runs.map(|run| (whole_rows(&rope, last_row(&rope), &run), String::new()));
            let edits = edits.collect();
            let row = end + 1 - picked.len();
            let mut result = self.replace(tab_id, edits, Some(row), None);
            // 一行一行删，留下的是最后一行。
            let last = format!("{}\n", lines_of(&rope, &(end..=end)).join(""));
            let registers = &mut self.state.editor.vim.registers;
            registers.take_deleted(register, Clip::from_text(&last));
            let notice = match picked.len() {
                1 => "Deleted 1 line".to_string(),
                count => format!("Deleted {count} lines"),
            };
            result.state_changed |= self.set_notice(notice, false).state_changed;
            return Ok(result);
        }
        let Ex::Substitute(Some(substitute)) = command else {
            return Ok(DispatchResult::changed(false));
        };
        let regex = match substitute.pattern.as_str() {
            "" => regex.clone(),
            pattern => compile_vim(pattern, substitute.ignore_case)?,
        };
        let template = substitute.template.as_deref().unwrap_or_default();
        let found = Substitution::new(regex, template, substitute.every_match);
        let found = runs
            .flat_map(|run| found.replacements(&rope, run))
            .collect();
        Ok(self.finish_substitute(tab_id, substitute, found))
    }

    // ==================== 文件和设置 ====================

    /// `:q!`：正在看的这个不保存；别的文件没保存照样会问。
    pub(super) fn quit_without_saving(&mut self) -> DispatchResult {
        let active = self.state.active_tab().map(|tab| tab.id);
        let others = self.unsaved_tabs(|id| Some(id) != active);
        self.ask_to_save(others, PendingAction::Quit)
    }

    fn save_copy(
        &mut self,
        path: &str,
        part: Option<RangeInclusive<usize>>,
        overwrite: bool,
    ) -> DispatchResult {
        let path = self.resolve_path(path);
        let Some(tab) = self.state.active_tab() else {
            return DispatchResult::changed(false);
        };
        if tab.path.as_ref() == Some(&path) {
            return self.save_tab(tab.id, overwrite);
        }
        let mut rope = tab.buffer.rope().clone();
        if let Some(rows) = part {
            let start = rope.line_to_char(*rows.start());
            let end = rope.line_to_char((rows.end() + 1).min(rope.len_lines()));
            rope = rope.slice(start..end).into();
        }
        Effect::SaveCopy {
            path,
            rope,
            overwrite,
        }
        .into()
    }

    /// 用户写的路径：`~` 是主文件夹，其余的从工作区算起。
    pub(super) fn resolve_path(&self, typed: &str) -> PathBuf {
        let home = typed
            .strip_prefix('~')
            .filter(|rest| rest.is_empty() || rest.starts_with('/'));
        let path = match (home, env::home()) {
            (Some(rest), Some(home)) => home.join(rest.trim_start_matches('/')),
            _ => self.state.workspace_root.join(typed),
        };
        without_dots(&path)
    }

    fn change_settings(&mut self, settings: &[String]) -> Result<DispatchResult, Failure> {
        if settings.is_empty() {
            return Err("Which setting? For example :set rnu".to_string());
        }
        for setting in settings {
            self.change_setting(setting)?;
        }
        Ok(DispatchResult::changed(true))
    }

    fn change_setting(&mut self, setting: &str) -> Result<(), Failure> {
        let (name, value) = setting.split_once('=').unwrap_or((setting, ""));
        // `nonu` 关掉，`nu!` 和 `invnu` 反过来。
        let toggled = name.strip_suffix('!').or_else(|| name.strip_prefix("inv"));
        let turned_off = name.strip_prefix("no").filter(|_| toggled.is_none());
        let name = toggled.or(turned_off).unwrap_or(name);
        let pane = self.pane();
        let config = &mut self.state.editor.config;
        let is_on = match name {
            "nu" | "number" => &mut config.show_line_numbers,
            "rnu" | "relativenumber" => &mut config.relative_line_numbers,
            "ic" | "ignorecase" => {
                let Some(pane) = self.state.editor.panes.get_mut(pane) else {
                    return Ok(());
                };
                let case = &mut pane.search_bar.query.case_sensitive;
                *case = match toggled {
                    Some(_) => !*case,
                    None => turned_off.is_some(),
                };
                return Ok(());
            }
            "hls" | "hlsearch" if turned_off.is_some() => {
                self.editor(EditorAction::StopHighlighting { pane });
                return Ok(());
            }
            "ts" | "tabstop" => {
                let width = value.parse().ok().filter(|width| (1..=16).contains(width));
                config.tab_size = width.ok_or("A tab can be 1 to 16 columns wide")?;
                return Ok(());
            }
            _ => return Err(format!("Unknown setting: {setting}")),
        };
        *is_on = match toggled {
            Some(_) => !*is_on,
            None => turned_off.is_none(),
        };
        Ok(())
    }
}

const NO_SUCH_LINE: &str = "There is no such line";

fn last_row(rope: &Rope) -> usize {
    let len = rope.len_lines();
    let ends_with_break = len > 1 && rope.line(len - 1).len_chars() == 0;
    len - 1 - usize::from(ends_with_break)
}

/// 去掉路径里的 `.` 和 `..`，不看磁盘。
fn without_dots(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            part => clean.push(part),
        }
    }
    clean
}

/// 几行的内容，不算最后的换行。
fn content_of(rope: &Rope, rows: &RangeInclusive<usize>) -> std::ops::Range<usize> {
    let start = rope.line_to_char(*rows.start());
    let last = rope.line(*rows.end());
    let breaks = last.chars_at(last.len_chars()).reversed();
    let breaks = breaks.take_while(|ch| matches!(ch, '\n' | '\r')).count();
    start..rope.line_to_char(*rows.end()) + last.len_chars() - breaks
}

/// 几行连同它们的换行。末尾没有换行时，去掉前面的那个。
fn whole_rows(
    rope: &Rope,
    last_row: usize,
    rows: &RangeInclusive<usize>,
) -> std::ops::Range<usize> {
    let start = rope.line_to_char(*rows.start());
    let end = rope.line_to_char(*rows.end() + 1);
    let ends_with_break = rope.chars_at(end).reversed().next() == Some('\n');
    match *rows.end() == last_row && !ends_with_break && *rows.start() > 0 {
        true => content_of(rope, &(0..=*rows.start() - 1)).end..end,
        false => start..end,
    }
}

fn lines_of(rope: &Rope, rows: &RangeInclusive<usize>) -> Vec<String> {
    let content = rope.slice(content_of(rope, rows)).to_string();
    content
        .split('\n')
        .map(|line| line.trim_end_matches('\r').to_string())
        .collect()
}

/// 把几行移到（或抄到）第 `to` 行后面，`to` 从 1 数起，0 是最前面。返回怎么改，和光标去哪一行。
fn transfer(
    rope: &Rope,
    last_row: usize,
    rows: RangeInclusive<usize>,
    to: usize,
    copies: bool,
) -> Result<(Replacement, usize), Failure> {
    let (first, last) = (*rows.start(), *rows.end());
    let count = last - first + 1;
    let moved = lines_of(rope, &rows).join("\n");
    if copies {
        let edit = match to {
            0 => (0..0, format!("{moved}\n")),
            to => {
                let at = content_of(rope, &(to - 1..=to - 1)).end;
                (at..at, format!("\n{moved}"))
            }
        };
        return Ok((edit, to + count - 1));
    }
    if (first + 1..=last).contains(&to) {
        return Err("Cannot move lines into themselves".to_string());
    }
    // 只重排挪动经过的那几行，末尾有没有换行都不受影响。
    let (rows, before, after) = match to <= first {
        true if to == first => (first..=last, None, None),
        true => (to..=last, None, Some(to..=first - 1)),
        false if to == last + 1 => (first..=last, None, None),
        false => (
            first..=(to - 1).min(last_row),
            Some(last + 1..=to - 1),
            None,
        ),
    };
    let block =
        |rows: Option<RangeInclusive<usize>>| rows.map(|rows| lines_of(rope, &rows).join("\n"));
    let parts = [block(before), Some(moved), block(after)];
    let text = parts.into_iter().flatten().collect::<Vec<_>>().join("\n");
    let row = if to <= first { to + count - 1 } else { to - 1 };
    Ok(((content_of(rope, &rows), text), row))
}

fn sort_lines(lines: &mut [String], numeric: bool, ignore_case: bool) {
    let number = |line: &str| {
        let start = line.find(|ch: char| ch.is_ascii_digit())?;
        let is_negative = line[..start].ends_with('-');
        let digits = line[start..]
            .split(|ch: char| !ch.is_ascii_digit())
            .next()?;
        let number: i128 = digits.parse().ok()?;
        Some(if is_negative { -number } else { number })
    };
    if numeric {
        // 没有数字的行排在最前面。
        lines.sort_by_key(|line| number(line));
    } else if ignore_case {
        lines.sort_by_key(|line| line.to_lowercase());
    } else {
        lines.sort();
    }
}

/// `3 replacements on 2 lines`。
fn tally(one: &str, many: &str, rope: &Rope, found: &[Replacement]) -> String {
    let mut rows: Vec<_> = found
        .iter()
        .map(|(at, _)| rope.char_to_line(at.start))
        .collect();
    rows.dedup();
    let name = if found.len() == 1 { one } else { many };
    let lines = if rows.len() == 1 { "line" } else { "lines" };
    format!("{} {name} on {} {lines}", found.len(), rows.len())
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/ex.rs"]
mod tests;
