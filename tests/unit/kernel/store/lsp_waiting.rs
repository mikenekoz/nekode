use crate::core::Command;
use crate::kernel::lsp_status::{LspProgressUpdate, LspServerPhase};
use crate::kernel::services::ports::{EditorConfig, LspServerKind};
use crate::kernel::{Action, AppState, EditorAction, Effect, Store};
use crate::models::FileTree;
use std::path::PathBuf;

const SERVER: LspServerKind = LspServerKind::RustAnalyzer;

fn root() -> PathBuf {
    PathBuf::from("/ws")
}

/// 打开着 `a.rs`，它的服务器刚启动，还在加载。
fn store_while_loading() -> Store {
    let tree = FileTree::new(root());
    let mut store = Store::new(AppState::new(root(), tree, EditorConfig::default()));
    let (path, content) = (root().join("a.rs"), "one\ntwo\n".to_string());
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile { path, content }));
    report(&mut store, LspServerPhase::Ready);
    assert!(load(&mut store, true).is_empty());
    store
}

fn report(store: &mut Store, phase: LspServerPhase) {
    let (server, root) = (SERVER, root());
    let _ = store.dispatch(Action::LspServerPhase {
        name: server.name(),
        server,
        root,
        phase,
    });
}

fn load(store: &mut Store, is_loading: bool) -> Vec<Effect> {
    let (server, root) = (SERVER, root());
    let action = Action::LspLoading {
        server,
        root,
        is_loading,
    };
    store.dispatch(action).effects
}

fn progress(store: &mut Store, update: LspProgressUpdate) -> Vec<Effect> {
    let action = Action::LspProgress {
        server: SERVER,
        root: root(),
        token: "t".to_string(),
        update,
    };
    store.dispatch(action).effects
}

fn begin() -> LspProgressUpdate {
    LspProgressUpdate::Begin {
        title: "Indexing".to_string(),
        message: None,
        percentage: None,
    }
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

fn no_answer(store: &mut Store, command: Command) {
    let result = store.dispatch(Action::LspNotReadyToAnswer { command });
    assert!(result.effects.is_empty());
}

fn answer(store: &mut Store) -> bool {
    let action = Action::LspDefinition {
        path: root().join("a.rs"),
        line: 1,
        column: 1,
    };
    let _ = store.dispatch(action);
    store.state().active_tab().unwrap().buffer.cursor() == (1, 1)
}

fn asks_definition(effects: &[Effect]) -> bool {
    matches!(effects, [Effect::LspDefinitionRequest { .. }])
}

#[test]
fn a_jump_is_asked_again_at_every_step_until_it_is_answered() {
    let mut store = store_while_loading();
    assert!(asks_definition(&run(&mut store, Command::LspDefinition)));
    assert!(store.state().awaited_question().is_some());
    // 还没答，不用催。
    assert!(progress(&mut store, begin()).is_empty());

    no_answer(&mut store, Command::LspDefinition);
    let report = LspProgressUpdate::Report {
        message: None,
        percentage: Some(5),
    };
    assert!(progress(&mut store, report).is_empty());
    assert!(asks_definition(&progress(
        &mut store,
        LspProgressUpdate::End
    )));
    no_answer(&mut store, Command::LspDefinition);
    assert!(store.state().awaited_question().is_some());
    assert!(asks_definition(&load(&mut store, false)));
    // 加载完了，答什么就是什么。
    assert!(store.state().awaited_question().is_none());
    assert!(answer(&mut store));
    assert!(load(&mut store, false).is_empty());
}

#[test]
fn an_answer_being_worked_on_is_not_asked_for_twice() {
    let mut store = store_while_loading();
    run(&mut store, Command::LspDefinition);
    assert!(load(&mut store, false).is_empty());
    assert!(store.state().awaited_question().is_none());
    assert!(answer(&mut store));
}

#[test]
fn a_late_answer_does_not_pull_the_user_away() {
    let mut store = store_while_loading();
    run(&mut store, Command::LspDefinition);
    let to_second_line = Command::GoToLine {
        line: 2,
        column: None,
    };
    run(&mut store, to_second_line.clone());
    assert!(store.state().awaited_question().is_none());
    assert!(!answer(&mut store));

    run(&mut store, Command::LspDefinition);
    no_answer(&mut store, Command::LspDefinition);
    let to_first_line = Command::GoToLine {
        line: 1,
        column: None,
    };
    run(&mut store, to_first_line);
    assert!(load(&mut store, false).is_empty());
    // 从别处来的跳转照常。
    assert!(answer(&mut store));
}

#[test]
fn nothing_waits_once_the_project_is_loaded() {
    let mut store = store_while_loading();
    load(&mut store, false);
    run(&mut store, Command::LspDefinition);
    assert!(store.state().awaited_question().is_none());
    assert!(progress(&mut store, begin()).is_empty());
}

#[test]
fn references_are_awaited_only_while_their_list_is_open() {
    let is_asked =
        |effects: Vec<Effect>| matches!(effects[..], [Effect::LspReferencesRequest { .. }]);
    let mut store = store_while_loading();
    assert!(is_asked(run(&mut store, Command::LspReferences)));
    no_answer(&mut store, Command::LspReferences);
    assert!(store.state().awaited_question().is_some());
    assert!(is_asked(progress(&mut store, begin())));
    no_answer(&mut store, Command::LspReferences);
    run(&mut store, Command::CloseOverlay);
    assert!(store.state().awaited_question().is_none());
    assert!(load(&mut store, false).is_empty());
}

#[test]
fn a_stopped_server_and_a_review_end_the_wait() {
    let mut store = store_while_loading();
    run(&mut store, Command::LspDefinition);
    report(&mut store, LspServerPhase::Stopped);
    assert!(store.state().awaited_question().is_none());

    let mut store = store_while_loading();
    run(&mut store, Command::LspDefinition);
    no_answer(&mut store, Command::LspDefinition);
    run(&mut store, Command::ReviewChanges);
    assert!(store.state().awaited_question().is_none());
    assert!(load(&mut store, false).is_empty());
}
