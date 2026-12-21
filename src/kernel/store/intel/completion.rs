use crate::kernel::editor::EditorTabState;
use crate::kernel::editor::SnippetTabstop;
use crate::kernel::language::adapter::{
    adapter_for_tab, CompletionContext, CompletionProtocolAdapter, CompletionRecord,
    CompletionReplacePolicy, LanguageInteractionPolicy, LanguageRuntimeContext, SyntaxFacts,
    TextEditPlan,
};
use crate::kernel::language::{CompletionEntry, LanguageId};
use crate::kernel::services::ports::lsp::{char_at_position, position_at_char};
use crate::kernel::services::ports::{LspCompletionItem, LspPositionEncoding, LspRange};
use crate::kernel::state::CompletionPopupState;
use crate::kernel::{AppState, EditorAction, Effect};
use crate::models::{Granularity, Selection};
use std::cmp::Reverse;

use super::completion_rank::CompletionRanker;

pub(in crate::kernel::store) fn should_close_completion_on_editor_action(
    action: &EditorAction,
) -> bool {
    !matches!(
        action,
        EditorAction::SetViewportSize { .. }
            | EditorAction::SearchStarted { .. }
            | EditorAction::SearchMessage { .. }
            | EditorAction::ApplySyntaxHighlightPatches { .. }
    )
}

/// 带上服务器信息的语言上下文；只有解读服务器返回的内容时才需要。
/// 按键时的判断用 `LanguageRuntimeContext::new`，省去沿目录查找工程根。
pub(in crate::kernel::store) fn language_runtime_context<'a>(
    state: &'a AppState,
    tab: &'a EditorTabState,
    syntax: SyntaxFacts,
) -> LanguageRuntimeContext<'a> {
    let key = tab
        .path
        .as_deref()
        .and_then(|path| state.lsp_client_key(path));
    let server_caps = key
        .as_ref()
        .and_then(|key| state.lsp.server_capabilities.get(key));
    let server = key
        .map(|key| key.server)
        .or(adapter_for_tab(tab).features().lsp_server);

    LanguageRuntimeContext::new(tab.language(), tab, syntax).with_server(server, server_caps)
}

pub(in crate::kernel::store) fn normalize_completion_record(
    runtime: &LanguageRuntimeContext<'_>,
    adapter: &dyn CompletionProtocolAdapter,
    raw: LspCompletionItem,
) -> CompletionRecord {
    let entry = adapter.normalize_completion(&CompletionContext::live(runtime.clone(), &raw));
    CompletionRecord { entry, raw }
}

/// 最近用过的排在前面，其余按服务器给的顺序。
pub(in crate::kernel::store) fn sort_completion_items(
    items: &mut [CompletionRecord],
    ranker: &CompletionRanker,
    language: Option<LanguageId>,
) {
    fn server_order(item: &CompletionRecord) -> (&str, &str, Option<&str>) {
        let entry = &item.entry;
        let label = entry.label.as_str();
        let sort_text = entry.sort_text.as_deref().unwrap_or(label);
        (sort_text, label, entry.detail.as_deref())
    }
    items.sort_by(|a, b| server_order(a).cmp(&server_order(b)));

    if let Some(last_used) = language.map(|language| ranker.last_used(language)) {
        items.sort_by_cached_key(|item| {
            let key = (item.entry.label.as_str(), item.entry.kind);
            Reverse(last_used.get(&key).copied())
        });
    }
}

/// 按光标前的内容重新筛选候选，并尽量停在 `selected_id` 上。
pub(in crate::kernel::store) fn filter_completion_items(
    completion: &mut CompletionPopupState,
    runtime: &LanguageRuntimeContext<'_>,
    interaction: &dyn LanguageInteractionPolicy,
    selected_id: Option<u64>,
) -> bool {
    let prefix = completion_prefix_at_cursor(runtime, interaction);
    let items = &completion.all_items;
    let matches = |idx: &usize| completion_item_matches_prefix(&items[*idx].entry, &prefix);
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
        .and_then(|id| visible.iter().position(|idx| items[*idx].entry.id == id))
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
    runtime: &LanguageRuntimeContext<'_>,
    interaction: &dyn LanguageInteractionPolicy,
    effects: &mut Vec<Effect>,
) -> bool {
    if completion.all_items.is_empty() {
        return false;
    }
    let selected_id = completion
        .selected_item()
        .filter(|_| completion.selection_locked)
        .map(|item| item.id);
    let filtered = filter_completion_items(completion, runtime, interaction, selected_id);
    let resolve = completion.resolve_selected();
    let changed = filtered || resolve.is_some();
    effects.extend(resolve);
    changed
}

fn completion_item_matches_prefix(item: &CompletionEntry, prefix: &str) -> bool {
    let candidate = item.filter_text.as_deref().unwrap_or(item.label.as_str());
    starts_with_ignore_ascii_case(candidate, prefix)
}

fn starts_with_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack
        .get(..needle.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle))
}

