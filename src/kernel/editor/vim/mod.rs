//! vim 模式在编辑器里的那一半：执行动作，记着寄存器、上一次改动和正在进行的插入。
//!
//! 按键怎么变成动作见 [`crate::kernel::vim`]。

mod motion;
mod object;
mod operate;
mod register;
mod walk;

pub(super) use motion::Purpose;
pub use register::{Clip, Registers, UNNAMED};

use super::edit::CursorEdit;
use super::state::{EditorState, EditorTabState, TabId};
use crate::core::edit::{Edit, Motion, Operator};
use crate::core::vim::{InsertAt, VimCommand, VimMode, VisualKind};
use crate::core::Command;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::Effect;
use crate::models::text_change::changed_span;
use crate::models::{Cursor, Granularity, HistoryStep, Pos, TextChange};
use register::Taken;
use rustc_hash::FxHashMap;
use std::ops::{Range, RangeInclusive};

/// 一次最多贴这么多字，免得 `99999p` 把内存撑满。
const MAX_REPEATED_CHARS: usize = 16 << 20;

#[derive(Debug, Default)]
pub struct VimState {
    pub registers: Registers,
    insert: Option<Session>,
    last_change: Option<LastChange>,
    /// 刚才那一步走不通、找不到，宏到这里就停下。
    pub failed: bool,
}

/// `.` 要重复的事：一个动作，之后又打了什么字。
#[derive(Debug, Clone)]
struct LastChange {
    command: Command,
    typed: String,
}

/// 正在插入模式里。
#[derive(Debug)]
struct Session {
    tab: TabId,
    /// 退出时把打的字重复几遍。
    count: usize,
    /// 用 `o` `O` 另开了一行，重复时也各开一行。
    opened_row: bool,
    /// 什么都没打就退出时，去掉自动加上的缩进。
    trims_blank: bool,
    /// 这次打的字在哪里；挪过光标之后从头算。
    typed: Option<Range<usize>>,
    /// 上次看到的正文版本和光标。
    version: u64,
    caret: Pos,
}

/// 每个标签页自己的。
#[derive(Debug, Default)]
pub(super) struct TabVim {
    /// 光标停在字上，而不是两个字之间。
    pub on_char: bool,
    /// 上下移动时按显示的宽度对齐，这是一个 Tab 的宽度；常规模式没有，按字数对齐。
    pub tab_size: Option<u8>,
    pub failed: bool,
    /// 刚才打的右括号或右引号正文里已经有了，只是越过它。
    pub typed_over: bool,
    marks: FxHashMap<char, usize>,
    last_visual: Option<LastVisual>,
    /// 上次选中的内容被删掉时，怎样改就是恢复它，恢复之后选中的又是什么。
    deleted_visual: Option<(TextChange, LastVisual)>,
    last_insert: Option<usize>,
    last_change: Option<usize>,
}

/// 上次选中了什么：从哪个字选到哪个字。
#[derive(Debug, Clone, Copy)]
struct LastVisual {
    from: usize,
    to: usize,
    granularity: Granularity,
}

impl TabVim {
    /// 正文改了，记下的位置跟着走。
    pub fn follow_changes(&mut self, changes: &[TextChange]) {
        for change in changes {
            let deleted = self.last_visual.filter(|visual| {
                let (start, end) = (visual.from.min(visual.to), visual.from.max(visual.to));
                !change.deleted.is_empty() && start < change.end() && end >= change.start
            });
            match self.deleted_visual.take_if(|(undo, _)| undo == change) {
                Some((_, visual)) => {
                    self.move_text_marks(|at| change.shift(at));
                    self.last_visual = Some(visual);
                }
                None => self.move_marks(|at| change.shift(at)),
            }
            if let Some(visual) = deleted {
                self.deleted_visual = Some((change.inverse(), visual));
            }
        }
        self.last_change = changed_span(changes).map(|span| span.start);
    }

    /// 正文整个换过了，`moved` 给出每个位置现在在哪里。
    pub fn move_marks(&mut self, moved: impl Fn(usize) -> usize) {
        if let Some(visual) = &mut self.last_visual {
            visual.from = moved(visual.from);
            visual.to = moved(visual.to);
        }
        self.move_text_marks(moved);
    }

