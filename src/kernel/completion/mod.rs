//! 补全：候选项，以及各语言自己的规则。

mod c_family;
mod context;
mod rules;

pub use context::{CodeContext, MemberAccess};
pub use rules::{rules_for, CompletionRules};

use crate::kernel::editor::Snippet;
use crate::kernel::services::ports::LspCompletionItem;

/// 弹窗里的一个候选。
#[derive(Debug, Clone)]
pub struct CompletionItem {
    /// 服务器给的原样内容。
    pub raw: LspCompletionItem,
    /// 选用后插入的内容，已按语言的习惯调整过。
    pub insertion: Snippet,
    /// 说明和附带的编辑（例如自动 import）还没向服务器要。
    pub needs_resolve: bool,
}

impl CompletionItem {
    pub fn new(raw: LspCompletionItem, at: &CodeContext<'_>, can_resolve: bool) -> Self {
        Self {
            insertion: rules_for(at.tab.language()).insertion(&raw, at),
            needs_resolve: can_resolve && raw.data.is_some(),
            raw,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/completion.rs"]
mod tests;
