//! 代码片段：带占位符的文字，以及插入之后用 Tab 在占位符之间跳转。

use super::state::EditorTabState;
use crate::kernel::language::IndentUnit;
use crate::models::{Cursor, TextChange};
use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;

/// 一个占位符，位置是字符偏移。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tabstop {
    pub index: u32,
    pub start: usize,
    pub end: usize,
}

/// 展开之后的片段，换行都是 `\n`。占位符按跳转的顺序排列，`$0` 在最后，编号不重复。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    pub tabstops: Vec<Tabstop>,
}

impl Snippet {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.replace("\r\n", "\n"),
            tabstops: Vec::new(),
        }
    }

    /// 解析 LSP 的片段语法：`$1`、`${1:默认值}`、`${1|选项,…|}`，`${变量:默认值}` 只留默认值。
    pub fn parse(source: &str) -> Self {
        let mut parser = Parser {
            source: source.chars().peekable(),
            snippet: Self::default(),
            len: 0,
        };
        parser.parse(false);
        let mut snippet = parser.snippet;
        // 同一个编号出现多次时，留下带默认值的那个。
        let order = |stop: &Tabstop| (stop.index == 0, stop.index, stop.start == stop.end);
        snippet.tabstops.sort_by_key(order);
        snippet.tabstops.dedup_by_key(|stop| stop.index);
        snippet
    }

    /// 改成适合插入的样子：换行符用 `line_break`，第二行起都加上 `indent`；本来就缩进好的不动。
    /// 文件用空格缩进时，行首的 Tab 换成空格。
    pub fn placed(self, indent: &str, line_break: &str, unit: IndentUnit) -> Self {
        let is_indented = |line: &str| line.trim().is_empty() || line.starts_with(indent);
        let is_ready = self.text.split('\n').skip(1).all(is_indented);
        let new_line = format!("{line_break}{}", if is_ready { "" } else { indent });
        let level = match unit {
            IndentUnit::Tabs(_) => "\t".to_string(),
            IndentUnit::Spaces(_) => unit.text(),
        };

        let mut text = String::new();
        // 原来的每个字符，现在是第几个。
        let mut moved = Vec::new();
        let mut len = 0;
        let mut at_line_start = false;
        for ch in self.text.chars() {
            moved.push(len);
            let start = text.len();
            match ch {
                '\n' => text.push_str(&new_line),
                '\t' if at_line_start => text.push_str(&level),
                ch => text.push(ch),
            }
            at_line_start = ch == '\n' || at_line_start && ch == '\t';
            len += text[start..].chars().count();
        }
        moved.push(len);
        let tabstops = self.tabstops.iter().map(|stop| Tabstop {
            index: stop.index,
            start: moved[stop.start],
            end: moved[stop.end],
        });
        Self {
            tabstops: tabstops.collect(),
            text,
        }
    }
}

struct Parser<'a> {
    source: Peekable<Chars<'a>>,
    snippet: Snippet,
    /// 已经展开的字符数。
    len: usize,
}

impl Parser<'_> {
    fn push(&mut self, ch: char) {
        self.snippet.text.push(ch);
        self.len += 1;
    }

    /// `nested` 时读到配对的 `}` 为止，否则读到结尾。
    fn parse(&mut self, nested: bool) {
        while let Some(ch) = self.source.next() {
            match ch {
                '\r' if self.source.peek() == Some(&'\n') => {}
                '}' if nested => return,
                '\\' => {
                    let escaped = self.source.next_if(|ch| "\\$}{,|".contains(*ch));
                    self.push(escaped.unwrap_or(ch));
                }
                '$' => match self.source.peek() {
                    Some('{') => {
                        self.source.next();
                        self.placeholder();
                    }
                    Some(ch) if ch.is_ascii_digit() => {
                        let index = self.name(|ch| ch.is_ascii_digit());
                        self.add_tabstop(&index, self.len);
                    }
                    _ => self.push(ch),
                },
                _ => self.push(ch),
            }
        }
    }

    /// `${` 之后的部分。
    fn placeholder(&mut self) {
        let name = self.name(|ch| ch == '_' || ch.is_alphanumeric());
        let start = self.len;
        match self.source.next() {
            Some(':') => self.parse(true),
            Some('|') => {
                let first = self.name(|ch| !matches!(ch, ',' | '|'));
                first.chars().for_each(|ch| self.push(ch));
                self.source.by_ref().find(|ch| *ch == '}');
            }
            Some('}') | None => {}
            // 变量的正则替换之类，不支持，跳过。
            Some(_) => {
                self.source.by_ref().find(|ch| *ch == '}');
            }
        }
        self.add_tabstop(&name, start);
    }

    fn name(&mut self, is_part: impl Fn(char) -> bool) -> String {
        let next = || self.source.next_if(|ch| is_part(*ch));
        std::iter::from_fn(next).collect()
    }

    fn add_tabstop(&mut self, index: &str, start: usize) {
        if let Ok(index) = index.parse() {
            self.snippet.tabstops.push(Tabstop {
                index,
                start,
                end: self.len,
            });
        }
    }
}