    fn move_text_marks(&mut self, moved: impl Fn(usize) -> usize) {
        let marks = self.marks.values_mut().chain(self.last_insert.as_mut());
        for mark in marks {
            *mark = moved(*mark);
        }
    }
}

impl EditorState {
    /// 现在是哪个模式；没开 vim 时没有。
    pub fn vim_mode(&self, pane: usize) -> Option<VimMode> {
        if !self.config.vim_mode {
            return None;
        }
        if self.vim.insert.is_some() {
            return Some(VimMode::Insert);
        }
        let tab = self.pane(pane).and_then(|pane| pane.active_tab());
        let selection = tab.and_then(|tab| tab.buffer.selection());
        Some(match selection {
            Some(s) if s.granularity() == Granularity::Row => VimMode::Visual(VisualKind::Line),
            Some(s) if s.granularity() == Granularity::Cell || !s.is_empty() => {
                VimMode::Visual(VisualKind::Char)
            }
            _ => VimMode::Normal,
        })
    }

    /// 这次编辑会碰到哪几行。
    pub fn rows_touched(&self, pane: usize, edit: &Edit) -> Option<RangeInclusive<usize>> {
        self.pane(pane)?.active_tab()?.rows_touched(edit)
    }

    /// 每次操作之前。
    pub(super) fn before_vim(&mut self) {
        let tab_size = self.config.vim_mode.then_some(self.config.tab_size);
        for tab in self.panes.iter_mut().filter_map(|p| p.active_tab_mut()) {
            tab.vim.tab_size = tab_size;
        }
        if tab_size.is_none() {
            return;
        }
        let on_char = self.vim.insert.is_none();
        for tab in self.panes.iter_mut().filter_map(|p| p.active_tab_mut()) {
            tab.vim.on_char = on_char;
            tab.vim.failed = false;
            tab.vim.typed_over = false;
            let cursor = tab.cursors().swap_remove(0);
            if on_char && cursor.selected().is_some() {
                let visual = tab.as_visual(&cursor);
                let at = |pos| tab.buffer.pos_to_char(pos);
                tab.vim.last_visual = visual.selection.map(|selection| LastVisual {
                    from: at(selection.origin()),
                    to: at(visual.pos),
                    granularity: selection.granularity(),
                });
            }
        }
    }

    /// 每次操作之后：跟着看打了什么字，再把光标放到字上。
    pub(super) fn after_vim(&mut self) {
        self.follow_insert();
        if !self.config.vim_mode {
            self.leave_insert(false);
        }
        let vim = self.config.vim_mode;
        let on_char = vim && self.vim.insert.is_none();
        for pane in &mut self.panes {
            pane.search_bar.lingers &= vim;
            if let Some(tab) = pane.active_tab_mut() {
                self.vim.failed |= tab.vim.failed;
                tab.vim.on_char = on_char;
                if on_char {
                    tab.put_carets_on_chars();
                }
            }
        }
    }

    pub(super) fn run_vim(&mut self, pane: usize, command: VimCommand) -> (bool, Vec<Effect>) {
        let changed = match command {
            VimCommand::Insert { at, count } => self.start_insert(pane, at, count),
            VimCommand::Escape => return (self.leave_vim_mode(pane), Vec::new()),
            VimCommand::Put {
                register: '+' | '*',
                ..
            } => {
                let put = Some(command);
                return (false, vec![Effect::RequestClipboardText { pane, put }]);
            }
            VimCommand::Put { register, .. } => {
                let clip = self.vim.registers.get(register).cloned();
                clip.is_some_and(|clip| self.put(pane, command, &clip))
            }
            VimCommand::Repeat { count } => return self.repeat(pane, count),
            VimCommand::Undo { count } => self.travel(pane, count, false),
            VimCommand::Redo { count } => self.travel(pane, count, true),
            VimCommand::StartSearch { forward } => {
                let pane = self.panes.get_mut(pane);
                pane.is_some_and(|pane| pane.start_search(forward))
            }
            command => {
                let tab_size = self.config.tab_size;
                let Some(tab) = self.active_tab_mut(pane) else {
                    return (false, Vec::new());
                };
                tab.history.begin_group();
                let changed = tab.run_vim(command, tab_size);
                tab.history.end_group();
                if changed && command.is_repeatable() {
                    self.remember(Command::Vim(command));
                }
                changed
            }
        };
        (changed, Vec::new())
    }

