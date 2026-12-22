use super::*;
use crate::kernel::editor::Snippet;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::LspRange;
use crate::kernel::services::ports::{EditorConfig, LspPosition};
use std::path::PathBuf;

fn items(labels: &[&str]) -> Vec<CompletionItem> {
    let items = (1..).zip(labels).map(|(id, label)| CompletionItem {
        raw: LspCompletionItem {
            id,
            label: label.to_string(),
            kind: Some(3),
            ..Default::default()
        },
        insertion: Snippet::default(),
        needs_resolve: false,
    });
    items.collect()
}

fn popup(labels: &[&str]) -> CompletionPopupState {
    CompletionPopupState {
        all_items: items(labels),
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

fn refresh(completion: &mut CompletionPopupState, tab: &EditorTabState) -> bool {
    refresh_completion_items(completion, &CodeContext::at_cursor(tab), &mut Vec::new())
}

fn labels(completion: &CompletionPopupState) -> Vec<&str> {
    (0..completion.visible_len())
        .filter_map(|i| completion.visible_item(i))
        .map(|item| item.raw.label.as_str())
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
        let selected = completion
            .selected_item()
            .map(|item| item.raw.label.as_str());
        assert_eq!(selected, Some("private"));
    }
}

#[test]
fn recently_used_items_come_first_then_the_server_order() {
    let mut ranker = CompletionRanker::default();
    for label in ["older", "newer"] {
        ranker.record(LanguageId::Rust, label, Some(3));
    }
    let mut items = items(&["b", "older", "a", "newer", "z"]);
    items[4].raw.sort_text = Some("0".to_string());

    sort_completion_items(&mut items, &ranker, Some(LanguageId::Rust));
    let order: Vec<&str> = items.iter().map(|i| i.raw.label.as_str()).collect();
    assert_eq!(order, ["newer", "older", "z", "a", "b"]);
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
        let item = LspCompletionItem {
            replace_range: Some(server_range),
            ..Default::default()
        };
        completion_replace_range(tab, version, &item, LspPositionEncoding::Utf16)
    };

    let print = tab("test.py", "print", 5);
    assert_eq!(replaced(&print, print.edit_version, cols(2, 5)), 2..5);
    let stale = print.edit_version + 1;
    assert_eq!(replaced(&print, stale, cols(2, 5)), 0..5);
    // 范围没盖住光标前的全部输入。
    assert_eq!(replaced(&print, print.edit_version, cols(0, 3)), 0..5);

    // 名字不一定是英文。
    let name = tab("test.py", "变", 1);
    assert_eq!(replaced(&name, name.edit_version, cols(0, 1)), 0..1);
    assert_eq!(replaced(&name, name.edit_version + 1, cols(0, 1)), 0..1);
    let mixed = tab("test.py", "foo变", 4);
    assert_eq!(replaced(&mixed, mixed.edit_version, cols(0, 4)), 0..4);

    let reference = tab("test.rs", "&s", 2);
    let version = reference.edit_version;
    assert_eq!(replaced(&reference, version, cols(0, 2)), 1..2);
}
