//! 光标处的代码环境。

use crate::kernel::editor::EditorTabState;
use crate::kernel::language::LanguageId;
use ropey::Rope;
use std::ops::Range;
use unicode_xid::UnicodeXID;

/// 光标在成员访问符号后面，或在它后面的名字里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberAccess {
    Dot,
    Scope,
    /// `->`，只有 C 和 C++ 里才算。
    Arrow,
}

/// 光标处的代码环境。查语法树不便宜，每次按键只算一次，各处判断共用。
#[derive(Debug, Clone)]
pub struct CodeContext<'a> {
    pub tab: &'a EditorTabState,
    /// 光标的字符偏移。
    pub cursor: usize,
    pub in_string_or_comment: bool,
    /// 光标所在的名字。
    pub word: Option<Range<usize>>,
    pub member_access: Option<MemberAccess>,
}

impl<'a> CodeContext<'a> {
    pub fn at_cursor(tab: &'a EditorTabState) -> Self {
        let rope = tab.buffer.rope();
        let cursor = tab.buffer.pos_to_char(tab.buffer.cursor());
        let word = word_at(rope, cursor);
        let before_word = word.as_ref().map(|word| word.start);
        let has_arrow = matches!(tab.language(), Some(LanguageId::C | LanguageId::Cpp));
        Self {
            tab,
            cursor,
            in_string_or_comment: tab.writes_string_or_comment_at_char(cursor),
            member_access: member_access_before(rope, cursor)
                .or_else(|| member_access_before(rope, before_word?))
                .filter(|access| *access != MemberAccess::Arrow || has_arrow),
            word,
        }
    }

    /// 光标在名字里，或者正要写一个成员的名字。
    pub fn is_on_name(&self) -> bool {
        self.word.is_some() || self.member_access.is_some()
    }

    /// 这一行光标前面的内容。
    pub fn line_before_cursor(&self) -> String {
        let rope = self.tab.buffer.rope();
        let start = rope.line_to_char(rope.char_to_line(self.cursor));
        rope.slice(start..self.cursor).to_string()
    }
}

fn word_at(rope: &Rope, cursor: usize) -> Option<Range<usize>> {
    let is_word = |ch: &char| *ch == '_' || ch.is_xid_continue();
    let before = rope.chars_at(cursor).reversed().take_while(is_word);
    let after = rope.chars_at(cursor).take_while(is_word);
    let word = cursor - before.count()..cursor + after.count();
    let first = rope.get_char(word.start).filter(|_| !word.is_empty())?;
    (first == '_' || first.is_xid_start()).then_some(word)
}

fn member_access_before(rope: &Rope, cursor: usize) -> Option<MemberAccess> {
    let mut before = rope.chars_at(cursor).reversed();
    match (before.next()?, before.next()) {
        ('.', _) => Some(MemberAccess::Dot),
        (':', Some(':')) => Some(MemberAccess::Scope),
        ('>', Some('-')) => Some(MemberAccess::Arrow),
        _ => None,
    }
}
