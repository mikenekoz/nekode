use crate::kernel::editor::action::EditorAction;
use crate::kernel::editor::EditorState;
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

fn open(editor: &mut EditorState, name: &str) {
    let _ = editor.dispatch_action(EditorAction::OpenFile {
        path: PathBuf::from(name),
        content: name.to_string(),
    });
}

fn tab_titles(editor: &EditorState) -> Vec<String> {
    editor.pane.tabs.iter().map(|t| t.title.clone()).collect()
}

#[test]
fn moving_a_tab_reorders_tabs() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);

    open(&mut editor, "a.rs");
    open(&mut editor, "b.rs");
    open(&mut editor, "c.rs");

    let tab_id = editor.pane.tabs[0].id;
    let (changed, _effects) = editor.dispatch_action(EditorAction::MoveTab {
        tab_id,
        to_index: 3, // move to end (insertion index before removal)
    });
    assert!(changed);
    assert_eq!(tab_titles(&editor), vec!["b.rs", "c.rs", "a.rs"]);
}

#[test]
fn moving_the_active_tab_keeps_it_active() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);

    open(&mut editor, "a.rs");
    open(&mut editor, "b.rs");
    open(&mut editor, "c.rs");

    let _ = editor.dispatch_action(EditorAction::SetActiveTab { index: 1 });

    let tab_id = editor.pane.tabs[1].id;
    let (changed, _effects) = editor.dispatch_action(EditorAction::MoveTab {
        tab_id,
        to_index: 0,
    });
    assert!(changed);
    assert_eq!(tab_titles(&editor), vec!["b.rs", "a.rs", "c.rs"]);
    assert_eq!(editor.pane.active, 0);
}
