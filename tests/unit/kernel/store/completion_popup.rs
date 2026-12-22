use super::*;
use crate::core::Command;
use crate::kernel::editor::EditorTabState;
use crate::kernel::services::ports::{
    EditorConfig, LspCompletionItem, LspCompletionTriggerKind, LspInsertTextFormat,
    LspResolvedCompletion,
};
use crate::kernel::store::Store;
use crate::kernel::{AppState, EditorAction, FocusTarget};
use crate::models::FileTree;

/// 打开 `file`，`|` 是光标。
fn editing(file: &str, content: &str) -> Store {
    let root = std::env::temp_dir();
    let path = root.join(file);
    let tree = FileTree::new(root.clone());
    let mut store = Store::new(AppState::new(root, tree, EditorConfig::default()));
    store.state.ui.focus = FocusTarget::Editor;
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: content.replace('|', ""),
    }));
    let before = &content[..content.find('|').expect("content marks the cursor")];
    let row = before.matches('\n').count();
    let col = before.rsplit('\n').next().unwrap().chars().count();
    let pane = store.state.editor.pane_mut(0).unwrap();
    pane.active_tab_mut().unwrap().buffer.set_cursor(row, col);
    store
}

fn tab(store: &Store) -> &EditorTabState {
    store.state.active_tab().unwrap()
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

fn type_text(store: &mut Store, text: &str) {
    for ch in text.chars() {
        run(store, Command::InsertChar(ch));
    }
}

fn item(id: u64, label: &str) -> LspCompletionItem {
    LspCompletionItem {
        id,
        label: label.to_string(),
        insert_text: label.to_string(),
        ..Default::default()
    }
}

/// 请求补全，服务器回答 `items`。
fn complete(store: &mut Store, items: Vec<LspCompletionItem>) -> Vec<Effect> {
    run(store, Command::LspCompletion);
    let answer = Action::LspCompletion {
        items,
        is_incomplete: false,
    };
    store.dispatch(answer).effects
}

/// 候选按给出的顺序编号，从 1 开始。
fn complete_labels(store: &mut Store, labels: &[&str]) {
    let items = (1..).zip(labels).map(|(id, label)| item(id, label));
    complete(store, items.collect());
}

/// 弹窗里的候选；没显示时为空。
fn shown(store: &Store) -> Vec<&str> {
    let popup = &store.state.ui.completion;
    assert_eq!(popup.visible, popup.visible_len() > 0);
    (0..popup.visible_len())
        .map(|idx| popup.visible_item(idx).unwrap().raw.label.as_str())
        .collect()
}

fn selected(store: &Store) -> Option<&str> {
    let item = store.state.ui.completion.selected_item()?;
    Some(item.raw.label.as_str())
}

/// 发出的补全请求是由哪个字符触发的；没有请求时为 `None`。
fn asked_by(effects: &[Effect]) -> Option<(LspCompletionTriggerKind, Option<char>)> {
    effects.iter().find_map(|effect| match effect {
        Effect::LspCompletionRequest { trigger, .. } => Some((trigger.kind, trigger.character)),
        _ => None,
    })
}

#[test]
fn trigger_characters_ask_the_server_right_away() {
    let by = |ch| Some((LspCompletionTriggerKind::TriggerCharacter, Some(ch)));
    let mut store = editing("main.rs", "a|");
    assert_eq!(asked_by(&run(&mut store, Command::InsertChar(':'))), None);
    assert_eq!(
        asked_by(&run(&mut store, Command::InsertChar(':'))),
        by(':')
    );
    assert_eq!(
        asked_by(&run(&mut store, Command::InsertChar('.'))),
        by('.')
    );
    let pending = store.state.ui.completion.pending_request.as_ref();
    assert_eq!(
        pending.map(|request| &request.path),
        tab(&store).path.as_ref()
    );

    let mut text = editing("notes.txt", "a|");
    assert_eq!(asked_by(&run(&mut text, Command::InsertChar('.'))), None);

    let invoked = run(&mut store, Command::LspCompletion);
    let by_command = Some((LspCompletionTriggerKind::Invoked, None));
    assert_eq!(asked_by(&invoked), by_command);
}

#[test]
fn the_popup_follows_what_is_typed() {
    let mut store = editing("main.rs", "p|");
    complete_labels(&mut store, &["pub", "pub(crate)", "self::", "Print"]);
    assert_eq!(shown(&store), ["Print", "pub", "pub(crate)"]);
    type_text(&mut store, "u");
    assert_eq!(shown(&store), ["pub", "pub(crate)"]);
    type_text(&mut store, "x");
    assert!(shown(&store).is_empty());
    run(&mut store, Command::DELETE_BACKWARD);
    assert_eq!(shown(&store), ["pub", "pub(crate)"]);

    // 别的事不影响它。
    let resize = EditorAction::SetViewportSize {
        pane: 0,
        width: 80,
        height: 20,
    };
    let _ = store.dispatch(Action::Editor(resize));
    assert_eq!(shown(&store), ["pub", "pub(crate)"]);

    type_text(&mut store, "/");
    assert!(!store.state.ui.completion.is_active());
}

#[test]
fn a_new_answer_keeps_only_a_choice_made_by_hand() {
    for (chosen_by_hand, expected) in [(false, "prefix"), (true, "private")] {
        let mut store = editing("main.rs", "pr|");
        complete_labels(&mut store, &["print", "private", "probe"]);
        if chosen_by_hand {
            let _ = store.dispatch(Action::CompletionMoveSelection { delta: 1 });
            assert_eq!(selected(&store), Some("private"));
        }
        // 候选不全时，再要一次会真的去问服务器。
        store.state.ui.completion.is_incomplete = true;
        // 新列表的编号和旧的没有关系，要按名字找。
        let items = vec![item(2, "prefix"), item(8, "print"), item(9, "private")];
        complete(&mut store, items);
        assert_eq!(selected(&store), Some(expected));
    }
}

#[test]
fn details_are_fetched_once_and_merged_into_the_item() {
    let mut store = editing("main.cpp", "pr|");
    let unresolved = LspCompletionItem {
        documentation: Some("docs".to_string()),
        data: Some(serde_json::json!(7)),
        kind: Some(3),
        ..item(7, "printf")
    };
    let effects = complete(&mut store, vec![unresolved]);
    assert!(
        matches!(&effects[..], [Effect::LspCompletionResolveRequest { item, .. }] if item.id == 7),
        "{effects:?}"
    );
    assert!(run(&mut store, Command::InsertChar('i')).is_empty());

    let resolved = LspResolvedCompletion {
        detail: Some("int".to_string()),
        insert_text: Some("printf(${1:format})".to_string()),
        insert_text_format: Some(LspInsertTextFormat::Snippet),
        ..Default::default()
    };
    let _ = store.dispatch(Action::LspCompletionResolved {
        id: 7,
        resolved: Box::new(resolved),
    });
    let item = store.state.ui.completion.selected_item().unwrap();
    assert_eq!(item.raw.detail.as_deref(), Some("int"));
    assert_eq!(item.raw.documentation.as_deref(), Some("docs"));

    let _ = store.dispatch(Action::CompletionConfirm);
    assert_eq!(tab(&store).buffer.text(), "printf(format)");
    let selection = tab(&store).buffer.get_selection_text();
    assert_eq!(selection.as_deref(), Some("format"));
}

#[test]
fn confirming_a_multiline_item_keeps_the_indent() {
    let mut store = editing("Main.java", "class A {\n\tpub|\n}");
    let method = LspCompletionItem {
        insert_text: "public m() {\n\t$0\n}".to_string(),
        insert_text_format: LspInsertTextFormat::Snippet,
        ..item(1, "public")
    };
    complete(&mut store, vec![method]);
    let _ = store.dispatch(Action::CompletionConfirm);
    let text = tab(&store).buffer.text();
    assert_eq!(text, "class A {\n\tpublic m() {\n\t\t\n\t}\n}");
    assert_eq!(tab(&store).buffer.cursor(), (2, 2));
}

#[test]
fn directives_show_up_when_the_server_has_nothing() {
    let mut store = editing("main.cpp", "|");
    type_text(&mut store, "#");
    let nothing = || Action::LspCompletion {
        items: Vec::new(),
        is_incomplete: false,
    };
    let _ = store.dispatch(nothing());
    assert_eq!(shown(&store)[..2], ["include", "define"]);
    let _ = store.dispatch(Action::CompletionConfirm);
    assert_eq!(tab(&store).buffer.text(), "#include ");

    complete(&mut store, Vec::new());
    assert_eq!(shown(&store), ["<...>", "\"...\""]);
    let _ = store.dispatch(Action::CompletionConfirm);
    assert_eq!(tab(&store).buffer.text(), "#include <>");
    assert_eq!(tab(&store).buffer.cursor(), (0, 10));
}

#[test]
fn what_happens_to_other_files_leaves_the_popup_open() {
    use crate::kernel::editor::{ReloadCause, ReloadRequest};
    let mut store = editing("a.rs", "foo.|");
    complete_labels(&mut store, &["len", "push"]);
    let [here, other] = ["a.rs", "b.rs"].map(|name| std::env::temp_dir().join(name));
    let reloaded = |path: &std::path::Path| EditorAction::FileReloaded {
        content: "foo.\n".to_string(),
        request: ReloadRequest {
            pane: 0,
            path: path.to_path_buf(),
            cause: ReloadCause::ExternalSync,
            request_id: 0,
        },
    };
    let tab_id = tab(&store).id;
    for action in [
        EditorAction::FileExternallyModified {
            path: other.clone(),
        },
        EditorAction::FileExternallyDeleted {
            path: other.clone(),
        },
        EditorAction::SetCommittedText { tab_id, text: None },
        reloaded(&other),
    ] {
        let _ = store.dispatch(Action::Editor(action));
        assert_eq!(shown(&store), ["len", "push"]);
    }
    let _ = store.dispatch(Action::Editor(reloaded(&here)));
    assert_eq!(shown(&store), [""; 0]);
}
