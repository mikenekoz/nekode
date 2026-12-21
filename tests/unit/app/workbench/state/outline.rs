use super::*;
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

fn tab(id: u64, functions: usize) -> EditorTabState {
    let source: String = (0..functions)
        .map(|i| format!("fn f{i}() {{}}\n"))
        .collect();
    EditorTabState::from_file(
        TabId::new(id),
        PathBuf::from("a.rs"),
        &source,
        &EditorConfig::default(),
    )
}

#[test]
fn follows_the_cursor_but_leaves_manual_scrolling_alone() {
    let mut outline = OutlineState::default();
    let tab = tab(1, 50);
    assert!(outline.refresh(Some(&tab)));

    assert_eq!(outline.follow(20, 10), Some(20));
    assert_eq!(outline.scroll(), 11);

    // 光标没动，用户滚回顶部，重绘不能把它拽回去。
    assert!(outline.scroll_by(-100, 10));
    outline.follow(20, 10);
    assert_eq!(outline.scroll(), 0);

    // 光标到了别的函数，重新跟随。
    outline.follow(30, 10);
    assert_eq!(outline.scroll(), 21);
}

#[test]
fn scrolling_stops_at_the_last_page() {
    let mut outline = OutlineState::default();
    outline.refresh(Some(&tab(1, 12)));
    assert!(outline.scroll_by(100, 10));
    assert_eq!(outline.scroll(), 2);
    assert!(!outline.scroll_by(1, 10));
}

#[test]
fn switching_tabs_resets_and_closing_clears() {
    let mut outline = OutlineState::default();
    outline.refresh(Some(&tab(1, 50)));
    outline.scroll_by(5, 10);

    let other = tab(2, 3);
    assert!(outline.is_other_tab(Some(&other)));
    outline.refresh(Some(&other));
    assert_eq!((outline.items().len(), outline.scroll()), (3, 0));
    assert!(!outline.is_stale(Some(&other)));

    assert!(outline.is_stale(None));
    outline.refresh(None);
    assert!(outline.items().is_empty());
}
