use crate::core::edit::Motion;
use crate::core::Command;
use crate::kernel::services::ports::{
    EditorConfig, FileMatches, FoundLine, GlobalSearchMessage, LspCodeAction,
};
use crate::kernel::{
    Action, AppState, EditorAction, Effect, FocusTarget, LocationItem, OverlayKind, Store,
};
use crate::models::FileTree;
use std::path::PathBuf;

fn store() -> Store {
    let root = PathBuf::from("/ws");
    let tree = FileTree::new(root.clone());
    Store::new(AppState::new(root, tree, EditorConfig::default()))
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

fn input(store: &mut Store, text: &str) -> Vec<Effect> {
    store
        .dispatch(Action::OverlayInput(text.to_string()))
        .effects
}

#[test]
fn a_found_file_opens_at_the_given_line() {
    let mut store = store();
    let effects = run(&mut store, Command::OpenFile);
    assert!(matches!(effects.as_slice(), [Effect::ListFiles { .. }]));
    let files = ["src/main.rs", "README.md"].map(String::from).to_vec();
    let _ = store.dispatch(Action::FilesListed(files));

    input(&mut store, "main:7");
    let effects = run(&mut store, Command::SearchResultsOpenSelected);
    let opened = PathBuf::from("/ws/src/main.rs");
    assert!(matches!(
        effects.as_slice(),
        [Effect::LoadFile(path), Effect::CloseReview] if *path == opened
    ));
    assert_eq!(store.state().ui.focus, FocusTarget::Editor);
    assert!(!store.state().ui.overlay.is_visible());
    let waiting = store.state().ui.pending_editor_nav.as_ref();
    assert_eq!(waiting.map(|nav| &nav.path), Some(&opened));
}

#[test]
fn deleting_the_whole_query_clears_the_search() {
    let mut store = store();
    run(&mut store, Command::FocusSearch);
    let effects = input(&mut store, "ab");
    assert!(matches!(
        effects.as_slice(),
        [Effect::StartGlobalSearch { .. }]
    ));
    let effects = run(&mut store, Command::OverlayBackspace);
    assert!(matches!(
        effects.as_slice(),
        [Effect::StartGlobalSearch { .. }]
    ));
    assert_eq!(store.state().search.query, "a");
    let effects = run(&mut store, Command::OverlayBackspace);
    assert!(matches!(effects.as_slice(), [Effect::CancelGlobalSearch]));
    assert!(!store.state().search.searching);
}

#[test]
fn searching_with_a_selection_looks_for_it() {
    let mut store = store();
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("/ws/a.txt"),
        content: "one two\nthree".to_string(),
    }));
    run(&mut store, Command::Select(Motion::WordRight, 1));
    let effects = run(&mut store, Command::FocusSearch);
    assert_eq!(store.state().search.query.trim(), "one");
    assert!(matches!(
        effects.as_slice(),
        [Effect::StartGlobalSearch { .. }]
    ));

    // 选了多行就不拿来搜索。
    store = self::store();
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("/ws/a.txt"),
        content: "one two\nthree".to_string(),
    }));
    run(&mut store, Command::SelectAll);
    assert!(run(&mut store, Command::FocusSearch).is_empty());
}

#[test]
fn a_list_closes_as_soon_as_something_else_has_the_focus() {
    let mut store = store();
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("/ws/a.rs"),
        content: "one\ntwo".to_string(),
    }));
    let actions = Action::LspCodeActions {
        items: vec![LspCodeAction {
            title: "Fix".to_string(),
            kind: None,
            is_preferred: false,
            edit: None,
            command: None,
        }],
    };
    let places = Action::LspReferences {
        items: vec![LocationItem {
            path: PathBuf::from("/ws/a.rs"),
            line: 1,
            column: 0,
        }],
    };
    let opens = |list: &Action| match list {
        Action::LspCodeActions { .. } => OverlayKind::CodeActions,
        _ => OverlayKind::Locations,
    };
    let leaving = [
        (
            actions,
            Command::SearchResultsOpenSelected,
            FocusTarget::Editor,
        ),
        (
            places.clone(),
            Command::SearchResultsOpenSelected,
            FocusTarget::Editor,
        ),
        (
            places.clone(),
            Command::OpenCommandLine,
            FocusTarget::CommandLine,
        ),
        (places, Command::FocusEditor, FocusTarget::Editor),
    ];
    for (list, command, focus) in leaving {
        store.open_overlay(opens(&list));
        let _ = store.dispatch(list);
        assert!(store.state().ui.overlay.is_visible());
        let name = format!("{command:?}");
        run(&mut store, command);
        assert!(!store.state().ui.overlay.is_visible(), "{name}");
        assert_eq!(store.state().ui.focus, focus, "{name}");
        run(&mut store, Command::Escape);
    }
}

#[test]
fn a_late_answer_does_not_bring_a_closed_list_back() {
    let mut store = store();
    store.open_overlay(OverlayKind::Locations);
    run(&mut store, Command::CloseOverlay);
    let items = vec![LocationItem {
        path: PathBuf::from("/ws/a.rs"),
        line: 1,
        column: 0,
    }];
    let _ = store.dispatch(Action::LspReferences { items });
    assert!(!store.state().ui.overlay.is_visible());
    assert_eq!(store.state().ui.focus, FocusTarget::Editor);
    assert_eq!(store.state().locations.items().len(), 1);
}

#[test]
fn a_search_result_is_found_again_after_edits() {
    const TEXT: &str = "one\nfoo\nlet foo\nx\nfoo\n";
    // 改成 `now` 之后打开第 `nth` 处，光标到哪一行。
    let row_after = |now: &str, nth: usize| {
        let mut store = store();
        run(&mut store, Command::FocusSearch);
        input(&mut store, "foo");
        let matcher = store.state().search.matcher().unwrap();
        let found = matcher.find(TEXT).map(|at| FoundLine::new(TEXT, at));
        let files = vec![FileMatches {
            path: PathBuf::from("/ws/a.txt"),
            matches: found.collect(),
        }];
        let message = GlobalSearchMessage::Found {
            files,
            files_searched: 1,
        };
        let _ = store.dispatch(Action::SearchMessage(message));
        for _ in 0..=nth {
            run(&mut store, Command::SearchResultsMoveDown);
        }
        run(&mut store, Command::SearchResultsOpenSelected);
        // 文件读好了才知道在哪里。
        let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
            pane: 0,
            path: PathBuf::from("/ws/a.txt"),
            content: now.to_string(),
        }));
        store.state().active_tab().unwrap().buffer.cursor().0
    };
    assert_eq!([0, 1, 2].map(|nth| row_after(TEXT, nth)), [1, 2, 4]);
    let pushed = format!("a\nb\n{TEXT}");
    assert_eq!([0, 1, 2].map(|nth| row_after(&pushed, nth)), [3, 4, 6]);
    // 多了一处：按那一行的内容找，一样的就取近的。
    let more = "foo()\none\nfoo\nlet foo\nx\nfoo\n";
    assert_eq!([0, 1, 2].map(|nth| row_after(more, nth)), [2, 3, 5]);
    // 那一行没了，就去最近的；一处都没有了，也别出错。
    assert_eq!(row_after("one\nx\nfoo", 1), 2);
    row_after("", 2);
}
