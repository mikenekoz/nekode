//! 光标附近的语法环境：标识符边界、成员访问、`#include` / `import` 行。直接看文字，不需要语法树。

use crate::kernel::language::LanguageId;
use ropey::Rope;
use unicode_xid::UnicodeXID;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxMemberAccessKind {
    Dot,
    Scope,
    Arrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxIncludeDelimiter {
    Angle,
    Quote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyntaxDirectiveContext {
    #[default]
    None,
    Directive,
    Import,
    Include {
        bounds: Option<(usize, usize)>,
        delimiter: Option<SyntaxIncludeDelimiter>,
    },
}

pub(crate) fn identifier_bounds_at(rope: &Rope, char_offset: usize) -> Option<(usize, usize)> {
    let len_chars = rope.len_chars();
    let cursor = char_offset.min(len_chars);

    let mut start = cursor;
    while start > 0 {
        let ch = rope.char(start - 1);
        if ch == '_' || UnicodeXID::is_xid_continue(ch) {
            start = start.saturating_sub(1);
        } else {
            break;
        }
    }

    let mut end = cursor;
    while end < len_chars {
        let ch = rope.char(end);
        if ch == '_' || UnicodeXID::is_xid_continue(ch) {
            end = end.saturating_add(1);
        } else {
            break;
        }
    }

    if start == end {
        return None;
    }

    let first = rope.char(start);
    if !(first == '_' || UnicodeXID::is_xid_start(first)) {
        return None;
    }

    Some((start, end))
}

pub(crate) fn member_access_context_at(
    rope: &Rope,
    char_offset: usize,
) -> Option<SyntaxMemberAccessKind> {
    let cursor = char_offset.min(rope.len_chars());
    if let Some(kind) = member_access_kind_before(rope, cursor) {
        return Some(kind);
    }

    let identifier_start = identifier_bounds_at(rope, cursor).map(|(start, _end)| start)?;
    member_access_kind_before(rope, identifier_start)
}

fn member_access_kind_before(rope: &Rope, cursor: usize) -> Option<SyntaxMemberAccessKind> {
    if cursor >= 2 {
        let last = rope.char(cursor - 1);
        let penultimate = rope.char(cursor - 2);
        if penultimate == '-' && last == '>' {
            return Some(SyntaxMemberAccessKind::Arrow);
        }
        if penultimate == ':' && last == ':' {
            return Some(SyntaxMemberAccessKind::Scope);
        }
    }

    if cursor > 0 && rope.char(cursor - 1) == '.' {
        return Some(SyntaxMemberAccessKind::Dot);
    }

    None
}

pub(crate) fn line_directive_context_at(
    language: Option<LanguageId>,
    rope: &Rope,
    char_offset: usize,
) -> SyntaxDirectiveContext {
    match language {
        Some(LanguageId::C | LanguageId::Cpp) => c_family_directive_context(rope, char_offset),
        Some(
            LanguageId::Go
            | LanguageId::Python
            | LanguageId::JavaScript
            | LanguageId::TypeScript
            | LanguageId::Jsx
            | LanguageId::Tsx,
        ) => import_directive_context(rope, char_offset),
        _ => SyntaxDirectiveContext::None,
    }
}

fn c_family_directive_context(rope: &Rope, char_offset: usize) -> SyntaxDirectiveContext {
    let cursor = char_offset.min(rope.len_chars());
    let row = rope.char_to_line(cursor);
    let line_start = rope.line_to_char(row);

    let mut idx = line_start;
    while idx < cursor {
        let ch = rope.char(idx);
        if ch == ' ' || ch == '\t' {
            idx = idx.saturating_add(1);
            continue;
        }
        break;
    }

    if idx >= cursor || rope.char(idx) != '#' {
        return SyntaxDirectiveContext::None;
    }
    idx = idx.saturating_add(1);

    while idx < cursor {
        let ch = rope.char(idx);
        if ch == ' ' || ch == '\t' {
            idx = idx.saturating_add(1);
            continue;
        }
        break;
    }

    if idx >= cursor {
        return SyntaxDirectiveContext::Directive;
    }

    for expected in ['i', 'n', 'c', 'l', 'u', 'd', 'e'] {
        if idx >= cursor || rope.char(idx) != expected {
            return SyntaxDirectiveContext::Directive;
        }
        idx = idx.saturating_add(1);
    }

    while idx < cursor {
        let ch = rope.char(idx);
        if ch == ' ' || ch == '\t' {
            idx = idx.saturating_add(1);
            continue;
        }
        break;
    }

    if idx >= cursor {
        return SyntaxDirectiveContext::Include {
            bounds: None,
            delimiter: None,
        };
    }

    let (delimiter, closer) = match rope.char(idx) {
        '<' => (SyntaxIncludeDelimiter::Angle, '>'),
        '"' => (SyntaxIncludeDelimiter::Quote, '"'),
        _ => {
            return SyntaxDirectiveContext::Include {
                bounds: None,
                delimiter: None,
            };
        }
    };

    let start = idx.saturating_add(1);
    let mut scan = start;
    while scan < cursor {
        if rope.char(scan) == closer {
            return SyntaxDirectiveContext::Include {
                bounds: None,
                delimiter: Some(delimiter),
            };
        }
        scan = scan.saturating_add(1);
    }

    SyntaxDirectiveContext::Include {
        bounds: Some((start, cursor)),
        delimiter: Some(delimiter),
    }
}

fn import_directive_context(rope: &Rope, char_offset: usize) -> SyntaxDirectiveContext {
    let cursor = char_offset.min(rope.len_chars());
    let row = rope.char_to_line(cursor);
    let line_start = rope.line_to_char(row);
    let text = rope.slice(line_start..cursor).to_string();
    let trimmed = text.trim_start();

    if trimmed.starts_with("import") || trimmed.starts_with("from ") {
        return SyntaxDirectiveContext::Import;
    }

    SyntaxDirectiveContext::None
}