    /// 用 `Ctrl+C` `Ctrl+X` 复制的，`p` 也贴得出来。
    pub(super) fn record_copied(&mut self, effects: &[Effect], cuts: bool) {
        let taken = if cuts { Taken::Deleted } else { Taken::Yanked };
        for effect in effects.iter().filter(|_| self.config.vim_mode) {
            if let Effect::SetClipboardText(text) = effect {
                let clip = Clip::from_text(text);
                self.vim.registers.record(UNNAMED, clip, taken);
            }
        }
    }

    fn remember(&mut self, command: Command) {
        self.vim.last_change = Some(LastChange {
            command,
            typed: String::new(),
        });
    }

    /// 贴上从系统剪贴板里读到的内容。
    pub(super) fn put_text(
        &mut self,
        pane: usize,
        text: &str,
        put: VimCommand,
    ) -> (bool, Vec<Effect>) {
        let clip = Clip::from_text(text);
        self.vim.registers.set('+', clip.clone());
        (self.put(pane, put, &clip), Vec::new())
    }

    fn put(&mut self, pane: usize, command: VimCommand, clip: &Clip) -> bool {
        let VimCommand::Put {
            before,
            count,
            after,
            ..
        } = command
        else {
            return false;
        };
        let tab_size = self.config.tab_size;
        let tab = self.active_tab_mut(pane);
        let len = clip.text().chars().count();
        let Some(tab) = tab.filter(|_| len > 0) else {
            return false;
        };
        let replaced = tab.selected_clip().filter(|_| !before);
        let count = count.clamp(1, (MAX_REPEATED_CHARS / len).max(1));
        tab.history.begin_group();
        tab.put(clip, before, count, after, tab_size);
        tab.history.end_group();
        if let Some(replaced) = replaced.filter(|clip| !clip.text().is_empty()) {
            let registers = &mut self.vim.registers;
            registers.record(UNNAMED, replaced, Taken::Deleted);
        }
        self.remember(Command::Vim(command));
        true
    }

    pub(super) fn run_edit(&mut self, pane: usize, wanted: Edit) -> (bool, Vec<Effect>) {
        let nothing = (false, Vec::new());
        let config = self.config.clone();
        let Some(edit) = self.located_edit(pane, wanted) else {
            return nothing;
        };
        let Some(tab) = self.active_tab_mut(pane) else {
            return nothing;
        };
        // `.` 重复 `dn` 时要重新找下一处，不是再去同一个地方。
        let repeatable = tab.repeatable(&wanted);
        let changes = edit.operator == Operator::Change;
        tab.history.begin_group();
        let Some(taken) = tab.operate_vim(&edit, &config) else {
            tab.history.end_group();
            tab.vim.failed = true;
            return nothing;
        };
        tab.viewport.follow_cursor = true;
        tab.follow_cursor(config.tab_size);
        if changes {
            // 这一组到退出插入模式时才结束，`u` 一次撤销完。
            tab.vim.on_char = false;
            // 整行改写时留下的缩进是自动加上的。
            let trims_blank = taken.as_ref().is_some_and(|(clip, _)| clip.by_line);
            self.vim.insert = Some(Session {
                trims_blank,
                ..Session::new(tab, 1, false)
            });
        } else {
            tab.history.end_group();
        }

        let mut effects = Vec::new();
        if let (Some((clip, taken)), Some(register)) = (taken, edit.register) {
            let shared = match register {
                UNNAMED => taken == Taken::Yanked,
                register => matches!(register, '+' | '*'),
            };
            if shared && !clip.text().is_empty() {
                effects.push(Effect::SetClipboardText(clip.text()));
            }
            self.vim.registers.record(register, clip, taken);
        }
        if edit.operator != Operator::Yank {
            self.remember(Command::Edit(repeatable));
        }
        (true, effects)
    }

    fn repeat(&mut self, pane: usize, count: Option<usize>) -> (bool, Vec<Effect>) {
        let Some(last) = self.vim.last_change.take() else {
            return (false, Vec::new());
        };
        let command = match (last.command.clone(), count) {
            (Command::Edit(edit), Some(count)) => Command::Edit(Edit { count, ..edit }),
            (Command::Vim(command), Some(count)) => Command::Vim(command.with_count(count)),
            (command, _) => command,
        };
        let done = match command.clone() {
            Command::Edit(edit) => self.run_edit(pane, edit),
            Command::Vim(command) => self.run_vim(pane, command),
            _ => (false, Vec::new()),
        };
        if let Some(session) = &self.vim.insert {
            let id = session.tab;
            let tab_size = self.config.tab_size;
            if let Some(tab) = self.tab_mut(id) {
                tab.type_again(&last.typed, tab_size);
            }
            self.follow_insert();
            self.leave_insert(true);
        }
        self.vim.last_change = Some(LastChange {
            command,
            typed: last.typed,
        });
        done
    }

