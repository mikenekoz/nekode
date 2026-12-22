use super::*;

#[test]
fn identifier_pos_at_is_exact_while_identifier_pos_at_or_before_backtracks() {
    use crate::kernel::services::ports::EditorConfig;
    use std::path::PathBuf;

    let config = EditorConfig::default();
    let tab = EditorTabState::from_file(TabId::new(1), PathBuf::from("test.rs"), "foo \n", &config);

    assert_eq!(tab.identifier_pos_at((0, 0)), Some((0, 0)));
    assert_eq!(tab.identifier_pos_at((0, 2)), Some((0, 2)));
    assert_eq!(tab.identifier_pos_at((0, 3)), None);

    assert_eq!(tab.identifier_pos_at_or_before((0, 3)), Some((0, 2)));
}

#[test]
fn the_caret_stays_on_its_line_when_the_file_is_reloaded() {
    let config = EditorConfig::default();
    let lines = |range: std::ops::Range<usize>| -> String {
        range.map(|n| format!("line {n}\n")).collect()
    };
    let mut tab = EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("a.txt"),
        &lines(0..100),
        &config,
    );
    tab.viewport.height = 10;
    tab.viewport.line_offset = 45;
    tab.buffer.set_cursor(50, 3);
    let changed = format!("new\nnew\n{}and\n{}", lines(0..20), lines(20..60));
    tab.reload_from_content(&changed, &config);
    assert_eq!(tab.buffer.cursor(), (53, 3));
    assert_eq!(tab.viewport.line_offset, 48);
    // 上面的一处不影响下面的光标，几个光标都留着。
    tab.set_cursors(vec![Cursor::at((53, 3)), Cursor::at((2, 0))]);
    tab.reload_from_content(changed.strip_prefix("new\n").unwrap(), &config);
    assert_eq!(tab.positions().collect::<Vec<_>>(), [(52, 3), (1, 0)]);
    // 那一行没了，就在附近。
    tab.reload_from_content("only\n", &config);
    assert!(tab.buffer.cursor().0 <= 1);
}

#[test]
fn writing_the_same_content_again_keeps_the_undo_history() {
    let config = EditorConfig::default();
    let path = PathBuf::from("a.txt");
    let mut tab = EditorTabState::from_file(TabId::new(1), path, "one\n", &config);
    tab.insert_text("x", 4);
    tab.on_saved(tab.history.revision());
    tab.reload_from_content("xone\n", &config);
    assert!(!tab.dirty);
    let step = tab.history.undo();
    assert!(tab.travel(step, 4));
    assert_eq!(tab.buffer.text(), "one\n");
    assert!(tab.dirty);
}

#[test]
fn a_preview_goes_away_when_the_file_is_reloaded() {
    let config = EditorConfig::default();
    let path = PathBuf::from("a.txt");
    let mut tab = EditorTabState::from_file(TabId::new(1), path, "foo\nfoo\n", &config);
    tab.show_preview(Some(vec![(4..7, "x".to_string())]));
    tab.reload_from_content("x", &config);
    assert!(tab.previewed_in(0).is_empty());
}
