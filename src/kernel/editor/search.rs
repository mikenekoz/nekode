//! 编辑器里的查找和替换。

use super::state::{
    EditorPaneState, EditorTabState, SearchBarField, SearchBarMode, SearchBarState, TabId,
};
use super::viewport::ScreenRow;
use crate::core::edit::Motion;
use crate::core::{text_input, Command};
use crate::models::{Cursor, Match, SearchQuery, TextChange};

/// 搜索结果是在哪一份文字里、按什么条件找出来的。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SearchedText {
    query: SearchQuery,
    tab: TabId,
    version: u64,
}

/// 正在输入 `/` 或 `?` 后面的内容。
#[derive(Debug)]
pub(super) struct SearchPrompt {
    /// 是在哪一份文字里开始的。换了标签页或正文变了，就回不去了。
    tab: TabId,
    version: u64,
    /// 开始之前的光标和滚动位置，取消时放回去。
    cursors: Vec<Cursor>,
    top: ScreenRow,
    /// 什么都没输入就确认时，用上次的条件。
    previous: SearchQuery,
}

impl SearchBarState {
    pub fn height(&self) -> u16 {
        match self.mode {
            _ if !self.visible => 0,
            SearchBarMode::Search => 1,
            SearchBarMode::Replace => 2,
        }
    }

    /// 正在输入 `/` 后面的内容。
    pub fn is_prompting(&self) -> bool {
        self.prompt.is_some()
    }

    pub fn show(&mut self, mode: SearchBarMode) {
        self.visible = true;
        self.mode = mode;
        self.focus(SearchBarField::Search);
    }

    /// 关掉搜索栏，输入过的内容留着下次用。
    pub fn hide(&mut self) {
        self.visible = false;
        self.prompt = None;
        self.clear_results();
    }

    /// 不再标出结果，`n` 还能接着找。
    pub fn stop_highlighting(&mut self) -> bool {
        std::mem::take(&mut self.lingers)
    }

    /// 接下来往后找 `query`，先不标出来。
    pub fn search_next(&mut self, query: SearchQuery) {
        self.query = query;
        self.forward = true;
        self.lingers = false;
    }

    fn clear_results(&mut self) {
        self.matches.clear();
        self.current_match_index = None;
        self.last_error = None;
        self.searched = None;
    }

    fn focus(&mut self, field: SearchBarField) {
        self.focused_field = field;
        self.cursor_pos = self.focused_text().len();
    }

    fn focused_text(&self) -> &str {
        match self.focused_field {
            SearchBarField::Search => &self.query.pattern,
            SearchBarField::Replace => &self.replace_text,
        }
    }

    fn edit_focused<R>(&mut self, edit: impl FnOnce(&mut String, &mut usize) -> R) -> R {
        let text = match self.focused_field {
            SearchBarField::Search => &mut self.query.pattern,
            SearchBarField::Replace => &mut self.replace_text,
        };
        edit(text, &mut self.cursor_pos)
    }

    /// 和 `edit_focused` 一样，但是会改到文字。自己写的搜索词不再要求整个词都一样。
    fn change_focused<R>(&mut self, edit: impl FnOnce(&mut String, &mut usize) -> R) -> R {
        self.query.whole_word &= self.focused_field != SearchBarField::Search;
        self.edit_focused(edit)
    }

    pub fn insert(&mut self, inserted: &str) {
        self.change_focused(|text, cursor| text_input::insert(text, cursor, inserted));
    }