    /// `:10d` 这样的：先到那一行，再执行。复制不挪动光标。
    pub(super) fn run_on_row(
        &mut self,
        pane: usize,
        row: usize,
        command: Command,
    ) -> (bool, Vec<Effect>) {
        let last_change = self.vim.last_change.take();
        let Some(tab) = self.active_tab_mut(pane) else {
            return (false, Vec::new());
        };
        let before = (tab.cursors(), tab.viewport.top());
        let (_, column) = tab.buffer.cursor();
        let version = tab.edit_version;
        tab.set_cursors(vec![Cursor::at((row, 0))]);
        let is = |operator| matches!(&command, Command::Edit(edit) if edit.operator == operator);
        let stays = is(Operator::Yank);
        // 缩进之后停在最后一行。
        let last = match &command {
            Command::Edit(edit) if is(Operator::Indent) || is(Operator::Outdent) => {
                Some(row + edit.count.max(1) - 1)
            }
            _ => None,
        };
        let done = match command {
            Command::Edit(edit) => self.run_edit(pane, edit),
            Command::Vim(command) => self.run_vim(pane, command),
            _ => (false, Vec::new()),
        };
        if let Some(tab) = self.active_tab_mut(pane) {
            if stays {
                tab.set_cursors(before.0);
                tab.viewport.scroll_to(before.1);
            } else {
                let row = last.unwrap_or(tab.buffer.cursor().0).min(tab.last_row());
                // 什么都没改，就只是换了一行。
                let column = match tab.edit_version == version {
                    true => column.min(tab.last_col(row)),
                    false => tab.indent_col(row),
                };
                tab.set_cursors(vec![Cursor::at((row, column))]);
            }
        }
        self.vim.last_change = last_change;
        done
    }

    /// `:put`：不管原来是不是整行，都贴成整行。
    pub(super) fn put_rows(
        &mut self,
        pane: usize,
        row: usize,
        register: char,
        before: bool,
    ) -> (bool, Vec<Effect>) {
        let put = VimCommand::Put {
            register,
            before,
            count: 1,
            after: false,
        };
        let Some(clip) = self
            .vim
            .registers
            .get(register)
            .filter(|_| !matches!(register, '+' | '*'))
        else {
            return self.run_on_row(pane, row, Command::Vim(put));
        };
        let clip = clip.clone().into_rows();
        let last_change = self.vim.last_change.take();
        if let Some(tab) = self.active_tab_mut(pane) {
            tab.set_cursors(vec![Cursor::at((row, 0))]);
        }
        let done = self.put(pane, put, &clip);
        self.vim.last_change = last_change;
        (done, Vec::new())
    }

    fn travel(&mut self, pane: usize, count: usize, redo: bool) -> bool {
        let tab_size = self.config.tab_size;
        let Some(tab) = self.active_tab_mut(pane) else {
            return false;
        };
        let mut moved = false;
        for _ in 0..count {
            let step = match redo {
                true => tab.history.redo_group(),
                false => tab.history.undo_group(),
            };
            let Some(step) = step else {
                break;
            };
            moved = true;
            tab.travel_group(step, tab_size);
        }
        moved
    }

    fn start_insert(&mut self, pane: usize, at: InsertAt, count: usize) -> bool {
        let config = self.config.clone();
        let Some(tab) = self.active_tab_mut(pane) else {
            return false;
        };
        tab.history.begin_group();
        tab.vim.on_char = false;
        let opened_row = tab.go_insert(at, &config);
        tab.viewport.follow_cursor = true;
        tab.follow_cursor(config.tab_size);
        self.vim.insert = Some(Session::new(tab, count, opened_row));
        self.remember(Command::Vim(VimCommand::Insert { at, count }));
        true
    }

