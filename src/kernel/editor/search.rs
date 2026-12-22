//! 编辑器里的查找和替换。

use super::state::{
    EditorPaneState, EditorTabState, SearchBarField, SearchBarMode, SearchBarState, TabId,
};
use crate::core::{text_input, Command};
use crate::models::{Cursor, Match, SearchQuery, TextChange};

/// 搜索结果是在哪一份文字里、按什么条件找出来的。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SearchedText {
    query: SearchQuery,
    tab: TabId,
    version: u64,
}

impl SearchBarState {
    pub fn height(&self) -> u16 {
        match self.mode {
            _ if !self.visible => 0,
            SearchBarMode::Search => 1,
            SearchBarMode::Replace => 2,
        }
    }

    pub fn show(&mut self, mode: SearchBarMode) {
        self.visible = true;
        self.mode = mode;
        self.focus(SearchBarField::Search);
    }

    /// 关掉搜索栏，输入过的内容留着下次用。
    pub fn hide(&mut self) {
        self.visible = false;
        self.clear_results();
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

    pub fn insert(&mut self, inserted: &str) {
        self.edit_focused(|text, cursor| text_input::insert(text, cursor, inserted));
    }

    /// 处理搜索栏自己的命令，返回有没有变化。
    pub fn apply_command(&mut self, command: Command) -> bool {
        match command {
            Command::EditorSearchBarBackspace => self.edit_focused(text_input::backspace),
            Command::EditorSearchBarDeleteForward => {
                self.edit_focused(|text, cursor| text_input::delete(text, *cursor))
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
                self.search_bar.query.pattern = selected;
                let start = tab.buffer.selection().map(|selection| selection.range().0);
                tab.set_cursors(start.into_iter().map(Cursor::at).collect());
            }
        }
        self.search_bar.show(mode);
    }

    /// 搜索条件、正文或标签页变了，就重新找一遍。光标之后的第一处成为当前匹配。
    pub(super) fn refresh_search(&mut self) -> bool {
        let bar = &mut self.search_bar;
        let Some(tab) = self.tabs.get(self.active).filter(|_| bar.visible) else {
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
            self.replace_matches(&[found], tab_size);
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
        let matches = std::mem::take(&mut self.search_bar.matches);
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
