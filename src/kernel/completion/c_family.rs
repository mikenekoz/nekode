//! C 和 C++：预处理指令、头文件路径、`->`。

use super::rules::{server_insertion, DefaultRules};
use super::{CodeContext, CompletionRules, MemberAccess};
use crate::kernel::editor::Snippet;
use crate::kernel::services::ports::{LspCompletionItem, LspInsertTextFormat};
use std::ops::Range;
use unicode_xid::UnicodeXID;

pub(super) struct CFamilyRules;

/// 光标在预处理指令的哪一段。
#[derive(Debug, PartialEq, Eq)]
enum Directive {
    /// `#` 后面，指令名还没写完。
    Name,
    /// `#include` 后面，还没写 `<` 或 `"`。
    IncludeStart,
    /// 引号或尖括号里面。
    IncludePath(Range<usize>),
    IncludeEnd,
}

fn directive_at(at: &CodeContext<'_>) -> Option<Directive> {
    let line = at.line_before_cursor();
    let directive = line.trim_start().strip_prefix('#')?.trim_start();
    let is_name = |ch: char| ch == '_' || ch.is_ascii_alphanumeric();
    let name_len = directive.find(|ch| !is_name(ch));
    let (name, rest) = directive.split_at(name_len.unwrap_or(directive.len()));
    if rest.is_empty() {
        return Some(Directive::Name);
    }
    if name != "include" {
        return None;
    }

    let mut path = rest.trim_start().chars();
    let close = match path.next() {
        Some('<') => '>',
        Some('"') => '"',
        _ => return Some(Directive::IncludeStart),
    };
    let path = path.as_str();
    Some(if path.contains(close) {
        Directive::IncludeEnd
    } else {
        Directive::IncludePath(at.cursor - path.chars().count()..at.cursor)
    })
}

impl CompletionRules for CFamilyRules {
    fn asks_after(&self, ch: char) -> bool {
        ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':' | '#' | '<' | '>' | '/')
    }

    fn is_triggered_by(&self, ch: char, at: &CodeContext<'_>, triggers: &[char]) -> bool {
        let is_known = match ch {
            '#' => directive_at(at) == Some(Directive::Name),
            '>' => at.member_access == Some(MemberAccess::Arrow),
            '<' | '/' => matches!(directive_at(at), Some(Directive::IncludePath(_))),
            _ => false,
        };
        is_known || DefaultRules.is_triggered_by(ch, at, triggers)
    }

    fn completes_at(&self, at: &CodeContext<'_>) -> bool {
        match directive_at(at) {
            Some(directive) => directive != Directive::IncludeEnd,
            None => DefaultRules.completes_at(at),
        }
    }

    fn closes_on(&self, ch: char, at: &CodeContext<'_>) -> bool {
        match (ch, directive_at(at)) {
            (' ', Some(Directive::Name | Directive::IncludeStart)) => false,
            ('<' | '>' | '/', Some(Directive::IncludePath(_))) => false,
            // 刚打了 `-`，马上要成为 `->`。
            ('>', _) => !at.line_before_cursor().ends_with('-'),
            _ => DefaultRules.closes_on(ch, at),
        }
    }

    fn prefix(&self, at: &CodeContext<'_>) -> Range<usize> {
        match directive_at(at) {
            Some(Directive::IncludePath(path)) => path,
            _ => DefaultRules.prefix(at),
        }
    }

    /// clangd 给的函数名不带括号，补上并把光标放进去。
    fn insertion(&self, item: &LspCompletionItem, at: &CodeContext<'_>) -> Snippet {
        let insertion = server_insertion(item);
        let is_member = matches!(
            at.member_access,
            Some(MemberAccess::Arrow | MemberAccess::Scope)
        );
        let is_bare_call = is_callable(item.kind)
            && insertion.tabstops.is_empty()
            && is_identifier(&insertion.text);
        let end = at.word.as_ref().map_or(at.cursor, |word| word.end);
        let has_arguments = at.tab.buffer.rope().get_char(end) == Some('(');
        if is_bare_call && !has_arguments && !is_member && directive_at(at).is_none() {
            Snippet::parse(&format!("{}($0)", insertion.text))
        } else {
            insertion
        }
    }

    fn fallback_items(&self, at: &CodeContext<'_>) -> Vec<LspCompletionItem> {
        match directive_at(at) {
            Some(Directive::Name) => directive_items(),
            Some(Directive::IncludeStart) => include_items(),
            _ => Vec::new(),
        }
    }
}

/// 方法、函数或构造函数。
fn is_callable(kind: Option<u32>) -> bool {
    matches!(kind, Some(2..=4))
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|ch| ch == '_' || ch.is_xid_start())
        && chars.all(|ch| ch.is_xid_continue())
}

fn directive_items() -> Vec<LspCompletionItem> {
    let directives = [
        ("include", "header"),
        ("define", "macro"),
        ("ifdef", "symbol"),
        ("ifndef", "symbol"),
        ("if", "expression"),
        ("elif", "expression"),
        ("else", ""),
        ("endif", ""),
        ("pragma", "option"),
        ("undef", "symbol"),
        ("error", "message"),
        ("line", "number"),
    ];
    let items = directives.into_iter().enumerate();
    let items = items.map(|(order, (name, argument))| {
        let usage = format!("#{name} {argument}");
        // 后面还要写东西的，顺便补上空格。
        let space = if argument.is_empty() { "" } else { " " };
        LspCompletionItem {
            kind: Some(14),
            detail: Some("preprocessor directive".to_string()),
            documentation: Some(usage.trim_end().to_string()),
            ..item(order, name, &format!("{name}{space}"))
        }
    });
    items.collect()
}

fn include_items() -> Vec<LspCompletionItem> {
    let system = LspCompletionItem {
        detail: Some("system header".to_string()),
        filter_text: Some("<".to_string()),
        insert_text_format: LspInsertTextFormat::Snippet,
        ..item(0, "<...>", "<$0>")
    };
    let local = LspCompletionItem {
        detail: Some("local header".to_string()),
        filter_text: Some("\"".to_string()),
        insert_text_format: LspInsertTextFormat::Snippet,
        ..item(1, "\"...\"", "\"$0\"")
    };
    vec![system, local]
}

/// 自己造的第 `order` 个候选，按这个顺序显示。
fn item(order: usize, label: &str, insert_text: &str) -> LspCompletionItem {
    LspCompletionItem {
        id: LspCompletionItem::next_id(),
        label: label.to_string(),
        insert_text: insert_text.to_string(),
        sort_text: Some(format!("{order:02}")),
        ..Default::default()
    }
}