    fn active_tab_mut(&mut self, pane: usize) -> Option<&mut EditorTabState> {
        self.panes.get_mut(pane)?.active_tab_mut()
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut EditorTabState> {
        let mut tabs = self.panes.iter_mut().flat_map(|pane| &mut pane.tabs);
        tabs.find(|tab| tab.id == id)
    }

    /// 看看插入模式里刚才发生了什么。换了标签页就算退出。
    fn follow_insert(&mut self) {
        let Some(mut session) = self.vim.insert.take() else {
            return;
        };
        let active = self.panes.iter_mut().filter_map(|p| p.active_tab_mut());
        let Some(tab) = active.into_iter().find(|tab| tab.id == session.tab) else {
            self.vim.insert = Some(session);
            self.leave_insert(false);
            return;
        };
        let caret = tab.buffer.cursor();
        if tab.edit_version != session.version {
            let one_edit = tab.edit_version == session.version + 1;
            let at = tab.buffer.pos_to_char(caret);
            session.follow(one_edit.then_some(&tab.last_changes), at);
        } else if tab.vim.typed_over {
            let from = tab.buffer.pos_to_char(session.caret);
            let to = tab.buffer.pos_to_char(caret);
            let typed = session.typed.take();
            session.typed = Some(match typed {
                Some(typed) if typed.contains(&from) || typed.end == from => {
                    typed.start..typed.end.max(to)
                }
                _ => from..to,
            });
        } else if caret != session.caret {
            // 挪到别处接着打的字，算另一次改动。
            session.typed = None;
            session.count = 1;
            session.trims_blank = false;
            tab.history.end_group();
            tab.history.begin_group();
            self.vim.last_change = Some(LastChange {
                command: Command::Vim(VimCommand::Insert {
                    at: InsertAt::Caret,
                    count: 1,
                }),
                typed: String::new(),
            });
        }
        session.version = tab.edit_version;
        session.caret = caret;
        self.vim.insert = Some(session);
    }

    /// 回到普通模式。`repeats` 时把打的字按次数重复。
    fn leave_insert(&mut self, repeats: bool) -> bool {
        let Some(session) = self.vim.insert.take() else {
            return false;
        };
        let tab_size = self.config.tab_size;
        let mut typed = String::new();
        if let Some(tab) = self.tab_mut(session.tab) {
            let text = session
                .typed
                .and_then(|range| tab.buffer.rope().get_slice(range));
            typed = text.map(|text| text.to_string()).unwrap_or_default();
            tab.cancel_snippet_session();
            if typed.is_empty() && session.trims_blank {
                tab.trim_blank_rows(tab_size);
            }
            if repeats && session.count > 1 && (session.opened_row || !typed.is_empty()) {
                let most = MAX_REPEATED_CHARS / typed.chars().count().max(1);
                let times = (session.count - 1).min(most);
                tab.repeat_typed(&typed, times, session.opened_row, tab_size);
            }
            tab.vim.last_insert = Some(tab.buffer.cursor_char_offset());
            tab.step_back();
            tab.history.end_group();
        }
        if let Some(last) = &mut self.vim.last_change {
            last.typed = typed;
        }
        true
    }

    /// `Esc`：插入模式和可视模式回到普通模式，普通模式收起多出来的光标。
    fn leave_vim_mode(&mut self, pane: usize) -> bool {
        if self.vim.insert.is_some() {
            return self.leave_insert(true);
        }
        let Some(tab) = self.active_tab_mut(pane) else {
            return false;
        };
        if tab.buffer.selection().is_some() || tab.has_any_selection() {
            let carets = tab.positions().map(Cursor::at).collect();
            tab.set_cursors(carets);
            return true;
        }
        let had_more = tab.is_multi_cursor();
        tab.secondary_cursors.clear();
        had_more
    }

    /// 要看搜索结果的移动，先查出去哪里；没有结果时没有。
    pub(super) fn located(&mut self, pane: usize, motion: Motion, count: usize) -> Option<Motion> {
        if !matches!(motion, Motion::Search { .. } | Motion::WordAtCaret { .. }) {
            return Some(motion);
        }
        let found = self.panes.get_mut(pane)?.search_motion(motion, count);
        if let (None, Some(tab)) = (found, self.active_tab_mut(pane)) {
            tab.vim.failed = true;
        }
        found
    }
}

impl Session {
    fn new(tab: &EditorTabState, count: usize, opened_row: bool) -> Self {
        let at = tab.buffer.cursor_char_offset();
        Self {
            tab: tab.id,
            count,
            opened_row,
            trims_blank: opened_row,
            typed: Some(at..at),
            version: tab.edit_version,
            caret: tab.buffer.cursor(),
        }
    }