    /// 处理搜索栏自己的命令，返回有没有变化。
    pub fn apply_command(&mut self, command: Command) -> bool {
        match command {
            Command::EditorSearchBarBackspace => self.change_focused(text_input::backspace),
            Command::EditorSearchBarDeleteForward => {
                self.change_focused(|text, cursor| text_input::delete(text, *cursor))
            }
            Command::EditorSearchBarCursorLeft => {
                self.edit_focused(|text, cursor| text_input::move_left(text, cursor))
            }
            Command::EditorSearchBarCursorRight => {
                self.edit_focused(|text, cursor| text_input::move_right(text, cursor))
            }
            Command::EditorSearchBarCursorHome => text_input::move_to(&mut self.cursor_pos, 0),
            Command::EditorSearchBarCursorEnd => {
                self.edit_focused(|text, cursor| text_input::move_to(cursor, text.len()))
            }
            Command::EditorSearchBarToggleCaseSensitive => {
                self.query.case_sensitive = !self.query.case_sensitive;
                true
            }
            Command::EditorSearchBarToggleRegex => {
                self.query.is_regex = !self.query.is_regex;
                true
            }
            Command::EditorSearchBarToggleReplaceMode => {
                if self.mode == SearchBarMode::Search {
                    self.mode = SearchBarMode::Replace;
                } else {
                    self.show(SearchBarMode::Search);
                }
                true
            }
            Command::EditorSearchBarSwitchField if self.mode == SearchBarMode::Replace => {
                self.focus(match self.focused_field {
                    SearchBarField::Search => SearchBarField::Replace,
                    SearchBarField::Replace => SearchBarField::Search,
                });
                true
            }
            _ => false,
        }
    }

    /// 从第 `at` 个字节往一边数第 `count` 处，到头后绕回另一端。
    fn nth_from(&self, at: usize, forward: bool, count: usize) -> Option<usize> {
        let total = self.matches.len();
        if total == 0 {
            return None;
        }
        let steps = count.saturating_sub(1) % total;
        let index = match forward {
            true => self.matches.partition_point(|m| m.start <= at) + steps,
            false => {
                let before = self.matches.partition_point(|m| m.start < at);
                before + 2 * total - 1 - steps
            }
        };
        Some(index % total)
    }

    fn current_match(&self) -> Option<Match> {
        self.matches.get(self.current_match_index?).copied()
    }
}

