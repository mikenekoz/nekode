//! 补全候选的排序、筛选，以及选用时替换哪一段。

use crate::kernel::completion::{rules_for, CodeContext, CompletionItem};
use crate::kernel::editor::{EditorTabState, Snippet};
use crate::kernel::language::LanguageId;
use crate::kernel::services::ports::lsp::{char_at_position, position_at_char};
use crate::kernel::services::ports::{LspCompletionItem, LspPositionEncoding, LspRange};
use crate::kernel::state::CompletionPopupState;
use crate::kernel::{EditorAction, Effect};
use std::cmp::Reverse;

use super::completion_rank::CompletionRanker;

pub(in crate::kernel::store) fn should_close_completion_on_editor_action(
    action: &EditorAction,
) -> bool {
    !matches!(
        action,
        EditorAction::SetViewportSize { .. } | EditorAction::SyntaxParsed { .. }
    )
}

/// 最近用过的排在前面，其余按服务器给的顺序。
pub(in crate::kernel::store) fn sort_completion_items(
    items: &mut [CompletionItem],
    ranker: &CompletionRanker,
    language: Option<LanguageId>,
) {
    fn server_order(item: &CompletionItem) -> (&str, &str, Option<&str>) {
        let item = &item.raw;
        let label = item.label.as_str();
        let sort_text = item.sort_text.as_deref().unwrap_or(label);
        (sort_text, label, item.detail.as_deref())
    }
    items.sort_by(|a, b| server_order(a).cmp(&server_order(b)));

    if let Some(last_used) = language.map(|language| ranker.last_used(language)) {
        items.sort_by_cached_key(|item| {
            let key = (item.raw.label.as_str(), item.raw.kind);
            Reverse(last_used.get(&key).copied())
        });
    }
}

/// 用户自己挑过的那一项，候选变了也要尽量停在它上面。
pub(in crate::kernel::store) fn chosen_item_id(completion: &CompletionPopupState) -> Option<u64> {
    let item = completion.selected_item()?;
    completion.selection_locked.then_some(item.raw.id)
}

/// 按光标前的内容重新筛选候选，并尽量停在 `selected_id` 上。
pub(in crate::kernel::store) fn filter_completion_items(
    completion: &mut CompletionPopupState,
    at: &CodeContext<'_>,
    selected_id: Option<u64>,
) -> bool {
    let prefix = rules_for(at.tab.language()).prefix(at);
    let prefix = at.tab.buffer.rope().slice(prefix).to_string();
    let items = &completion.all_items;
    let matches = |idx: &usize| matches_prefix(&items[*idx].raw, &prefix);
    let visible: Vec<usize> = match completion.filtered_prefix.as_deref() {
        // 前缀只是变长了，在上次的结果里接着筛就够了。
        Some(previous) if prefix.starts_with(previous) => completion
            .visible_indices
            .iter()
            .copied()
            .filter(matches)
            .collect(),
        _ => (0..items.len()).filter(matches).collect(),
    };
    let selected = selected_id
        .and_then(|id| visible.iter().position(|idx| items[*idx].raw.id == id))
        .unwrap_or(0);

    let changed = visible != completion.visible_indices
        || selected != completion.selected
        || visible.is_empty() == completion.visible;
    completion.visible = !visible.is_empty();
    completion.visible_indices = visible;
    completion.selected = selected;
    completion.filtered_prefix = Some(prefix);
    changed
}

/// 已有的候选跟着光标走：重新筛选，再给新选中的那项补取详情。
pub(in crate::kernel::store) fn refresh_completion_items(
    completion: &mut CompletionPopupState,
    at: &CodeContext<'_>,
    effects: &mut Vec<Effect>,
) -> bool {
    if completion.all_items.is_empty() {
        return false;
    }
    let selected_id = chosen_item_id(completion);
    let changed = filter_completion_items(completion, at, selected_id);
    effects.extend(completion.resolve_selected());
    changed
}

fn matches_prefix(item: &LspCompletionItem, prefix: &str) -> bool {
    let candidate = item.filter_text.as_deref().unwrap_or(&item.label);
    candidate
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// 选用补全时替换掉哪一段。一般听服务器的；请求之后内容又变了，或者服务器给的范围盖不住
/// 已经输入的部分，就只替换光标前的那个词。
pub(in crate::kernel::store) fn completion_replace_range(
    tab: &EditorTabState,
    requested_version: u64,
    item: &LspCompletionItem,
    encoding: LspPositionEncoding,
) -> LspRange {
    let rope = tab.buffer.rope();
    let cursor = tab.buffer.pos_to_char(tab.buffer.cursor());
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let word_len = rope
        .chars_at(cursor)
        .reversed()
        .take_while(|ch| is_word(*ch));
    let word_start = cursor - word_len.count();

    let char_at = |position| char_at_position(rope, position, encoding);
    let (start, end) = item
        .replace_range
        .or(item.insert_range)
        .filter(|_| tab.edit_version == requested_version)
        .map(|range| (char_at(range.start), char_at(range.end)))
        .filter(|(start, end)| start <= end && *end >= cursor)
        // 有的服务器把词前面的符号也算进来（`&s`），那部分要留着。
        .map(|(start, end)| (start.max(word_start), end))
        .unwrap_or((word_start, cursor));
    LspRange {
        start: position_at_char(rope, start, encoding),
        end: position_at_char(rope, end, encoding),
    }
}

/// 片段的文字刚插入到光标前面，开始填它的占位符。
pub(in crate::kernel::store) fn begin_inserted_snippet(
    tab: &mut EditorTabState,
    snippet: &Snippet,
    tab_size: u8,
) {
    let end = tab.buffer.cursor_char_offset();
    let Some(start) = end.checked_sub(snippet.text.chars().count()) else {
        return;
    };
    // 对不上说明中间又被改过，不去动光标。
    if tab.buffer.rope().slice(start..end) == snippet.text.as_str() {
        tab.begin_snippet(start, snippet, tab_size);
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/store/completion.rs"]
mod tests;