    /// 又改了一次正文。`caret` 是改完之后主光标在哪里。
    fn follow(&mut self, changes: Option<&Vec<TextChange>>, caret: usize) {
        let Some(changes) = changes else {
            self.typed = None;
            return;
        };
        for change in changes {
            let Some(typed) = &mut self.typed else {
                if change.start <= caret && caret <= change.new_end() {
                    self.typed = Some(change.start..change.new_end());
                }
                continue;
            };
            let touches = change.start <= typed.end && change.end() >= typed.start;
            let end = change.shift(typed.end);
            *typed = match touches {
                true => typed.start.min(change.start)..end.max(change.new_end()),
                false => change.shift(typed.start)..end,
            };
        }
    }
}

impl EditorTabState {
    /// 光标都退一个字，不离开这一行。
    pub(super) fn step_back(&mut self) {
        let carets = self
            .positions()
            .map(|(row, col)| (row, col.saturating_sub(1)));
        let carets = carets.map(Cursor::at).collect();
        self.set_cursors(carets);
    }

    /// 光标都移到所在的字后面。
    pub(super) fn step_past_chars(&mut self) {
        let end = |row| self.buffer.line_grapheme_len(row);
        let carets = self
            .positions()
            .map(|(row, col)| (row, (col + 1).min(end(row))));
        let carets = carets.map(Cursor::at).collect();
        self.set_cursors(carets);
    }

    fn run_vim(&mut self, command: VimCommand, tab_size: u8) -> bool {
        self.cancel_snippet_session();
        self.viewport.follow_cursor = true;
        let changed = match command {
            VimCommand::Visual(kind) => self.toggle_visual(kind),
            VimCommand::Reselect => self.reselect(),
            VimCommand::SwapEnds => {
                let swapped = self.cursors().into_iter().map(|cursor| {
                    let cursor = self.as_visual(&cursor);
                    let selection = cursor.selection.as_ref();
                    let selection = selection.map(|s| (s.origin(), s.granularity()));
                    selection.map_or(cursor.clone(), |(origin, granularity)| {
                        self.visual(cursor.pos, origin, granularity)
                    })
                });
                let swapped = swapped.collect();
                self.set_cursors(swapped);
                true
            }
            VimCommand::SelectObject {
                object,
                around,
                count,
            } => {
                let found = self.select_object(object, around, count);
                self.vim.failed |= !found;
                found
            }
            VimCommand::Replace { ch, count } => self.replace_chars(ch, count, tab_size),
            VimCommand::ToggleCase { count } => self.toggle_chars(count, tab_size),
            VimCommand::Join { count, spaced } => {
                let joined = self.join_rows(count, spaced, tab_size);
                self.vim.failed |= !joined;
                joined
            }
            VimCommand::Unsurround(from) => self.resurround(from, None, tab_size),
            VimCommand::Resurround { from, to } => self.resurround(from, Some(to), tab_size),
            VimCommand::SetMark(name) => {
                self.vim
                    .marks
                    .insert(name, self.buffer.cursor_char_offset());
                false
            }
            VimCommand::Reveal(part) => return self.reveal(part),
            VimCommand::FoldAll => self.fold_all(true),
            VimCommand::UnfoldAll => self.fold_all(false),
            _ => return false,
        };
        self.follow_cursor(tab_size);
        changed
    }

    pub(super) fn mark(&self, name: char) -> Option<usize> {
        let visual = self.vim.last_visual;
        let by_row = visual.is_some_and(|visual| visual.granularity == Granularity::Row);
        let row = |at: usize| self.buffer.char_to_pos(at.min(self.buffer.len_chars())).0;
        let at = match name {
            '<' => visual.map(|visual| visual.from.min(visual.to)).map(|at| {
                if by_row {
                    self.buffer.rope().line_to_char(row(at))
                } else {
                    at
                }
            }),
            '>' => visual.map(|visual| visual.from.max(visual.to)).map(|at| {
                if by_row {
                    self.line_end(row(at))
                } else {
                    at
                }
            }),
            '.' => self.vim.last_change,
            '^' => self.vim.last_insert,
            name => self.vim.marks.get(&name).copied(),
        };
        at.map(|at| at.min(self.buffer.len_chars()))
    }