impl EditorPaneState {
    /// 打开搜索栏。选中了文字就直接找它。
    pub(super) fn show_search_bar(&mut self, mode: SearchBarMode) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if let Some(selected) = tab.selected_words() {
                self.search_bar.query.is_regex = false;
                self.search_bar.query.whole_word = false;
                self.search_bar.query.pattern = selected;
                let start = tab.buffer.selection().map(|selection| selection.range().0);
                tab.set_cursors(start.into_iter().map(Cursor::at).collect());
            }
        }
        self.search_bar.show(mode);
    }

    /// `/` 和 `?`：打开搜索栏，等着输入。
    pub(super) fn start_search(&mut self, forward: bool) -> bool {
        let Some(tab) = self.tabs.get(self.active) else {
            return false;
        };
        let bar = &mut self.search_bar;
        let previous = SearchQuery {
            pattern: String::new(),
            whole_word: false,
            ..bar.query
        };
        bar.prompt = Some(SearchPrompt {
            tab: tab.id,
            version: tab.edit_version,
            cursors: tab.cursors(),
            top: tab.viewport.top(),
            previous: std::mem::replace(&mut bar.query, previous),
        });
        bar.forward = forward;
        bar.show(SearchBarMode::Search);
        true
    }

    /// 边输入边找时，每次都从原来的位置找起。
    pub(super) fn return_to_prompt(&mut self) {
        let Some(prompt) = &self.search_bar.prompt else {
            return;
        };
        let is_same =
            |tab: &&mut EditorTabState| (tab.id, tab.edit_version) == (prompt.tab, prompt.version);
        if let Some(tab) = self.tabs.get_mut(self.active).filter(is_same) {
            tab.set_cursors(prompt.cursors.clone());
            tab.viewport.scroll_to(prompt.top);
        }
    }

    /// 没有确认就关掉：条件和位置都放回去。
    pub(super) fn cancel_search(&mut self) {
        self.return_to_prompt();
        if let Some(prompt) = self.search_bar.prompt.take() {
            self.search_bar.query = prompt.previous;
        }
    }

    /// 回车：关掉搜索栏，跳到第一处。
    pub(super) fn confirm_search(&mut self, tab_size: u8) -> bool {
        self.return_to_prompt();
        let Some(prompt) = self.search_bar.prompt.take() else {
            return false;
        };
        if self.search_bar.query.pattern.is_empty() {
            self.search_bar.query = prompt.previous;
        }
        self.search_bar.hide();
        let motion = Motion::Search { reversed: false };
        let found = self.search_motion(motion, 1);
        if let (Some(motion), Some(tab)) = (found, self.active_tab_mut()) {
            let command = match tab.has_visual() {
                true => Command::Select(motion, 1),
                false => Command::Move(motion, 1),
            };
            tab.apply_cursor_command(&command, tab_size);
        }
        true
    }

    /// `n` `*` 这些去哪里。找过之后结果一直标着。
    pub(super) fn search_motion(&mut self, motion: Motion, count: usize) -> Option<Motion> {
        let tab = self.tabs.get(self.active)?;
        let mut from = tab.buffer.cursor_char_offset();
        let forward = match motion {
            Motion::Search { reversed } => self.search_bar.forward != reversed,
            Motion::WordAtCaret { forward, whole } => {
                let (start, word) = match tab.selected_words() {
                    Some(selected) => (tab.cursor_ranges().next()?.start, selected),
                    None => tab.word_at_caret()?,
                };
                from = start;
                self.search_bar.query = SearchQuery {
                    pattern: word,
                    case_sensitive: true,
                    is_regex: false,
                    whole_word: whole && !tab.buffer.has_selection(),
                };
                self.search_bar.forward = forward;
                forward
            }
            motion => return Some(motion),
        };
        self.search_bar.lingers = true;
        self.refresh_search();
        let rope = self.tabs.get(self.active)?.buffer.rope().clone();
        let bar = &mut self.search_bar;
        let index = bar.nth_from(rope.char_to_byte(from), forward, count)?;
        bar.current_match_index = Some(index);
        let found = bar.matches[index];
        Some(Motion::Offset(rope.byte_to_char(found.start)))
    }

    /// 搜索条件、正文或标签页变了，就重新找一遍。光标之后的第一处成为当前匹配。
    pub(super) fn refresh_search(&mut self) -> bool {
        let bar = &mut self.search_bar;
        let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|_| bar.visible || bar.lingers)
        else {
            let had_results = bar.searched.is_some();
            bar.clear_results();
            return had_results;
        };
        let searched = SearchedText {
            query: bar.query.clone(),
            tab: tab.id,
            version: tab.edit_version,
        };
        if bar.searched.as_ref() == Some(&searched) {
            return false;
        }
        bar.clear_results();
        if !bar.query.pattern.is_empty() {
            match bar.query.compile() {
                Ok(matcher) => bar.matches = matcher.find(&tab.buffer.text()).collect(),
                Err(error) => bar.last_error = Some(error),
            }
        }
        let next = bar.matches.partition_point(is_before_cursor(tab));
        bar.current_match_index = match next < bar.matches.len() {
            // 边输入 `?` 边看的，就是回车之后会去的那一处。
            _ if bar.is_prompting() => {
                let at = tab
                    .buffer
                    .rope()
                    .char_to_byte(tab.buffer.cursor_char_offset());
                bar.nth_from(at, bar.forward, 1)
            }
            true => Some(next),
            false => (!bar.matches.is_empty()).then_some(0),
        };
        bar.searched = Some(searched);
        true
    }

    /// 跳到下一处或上一处，到头后绕回另一端。
    pub(super) fn step_match(&mut self, forward: bool, tab_size: u8) -> bool {
        let count = self.search_bar.matches.len();
        let Some(tab) = self.tabs.get(self.active).filter(|_| count > 0) else {
            return false;
        };
        let current = self.search_bar.current_match_index;
        let next = match current.filter(|_| self.is_at_current_match()) {
            Some(index) if forward => index + 1,
            Some(index) => index + count - 1,
            // 光标被移到了别处，从光标那里接着找。
            None => {
                let next = self
                    .search_bar
                    .matches
                    .partition_point(is_before_cursor(tab));
                next + if forward { 0 } else { count - 1 }
            }
        };
        self.search_bar.current_match_index = Some(next % count);
        self.goto_current_match(tab_size)
    }

    pub(super) fn goto_current_match(&mut self, tab_size: u8) -> bool {
        let found = self.search_bar.current_match();
        let (Some(found), Some(tab)) = (found, self.active_tab_mut()) else {
            return false;
        };
        tab.goto_byte_offset(found.start, tab_size);
        true
    }

    fn is_at_current_match(&self) -> bool {
        let found = self.search_bar.current_match();
        let (Some(found), Some(tab)) = (found, self.active_tab()) else {
            return false;
        };
        let start = tab.buffer.rope().byte_to_char(found.start);
        tab.buffer.cursor() == tab.buffer.char_to_pos(start)
    }

    /// 换掉当前这一处，然后跳到下一处。光标不在它上面时先跳过去，看清楚要换的是哪里。
    pub(super) fn replace_current(&mut self, tab_size: u8) -> bool {
        let Some(found) = self.search_bar.current_match() else {
            return false;
        };
        if self.is_at_current_match() {
            if !self.replace_matches(&[found], tab_size) {
                // 换上去的和原来一样，这一处就算换过了。
                return self.step_match(true, tab_size);
            }
            // 从换上去的内容后面接着找，不要又找到它自己。
            if let Some(tab) = self.active_tab_mut() {
                let end = tab.last_changes.first().map(TextChange::new_end);
                let end = end.map(|end| tab.buffer.rope().char_to_byte(end));
                tab.goto_byte_offset(end.unwrap_or(found.end), tab_size);
            }
            self.refresh_search();
        }
        self.goto_current_match(tab_size)
    }

    pub(super) fn replace_all(&mut self, tab_size: u8) -> bool {
        let matches = self.search_bar.matches.clone();
        self.replace_matches(&matches, tab_size)
    }

    fn replace_matches(&mut self, matches: &[Match], tab_size: u8) -> bool {
        let Ok(matcher) = self.search_bar.query.compile() else {
            return false;
        };
        let template = self.search_bar.replace_text.clone();
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let text = tab.buffer.text();
        let rope = tab.buffer.rope();
        let edits = matches.iter().map(|found| {
            let range = rope.byte_to_char(found.start)..rope.byte_to_char(found.end);
            (range, matcher.replacement(&text, found, &template))
        });
        let edits = edits.collect();
        tab.replace_ranges(edits, tab_size)
    }
}