pub(in crate::kernel::store) fn completion_prefix_at_cursor(
    runtime: &LanguageRuntimeContext<'_>,
    interaction: &dyn LanguageInteractionPolicy,
) -> String {
    let rope = runtime.tab.buffer.rope();
    let (start_char, end_char) = interaction.completion_prefix_bounds(runtime);
    rope.slice(start_char..end_char).to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::kernel::store) struct CompletionInsertion {
    pub(in crate::kernel::store) text: String,
    pub(in crate::kernel::store) cursor: Option<usize>,
    pub(in crate::kernel::store) selection: Option<(usize, usize)>,
    pub(in crate::kernel::store) tabstops: Vec<SnippetTabstop>,
}

impl CompletionInsertion {
    pub(in crate::kernel::store) fn from_plan(plan: TextEditPlan) -> Self {
        Self {
            text: plan.text,
            cursor: plan.cursor,
            selection: plan.selection,
            tabstops: plan
                .tabstops
                .into_iter()
                .map(|tabstop| SnippetTabstop {
                    index: tabstop.index,
                    start: tabstop.start,
                    end: tabstop.end,
                })
                .collect(),
        }
    }
}

/// 选用补全时替换掉哪一段。一般听服务器的；请求之后内容又变了，或者服务器给的范围盖不住
/// 已经输入的部分，就只替换光标前的那个词。
pub(in crate::kernel::store) fn completion_replace_range(
    tab: &EditorTabState,
    requested_version: u64,
    replace: &CompletionReplacePolicy,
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

    let server_range = match replace {
        CompletionReplacePolicy::ServerRange {
            insert_range,
            replace_range,
        } if tab.edit_version == requested_version => replace_range.or(*insert_range),
        _ => None,
    };
    let char_at = |position| char_at_position(rope, position, encoding);
    let (start, end) = server_range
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

pub(in crate::kernel::store) fn adjust_completion_multiline_indentation(
    tab: &EditorTabState,
    insertion_start_char: usize,
    insertion: CompletionInsertion,
) -> CompletionInsertion {
    if !insertion.text.contains('\n') {
        return insertion;
    }

    let base_indent = indent_before(tab, insertion_start_char);
    let is_aligned = |line: &str| line.trim().is_empty() || line.starts_with(&base_indent);
    if insertion.text.split('\n').skip(1).all(is_aligned) {
        return insertion;
    }

    let text = insertion.text.replace('\n', &format!("\n{base_indent}"));
    let indent_chars = base_indent.chars().count();
    // 原来的第 `index` 个字符，前面有几个换行就往后移几份缩进。
    let shift = |index: usize| {
        let before = insertion.text.chars().take(index);
        index + before.filter(|ch| *ch == '\n').count() * indent_chars
    };
    CompletionInsertion {
        cursor: insertion.cursor.map(shift),
        selection: insertion
            .selection
            .map(|(start, end)| (shift(start), shift(end))),
        tabstops: insertion
            .tabstops
            .iter()
            .map(|tabstop| SnippetTabstop {
                index: tabstop.index,
                start: shift(tabstop.start),
                end: shift(tabstop.end),
            })
            .collect(),
        text,
    }
}

/// `char_offset` 所在行的缩进。
fn indent_before(tab: &EditorTabState, char_offset: usize) -> String {
    let rope = tab.buffer.rope();
    let line_start = rope.line_to_char(rope.char_to_line(char_offset));
    rope.slice(line_start..char_offset)
        .chars()
        .take_while(|ch| matches!(ch, ' ' | '\t'))
        .collect()
}

pub(in crate::kernel::store) fn apply_completion_insertion_cursor(
    tab: &mut EditorTabState,
    insertion: &CompletionInsertion,
    tab_size: u8,
) {
    if insertion.cursor.is_none() && insertion.selection.is_none() {
        return;
    }

    tab.cancel_snippet_session();

    // 刚插入的文字应该就在光标前面；对不上说明中间又被改过，不去动光标。
    let end = tab.buffer.cursor_char_offset();
    let Some(start_char) = end.checked_sub(insertion.text.chars().count()) else {
        return;
    };
    if start_char == end || tab.buffer.rope().slice(start_char..end) != insertion.text.as_str() {
        return;
    }

    tab.viewport.follow_cursor = true;

    if !insertion.tabstops.is_empty() {
        tab.begin_snippet_session(start_char, insertion.tabstops.clone());
    }

    if let Some((start, end)) = insertion.selection {
        let sel_start = tab
            .buffer
            .cursor_pos_from_char_offset(start_char + start.min(end));
        let sel_end = tab
            .buffer
            .cursor_pos_from_char_offset(start_char + start.max(end));

        tab.buffer
            .set_selection(Some(Selection::new(sel_start, Granularity::Char)));
        tab.buffer.update_selection_cursor(sel_end);
        tab.buffer.set_cursor(sel_end.0, sel_end.1);
        tab.reset_cursor_goal_col();
    } else if let Some(cursor_rel) = insertion.cursor {
        let cursor = tab
            .buffer
            .cursor_pos_from_char_offset(start_char + cursor_rel);
        tab.buffer.clear_selection();
        tab.buffer.set_cursor(cursor.0, cursor.1);
        tab.reset_cursor_goal_col();
    }

    crate::kernel::editor::clamp_and_follow(&mut tab.viewport, &tab.buffer, tab_size);
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/store/completion.rs"]
mod tests;