    /// 标记在第几行。
    pub fn mark_row(&self, name: char) -> Option<usize> {
        Some(self.buffer.char_to_pos(self.mark(name)?).0)
    }

    /// 跳走之前记下现在的位置，按 `''` 回来。
    pub(super) fn mark_jump(&mut self, from: usize) {
        self.vim.marks.insert('\'', from);
    }

    pub(super) fn follow_vim(&mut self, changes: &[TextChange]) {
        self.vim.follow_changes(changes);
    }

    /// 普通模式里光标不停在行尾，除非是空行。
    fn put_carets_on_chars(&mut self) {
        let stays = |cursor: &Cursor| {
            let visual = cursor.selection.as_ref();
            let visual = visual.is_some_and(|s| s.granularity().follows_caret() || !s.is_empty());
            visual || cursor.pos.1 <= self.last_col(cursor.pos.0)
        };
        let cursors = self.cursors();
        if cursors.iter().all(stays) {
            return;
        }
        let cursors = cursors.into_iter().map(|cursor| match stays(&cursor) {
            true => cursor,
            false => Cursor {
                pos: (cursor.pos.0, self.last_col(cursor.pos.0)),
                ..cursor
            },
        });
        let cursors = cursors.collect();
        self.set_cursors(cursors);
    }

    fn toggle_visual(&mut self, kind: VisualKind) -> bool {
        let granularity = match kind {
            VisualKind::Char => Granularity::Cell,
            VisualKind::Line => Granularity::Row,
        };
        let toggled = self.cursors().into_iter().map(|cursor| {
            let current = cursor.selection.as_ref().map(|s| s.granularity());
            if current == Some(granularity) {
                return Cursor::at(cursor.pos);
            }
            let cursor = self.as_visual(&cursor);
            let origin = cursor.selection.as_ref().map_or(cursor.pos, |s| s.origin());
            self.visual(origin, cursor.pos, granularity)
        });
        let toggled = toggled.collect();
        self.set_cursors(toggled);
        true
    }

    fn reselect(&mut self) -> bool {
        let Some(last) = self.vim.last_visual else {
            return false;
        };
        let pos = |at: usize| self.buffer.char_to_pos(at.min(self.buffer.len_chars()));
        let cursor = self.visual(pos(last.from), pos(last.to), last.granularity);
        self.set_cursors(vec![cursor]);
        true
    }

    /// 选中的内容；没有选中时没有。
    fn selected_clip(&self) -> Option<Clip> {
        if !self.has_any_selection() {
            return None;
        }
        let by_line = self
            .buffer
            .selection()
            .is_some_and(|s| s.granularity() == Granularity::Row);
        // 文件最后那个换行符换不掉。
        let end = self.line_end(self.last_row());
        let ranges = self.cursor_ranges().map(|range| match by_line {
            true => range,
            false => range.start.min(end)..range.end.min(end),
        });
        let mut ranges: Vec<Range<usize>> = ranges.collect();
        ranges.sort_unstable_by_key(|range| range.start);
        let pieces = ranges.into_iter().map(|range| {
            let mut text = self.buffer.rope().slice(range).to_string();
            if by_line && !text.ends_with('\n') {
                text.push('\n');
            }
            text.replace("\r\n", "\n")
        });
        Some(Clip {
            pieces: pieces.collect(),
            by_line,
        })
    }

