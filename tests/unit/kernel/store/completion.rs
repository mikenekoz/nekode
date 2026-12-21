use super::*;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::{EditorConfig, LspInsertTextFormat, LspPosition};
use std::path::PathBuf;

fn item(id: u64, label: &str) -> LspCompletionItem {
    LspCompletionItem {
        id,
        label: label.to_string(),
        detail: None,
        kind: Some(3),
        documentation: None,
        insert_text: label.to_string(),
        insert_text_format: LspInsertTextFormat::PlainText,
        insert_range: None,
        replace_range: None,
        sort_text: None,
        filter_text: None,
        additional_text_edits: Vec::new(),
        command: None,
        data: None,
    }
}

fn records(labels: &[&str]) -> Vec<CompletionRecord> {
    (1..)
        .zip(labels)
        .map(|(id, label)| item(id, label).into())
        .collect()
}

fn popup(labels: &[&str]) -> CompletionPopupState {
    CompletionPopupState {
        all_items: records(labels),
        visible: true,
        ..Default::default()
    }
}

fn tab(path: &str, content: &str, col: usize) -> EditorTabState {
    let config = EditorConfig::default();
    let mut tab = EditorTabState::from_file(TabId::new(1), PathBuf::from(path), content, &config);
    tab.buffer.set_cursor(0, col);
    tab
}

fn runtime(tab: &EditorTabState) -> LanguageRuntimeContext<'_> {
    let syntax = adapter_for_tab(tab).syntax().syntax_facts(tab);
    LanguageRuntimeContext::new(tab.language(), tab, syntax)
}

fn refresh(completion: &mut CompletionPopupState, tab: &EditorTabState) -> bool {
    let interaction = adapter_for_tab(tab).interaction();
    refresh_completion_items(completion, &runtime(tab), interaction, &mut Vec::new())
}

fn labels(completion: &CompletionPopupState) -> Vec<&str> {
    (0..completion.visible_len())
        .filter_map(|i| completion.visible_item(i))
        .map(|item| item.label.as_str())
        .collect()
}

#[test]
fn filtering_follows_the_prefix_both_ways() {
    let mut tab = tab("test.rs", "pri", 0);
    let mut completion = popup(&["piano", "print", "private", "probe"]);
    for (col, expected) in [
        (1, vec!["piano", "print", "private", "probe"]),
        (2, vec!["print", "private", "probe"]),
        (3, vec!["print", "private"]),
        (2, vec!["print", "private", "probe"]),
    ] {
        tab.buffer.set_cursor(0, col);
        assert!(refresh(&mut completion, &tab));
        assert_eq!(labels(&completion), expected);
    }
    assert!(!refresh(&mut completion, &tab), "nothing moved");
}

#[test]
fn popup_hides_when_nothing_matches() {
    let mut completion = popup(&["piano", "print"]);
    assert!(refresh(&mut completion, &tab("test.rs", "zzz", 3)));
    assert!(labels(&completion).is_empty());
    assert!(!completion.visible);
}

#[test]
fn a_selection_made_by_hand_sticks_to_its_item() {
    let mut tab = tab("test.rs", "pri", 1);
    let mut completion = popup(&["piano", "print", "private", "probe"]);
    refresh(&mut completion, &tab);
    completion.selected = 2;
    completion.selection_locked = true;

    for col in [2, 3] {
        tab.buffer.set_cursor(0, col);
        refresh(&mut completion, &tab);
        let selected = completion.selected_item().map(|item| item.label.as_str());
        assert_eq!(selected, Some("private"));
    }
}

#[test]
fn recently_used_items_come_first_then_the_server_order() {
    let mut ranker = CompletionRanker::default();
    for label in ["older", "newer"] {
        ranker.record(LanguageId::Rust, label, Some(3));
    }
    let mut items = records(&["b", "older", "a", "newer", "z"]);
    items[4].entry.sort_text = Some("0".to_string());

    sort_completion_items(&mut items, &ranker, Some(LanguageId::Rust));
    let order: Vec<&str> = items.iter().map(|i| i.entry.label.as_str()).collect();
    assert_eq!(order, ["newer", "older", "z", "a", "b"]);
}

fn insertion(text: &str, cursor: usize) -> CompletionInsertion {
    CompletionInsertion {
        text: text.to_string(),
        cursor: Some(cursor),
        selection: None,
        tabstops: Vec::new(),
    }
}

#[test]
fn multiline_completions_take_the_indent_of_the_current_line() {
    let tab = tab("Main.java", "\tpub", 4);
    let adjusted = adjust_completion_multiline_indentation(&tab, 1, insertion("m() {\n\t\n}", 7));
    assert_eq!(adjusted, insertion("m() {\n\t\t\n\t}", 8));

    let aligned = insertion("foo\n\tbar\n\tbaz", 8);
    let adjusted = adjust_completion_multiline_indentation(&tab, 1, aligned.clone());
    assert_eq!(adjusted, aligned);
}

#[test]
fn replace_range_follows_the_server_but_keeps_symbols_before_the_word() {
    let cols = |start, end| {
        let at = |character| LspPosition { line: 0, character };
        LspRange {
            start: at(start),
            end: at(end),
        }
    };
    let replaced = |tab: &EditorTabState, version, server_range| {
        let policy = CompletionReplacePolicy::ServerRange {
            insert_range: None,
            replace_range: Some(server_range),
        };
        completion_replace_range(tab, version, &policy, LspPositionEncoding::Utf16)
    };

    let print = tab("test.py", "print", 5);
    assert_eq!(replaced(&print, print.edit_version, cols(2, 5)), cols(2, 5));
    let stale = print.edit_version + 1;
    assert_eq!(replaced(&print, stale, cols(2, 5)), cols(0, 5));
    // 范围没盖住光标前的全部输入。
    assert_eq!(replaced(&print, print.edit_version, cols(0, 3)), cols(0, 5));

    let reference = tab("test.rs", "&s", 2);
    let version = reference.edit_version;
    assert_eq!(replaced(&reference, version, cols(0, 2)), cols(1, 2));
}

#[test]
fn only_c_family_completions_add_call_parentheses() {
    let inserted = |path| {
        let tab = tab(path, "", 0);
        let push_back = item(1, "push_back");
        let context = CompletionContext::live(runtime(&tab), &push_back);
        let protocol = adapter_for_tab(&tab).completion_protocol();
        CompletionInsertion::from_plan(protocol.normalize_completion_text(&context))
    };
    assert_eq!(inserted("main.rs").text, "push_back");
    assert_eq!(inserted("main.cpp"), insertion("push_back()", 10));
}