impl EditorTabState {
    fn has_visual(&self) -> bool {
        self.has_any_selection() || self.cursors()[0].follows_caret()
    }

    /// 光标下的词，光标不在词上时是这一行后面的第一个，连同它从哪里开始。
    fn word_at_caret(&self) -> Option<(usize, String)> {
        let (row, _) = self.buffer.cursor();
        let line_start = self.buffer.rope().line_to_char(row);
        let col = self.buffer.cursor_char_offset() - line_start;
        let line: Vec<char> = self.buffer.line(row).chars().collect();
        let is_word = |ch: &char| ch.is_alphanumeric() || *ch == '_';
        let from = col + line.get(col..)?.iter().position(is_word)?;
        let before = line[..from]
            .iter()
            .rev()
            .take_while(|ch| is_word(ch))
            .count();
        let start = from - before;
        let word = line[start..].iter().take_while(|ch| is_word(ch));
        Some((line_start + start, word.collect()))
    }

    /// 选中的一段文字，拿来当搜索词。选了多行的不算，那多半是要改它而不是找它。
    pub fn selected_words(&self) -> Option<String> {
        let selected = self.buffer.get_selection_text()?;
        (!selected.contains('\n')).then_some(selected)
    }
}

fn is_before_cursor(tab: &EditorTabState) -> impl Fn(&Match) -> bool {
    let cursor = tab.buffer.pos_to_char(tab.buffer.cursor());
    let cursor = tab.buffer.rope().char_to_byte(cursor);
    move |found| found.start < cursor
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/search.rs"]
mod tests;
