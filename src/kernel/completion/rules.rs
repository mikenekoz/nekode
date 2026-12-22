//! 什么时候弹出补全、什么时候收起，以及选中后插入什么。

use super::c_family::CFamilyRules;
use super::{CodeContext, MemberAccess};
use crate::kernel::editor::Snippet;
use crate::kernel::language::LanguageId;
use crate::kernel::services::ports::{LspCompletionItem, LspInsertTextFormat};
use std::ops::Range;

/// 默认实现适用于大多数语言，各语言只改自己不同的地方。
pub trait CompletionRules: Sync {
    /// 打了 `ch` 之后，停一下就去要补全。
    fn asks_after(&self, ch: char) -> bool {
        ch.is_alphanumeric() || matches!(ch, '_' | '.' | ':')
    }

    /// 刚打的 `ch` 马上触发补全。`triggers` 是服务器列出的触发字符。
    fn is_triggered_by(&self, ch: char, at: &CodeContext<'_>, triggers: &[char]) -> bool {
        let is_trigger = triggers.contains(&ch) || (triggers.is_empty() && matches!(ch, '.' | ':'));
        // 单个冒号多半是类型标注，写成 `::` 才算。
        is_trigger && (ch != ':' || at.member_access == Some(MemberAccess::Scope))
    }

    /// 光标处适合补全。
    fn completes_at(&self, at: &CodeContext<'_>) -> bool {
        !at.in_string_or_comment && at.is_on_name()
    }

    /// 打 `ch` 之前就该收起弹窗，因为它不属于正在写的名字。
    fn closes_on(&self, ch: char, _at: &CodeContext<'_>) -> bool {
        !(ch.is_alphanumeric() || matches!(ch, '_' | '.'))
    }

    /// 已经输入的部分，用来筛选候选。
    fn prefix(&self, at: &CodeContext<'_>) -> Range<usize> {
        at.word.as_ref().map_or(at.cursor, |word| word.start)..at.cursor
    }

    fn insertion(&self, item: &LspCompletionItem, _at: &CodeContext<'_>) -> Snippet {
        server_insertion(item)
    }

    /// 服务器什么都没给时的候选。
    fn fallback_items(&self, _at: &CodeContext<'_>) -> Vec<LspCompletionItem> {
        Vec::new()
    }
}

pub fn rules_for(language: Option<LanguageId>) -> &'static dyn CompletionRules {
    match language {
        Some(LanguageId::Rust) => &RustRules,
        Some(LanguageId::C | LanguageId::Cpp) => &CFamilyRules,
        _ => &DefaultRules,
    }
}

pub(super) fn server_insertion(item: &LspCompletionItem) -> Snippet {
    match item.insert_text_format {
        LspInsertTextFormat::PlainText => Snippet::plain(item.insert_text.clone()),
        LspInsertTextFormat::Snippet => Snippet::parse(&item.insert_text),
    }
}

pub(super) struct DefaultRules;

impl CompletionRules for DefaultRules {}

struct RustRules;

impl CompletionRules for RustRules {
    /// rust-analyzer 的 `fn` 片段没有返回类型，补上一个占位符。
    fn insertion(&self, item: &LspCompletionItem, _at: &CodeContext<'_>) -> Snippet {
        let text = item.insert_text.trim();
        let is_function = item.label.trim() == "fn"
            && match item.insert_text_format {
                LspInsertTextFormat::PlainText => text == "fn",
                LspInsertTextFormat::Snippet => {
                    text.starts_with("fn $1($2)") && !text.contains("->")
                }
            };
        if is_function {
            Snippet::parse("fn ${1:name}(${2:args}) -> ${3:Ret} {\n    $0\n}")
        } else {
            server_insertion(item)
        }
    }
}