/// 正在逐个填写的占位符，位置是在文件里的字符偏移。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SnippetSession {
    tabstops: Vec<Tabstop>,
    active: usize,
}

impl EditorTabState {
    /// 把 `range` 换成片段，光标停在它后面，或者跳到第一个占位符。
    /// `others` 是一起做的别的改动，比如加上 import，从前到后排列。
    pub(crate) fn insert_snippet(
        &mut self,
        range: Range<usize>,
        snippet: &Snippet,
        mut others: Vec<(Range<usize>, String)>,
        tab_size: u8,
    ) -> bool {
        others.retain(|(other, _)| other.end <= range.start || range.end <= other.start);
        let index = others.partition_point(|(other, _)| other.end <= range.start);
        let before = others[..index].iter();
        let start = before.fold(range.start, |at, (other, text)| {
            at - other.len() + text.chars().count()
        });
        others.insert(index, (range, snippet.text.clone()));

        let changed = self.replace_ranges(others, tab_size);
        let end = start + snippet.text.chars().count();
        let mut cursors = self.cursors();
        cursors[0] = Cursor::at(self.buffer.char_to_pos(end));
        self.set_cursors(cursors);
        self.begin_snippet(start, snippet, tab_size);
        changed
    }

    /// 片段刚插入到 `start`：光标跳到第一个占位符，之后可以用 Tab 逐个跳。
    fn begin_snippet(&mut self, start: usize, snippet: &Snippet, tab_size: u8) {
        let tabstops = snippet.tabstops.iter().map(|stop| Tabstop {
            index: stop.index,
            start: start + stop.start,
            end: start + stop.end,
        });
        let tabstops: Vec<Tabstop> = tabstops.collect();
        let Some(first) = tabstops.first().copied() else {
            return;
        };
        // 只有 `$0` 时光标放过去就完了，没有可跳的。
        self.snippet_session = (first.index > 0).then_some(SnippetSession {
            tabstops,
            active: 0,
        });
        self.select_tabstop(first, tab_size);
    }

    pub(crate) fn cancel_snippet_session(&mut self) {
        self.snippet_session = None;
    }

    /// 正在填写的占位符，用来在编辑区标出来。
    pub fn active_tabstop(&self) -> Option<Range<(usize, usize)>> {
        let session = self.snippet_session.as_ref()?;
        let stop = session.tabstops[session.active];
        let start = self.buffer.char_to_pos(stop.start);
        Some(start..self.buffer.char_to_pos(stop.end))
    }

    pub(super) fn snippet_move_next(&mut self, tab_size: u8) -> bool {
        let Some(session) = self.snippet_session.as_mut() else {
            return false;
        };
        let Some(next) = session.tabstops.get(session.active + 1).copied() else {
            self.snippet_session = None;
            return false;
        };
        session.active += 1;
        self.select_tabstop(next, tab_size);
        true
    }

    pub(super) fn snippet_move_prev(&mut self, tab_size: u8) -> bool {
        let Some(session) = self.snippet_session.as_mut() else {
            return false;
        };
        let Some(active) = session.active.checked_sub(1) else {
            return false;
        };
        session.active = active;
        let stop = session.tabstops[active];
        self.select_tabstop(stop, tab_size);
        true
    }

    fn select_tabstop(&mut self, stop: Tabstop, tab_size: u8) {
        let start = self.buffer.char_to_pos(stop.start);
        let end = self.buffer.char_to_pos(stop.end);
        self.set_cursors(vec![Cursor::selecting(start, end)]);
        self.viewport.follow_cursor = true;
        self.follow_cursor(tab_size);
    }

    /// 正文改了：改在当前占位符里就跟着调整，改到别处就不再跳转。
    pub(super) fn snippet_apply_edit(&mut self, changes: &[TextChange]) {
        let Some(session) = self.snippet_session.as_mut() else {
            return;
        };
        let [change] = changes else {
            self.snippet_session = None;
            return;
        };
        let (start, end) = (change.start, change.end());
        let active = session.tabstops[session.active];
        let is_inside = active.start <= start && end <= active.end;
        // 到了 `$0` 就是写完了。
        if !is_inside || active.index == 0 {
            self.snippet_session = None;
            return;
        }

        let shift = |offset: usize| offset - end + change.new_end();
        for (idx, stop) in session.tabstops.iter_mut().enumerate() {
            let is_around = stop.start <= active.start && active.end <= stop.end;
            if idx != session.active && stop.start >= active.end {
                stop.start = shift(stop.start);
                stop.end = shift(stop.end);
            } else if idx == session.active || is_around {
                stop.end = shift(stop.end);
            } else if stop.end > active.start {
                // 套在里面的占位符，改动之后说不清还在不在。
                self.snippet_session = None;
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/snippet.rs"]
mod tests;