    /// 把光标放到开始打字的地方。返回有没有另开一行。
    fn go_insert(&mut self, at: InsertAt, config: &EditorConfig) -> bool {
        let carets = self.cursors().into_iter().map(|cursor| {
            // 选了几个字时，`I` 去第一行的开头，`A` 去最后一个字后面。
            let (start, end) = match cursor.selection.as_ref().map(|s| s.origin()) {
                Some(origin) if cursor.selected().is_some() => match cursor.pos < origin {
                    true => (cursor.pos, origin),
                    false => ((origin.0, 0), cursor.pos),
                },
                _ => (cursor.pos, cursor.pos),
            };
            let end = (end.0, end.1 + 1);
            let len = |row: usize| self.buffer.line_grapheme_len(row);
            let pos = match at {
                InsertAt::Caret | InsertAt::RowAbove => start,
                InsertAt::AfterCaret => (end.0, end.1.min(len(end.0))),
                InsertAt::Indent => self.buffer.char_to_pos(self.indent_end(start.0)),
                InsertAt::LineEnd => (cursor.pos.0, len(cursor.pos.0)),
                InsertAt::RowBelow => (cursor.pos.0, len(cursor.pos.0)),
                InsertAt::LastInsert => match self.vim.last_insert {
                    Some(at) => self.buffer.char_to_pos(at),
                    None => cursor.pos,
                },
            };
            Cursor::at(pos)
        });
        let carets = carets.collect();
        self.set_cursors(carets);
        match at {
            InsertAt::RowBelow => {
                self.insert_newline(config);
            }
            InsertAt::RowAbove => {
                let line_break = self.buffer.line_break();
                self.edit_at_cursors(config.tab_size, |tab, range| {
                    let row = tab.buffer.rope().char_to_line(range.start);
                    let start = tab.buffer.rope().line_to_char(row);
                    let indent = match config.auto_indent {
                        true => tab.line_indent_before(tab.indent_end(row)),
                        false => String::new(),
                    };
                    let caret = indent.chars().count();
                    CursorEdit {
                        range: start..start,
                        inserted: indent + line_break,
                        selected: caret..caret,
                    }
                });
            }
            _ => return false,
        }
        true
    }

    /// 在每个光标处把 `typed` 再打一遍。
    fn type_again(&mut self, typed: &str, tab_size: u8) {
        self.edit_at_cursors(tab_size, |_, range| CursorEdit::replace(range, typed));
    }

    /// 把刚打的字再重复 `times` 遍；另开了一行的，每遍各占一行。
    fn repeat_typed(&mut self, typed: &str, times: usize, by_row: bool, tab_size: u8) {
        let line_break = self.buffer.line_break();
        self.edit_at_cursors(tab_size, |tab, range| {
            if !by_row {
                return CursorEdit::replace(range, typed.repeat(times));
            }
            let row = tab.buffer.rope().char_to_line(range.start);
            let indent = match typed.trim().is_empty() {
                true => String::new(),
                false => tab.line_indent_before(tab.indent_end(row)),
            };
            let text = typed.trim_start_matches([' ', '\t']);
            let end = tab.line_end(row);
            CursorEdit::replace(
                end..end,
                format!("{line_break}{indent}{text}").repeat(times),
            )
        });
    }

    /// 光标所在的行只有空白时清空它。
    fn trim_blank_rows(&mut self, tab_size: u8) {
        self.edit_at_cursors(tab_size, |tab, range| {
            let row = tab.buffer.rope().char_to_line(range.start);
            let start = tab.buffer.rope().line_to_char(row);
            match tab.buffer.line(row).trim().is_empty() {
                true => CursorEdit::replace(start..tab.line_end(row), ""),
                false => CursorEdit::move_to(range.start),
            }
        });
    }

    /// 撤销或重做一整组，光标停在改动的第一行。
    fn travel_group(&mut self, step: HistoryStep, tab_size: u8) {
        let origin = step.origin.first().copied();
        let single = step.origin.len() <= 1;
        let span = changed_span(&step.changes);
        let breaks_first = |span: &Range<usize>| {
            let mut changes = step.changes.iter();
            changes.any(|change| {
                let texts = [change.inserted.as_str(), change.deleted.as_str()];
                let starts = |text: &str| text.starts_with(['\n', '\r']);
                change.start == span.start && texts.into_iter().any(starts)
            })
        };
        let after_break = span.as_ref().is_some_and(breaks_first);
        self.travel(Some(step), tab_size);
        let (Some(span), Some(origin), true) = (span, origin, single) else {
            return;
        };
        let (mut row, col) = self.buffer.char_to_pos(span.start);
        // 改动从换行符开始，说的其实是下一行。
        if after_break && col > 0 && col == self.buffer.line_grapheme_len(row) {
            row += 1;
        }
        if origin.0 + 1 == row {
            row -= 1;
        }
        let row = row.min(self.last_row());
        let col = match origin.0 == row {
            true => origin.1.min(self.last_col(row)),
            false => self.indent_col(row),
        };
        self.set_cursors(vec![Cursor::at((row, col))]);
        self.follow_cursor(tab_size);
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/editor/vim.rs"]
mod tests;
