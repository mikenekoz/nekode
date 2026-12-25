use super::*;
use crate::core::edit::Motion;
use crate::kernel::services::ports::{
    EditorConfig, LspFoldingRange, LspHoverBlock, LspInlayHint, LspMarkup, LspParameterLabel,
    LspPosition, LspRange, LspServerCapabilities, LspSignatureHelpPayload, LspSignatureInfo,
};
use crate::kernel::state::HoverSection;
use crate::kernel::symbol_card::{SymbolCard, SymbolQuestions, Usages};
use crate::models::FileTree;
use std::path::Path;

fn store_with_rust_file() -> (Store, PathBuf) {
    let root = std::env::temp_dir();
    let tree = FileTree::new(root.clone());
    let path = root.join("lsp_results.rs");
    let state = AppState::new(root, tree, EditorConfig::default());
    let mut store = Store::new(state);
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        path: path.clone(),
        content: "fn a() {\n    let x = 1;\n}\n".to_string(),
    }));
    (store, path)
}

fn tab(store: &Store) -> &crate::kernel::editor::EditorTabState {
    store.state.editor.pane.active_tab().unwrap()
}

fn hints_action(store: &Store, path: &Path, hints: &[(u32, u32, &str)]) -> Action {
    Action::LspInlayHints {
        path: path.to_path_buf(),
        version: tab(store).edit_version,
        range: LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: 3,
                character: 0,
            },
        },
        hints: hints
            .iter()
            .map(|&(line, character, label)| LspInlayHint {
                position: LspPosition { line, character },
                label: label.to_string(),
            })
            .collect(),
    }
}

#[test]
fn inlay_hints_are_ordered_by_column_then_label() {
    let (mut store, path) = store_with_rust_file();
    let action = hints_action(&store, &path, &[(1, 12, "z12"), (1, 4, "b4"), (1, 4, "a4")]);
    assert!(store.dispatch(action).state_changed);
    assert_eq!(tab(&store).inlay_hint_line(1).unwrap(), ["a4", "b4", "z12"]);
}

#[test]
fn type_hints_name_the_variable_they_belong_to() {
    let (mut store, path) = store_with_rust_file();
    // 第一行是 `    let x = 1;`
    let hints = [(1, 9, ": i32"), (1, 13, "-> u8"), (2, 1, ": ()")];
    let _ = store.dispatch(hints_action(&store, &path, &hints));
    assert_eq!(tab(&store).inlay_hint_line(1).unwrap(), ["x: i32", "-> u8"]);
    assert_eq!(tab(&store).inlay_hint_line(2).unwrap(), [": ()"]);
}

#[test]
fn inlay_hints_move_with_their_lines() {
    let hinted = |store: &Store| -> Vec<(usize, String)> {
        let tab = tab(store);
        let rows = 0..tab.buffer.len_lines();
        let shown = rows.filter_map(|row| Some((row, tab.inlay_hint_line(row)?.join(" "))));
        shown.filter(|(_, text)| !text.is_empty()).collect()
    };
    // 正文是 `fn a() {`、`    let x = 1;`、`}`。改 `start..end`，看提示现在在哪几行。
    let after = |start, end, inserted: &str| {
        let (mut store, path) = store_with_rust_file();
        let hints = [(1, 9, ": i32"), (2, 1, "fn a")];
        let _ = store.dispatch(hints_action(&store, &path, &hints));
        let at = |pos| tab(&store).buffer.pos_to_char(pos);
        let _ = store.dispatch(Action::Editor(EditorAction::ReplaceRanges {
            tab_id: tab(&store).id,
            edits: vec![(at(start)..at(end), inserted.to_string())],
        }));
        (hinted(&store), store)
    };
    let shown = |x: Option<usize>, a: Option<usize>| -> Vec<(usize, String)> {
        let x = x.map(|row| (row, "x: i32".to_string()));
        x.into_iter()
            .chain(a.map(|row| (row, "fn a".to_string())))
            .collect()
    };
    let cases = [
        // 在上面加一行、加两行，在两行之间加一行。
        ((0, 0), (0, 0), "// a\n", shown(Some(2), Some(3))),
        ((0, 8), (0, 8), "\n\n", shown(Some(3), Some(4))),
        ((1, 14), (1, 14), "\n", shown(Some(1), Some(3))),
        // 删掉上面一行、删掉它自己。
        ((0, 0), (1, 0), "", shown(Some(0), Some(1))),
        ((1, 0), (2, 0), "", shown(None, Some(1))),
        // 只在行里改，行没动。
        ((1, 12), (1, 13), "22", shown(Some(1), Some(2))),
    ];
    for (start, end, inserted, expected) in cases {
        let (rows, mut store) = after(start, end, inserted);
        assert_eq!(rows, expected, "{start:?}..{end:?} {inserted:?}");
        let _ = store.dispatch(Action::RunCommand(Command::Undo));
        let undone = hinted(&store);
        let last = undone.last().cloned();
        assert_eq!(last, shown(None, Some(2)).pop(), "{inserted:?}");
    }
}

#[test]
fn identical_inlay_hints_are_a_noop() {
    let (mut store, path) = store_with_rust_file();
    let first = hints_action(&store, &path, &[(1, 9, ": i32")]);
    let second = hints_action(&store, &path, &[(1, 9, ": i32")]);
    assert!(store.dispatch(first).state_changed);
    assert!(!store.dispatch(second).state_changed);
}

#[test]
fn folding_ranges_reach_the_tab_and_repeat_is_a_noop() {
    let (mut store, path) = store_with_rust_file();
    let version = tab(&store).edit_version;
    let action = || Action::LspFoldingRanges {
        path: path.clone(),
        version,
        ranges: vec![LspFoldingRange {
            start_line: 0,
            end_line: 2,
        }],
    };
    assert!(tab(&store).fold_marker_char(0).is_none());
    assert!(store.dispatch(action()).state_changed);
    assert!(tab(&store).fold_marker_char(0).is_some());
    assert!(!store.dispatch(action()).state_changed);
}

#[test]
fn results_for_an_old_version_are_dropped() {
    let (mut store, path) = store_with_rust_file();
    let stale = hints_action(&store, &path, &[(1, 9, ": i32")]);
    let _ = store.dispatch(Action::RunCommand(Command::InsertChar('x')));
    let _ = store.dispatch(stale);
    assert!(tab(&store).inlay_hint_line(1).is_none());
}

#[test]
fn hover_sections_keep_their_order_no_matter_which_comes_first() {
    let (mut store, _) = store_with_rust_file();
    let mut answer = |session, section, blocks: &[LspHoverBlock]| {
        let blocks = blocks.to_vec();
        let _ = store.dispatch(Action::LspHover {
            session,
            section,
            blocks,
        });
        store.state.ui.hover.display_text()
    };
    let code = LspHoverBlock::Code {
        language: Some("rust".to_string()),
        code: "fn a();\n".to_string(),
    };
    let text = |text: &str| LspHoverBlock::PlainText(text.to_string());

    assert_eq!(answer(2, HoverSection::Implementation, &[]), None);
    let shown = answer(
        2,
        HoverSection::Definition,
        &[text("Definition: a.rs:1"), code],
    );
    let definition = "Definition: a.rs:1\n\n```rust\nfn a();\n```";
    assert_eq!(shown.as_deref(), Some(definition));
    let shown = answer(2, HoverSection::Description, &[text(" docs\n"), text(" ")]);
    let both = format!("docs\n\n---\n\n{definition}");
    assert_eq!(shown.as_ref(), Some(&both));

    // 上一次悬浮的回答来晚了。
    let shown = answer(1, HoverSection::Implementation, &[text("stale")]);
    assert_eq!(shown, Some(both));
    let shown = answer(3, HoverSection::Description, &[text("next")]);
    assert_eq!(shown.as_deref(), Some("next"));
}

#[test]
fn a_symbol_card_asks_on_and_waits_for_the_usages() {
    let (mut store, path) = store_with_rust_file();
    let questions = SymbolQuestions {
        usages: true,
        ..Default::default()
    };
    let card = |session| Action::LspHoverCard {
        session,
        path: path.clone(),
        card: SymbolCard::default(),
        questions: questions.clone(),
    };
    let result = store.dispatch(card(5));
    assert!(matches!(
        &result.effects[..],
        [Effect::LspHoverDetailsRequest { session: 5, questions, .. }] if questions.usages
    ));
    assert!(store.state.ui.hover.is_active() && store.state.ui.hover.awaits_usages);
    // 上一次悬停的来晚了。
    let stale = store.dispatch(card(4));
    assert!(stale.effects.is_empty() && !stale.state_changed);

    let _ = store.dispatch(Action::LspHoverUsages {
        session: 5,
        usages: Usages::default(),
    });
    assert!(!store.state.ui.hover.awaits_usages);
    let blocks = vec![
        LspHoverBlock::Code {
            language: None,
            code: "fn a()".to_string(),
        },
        LspHoverBlock::Markdown("docs".to_string()),
    ];
    let _ = store.dispatch(Action::LspHover {
        session: 5,
        section: HoverSection::Description,
        blocks,
    });
    assert_eq!(store.state.ui.hover.docs.as_deref(), Some("docs"));
}

#[test]
fn clicking_types_goes_in_and_out() {
    let (mut store, path) = store_with_rust_file();
    let card = |session, name: &str| Action::LspHoverCard {
        session,
        path: path.clone(),
        card: SymbolCard {
            name: name.to_string(),
            ..Default::default()
        },
        questions: SymbolQuestions::default(),
    };
    let usages = |session, total| Action::LspHoverUsages {
        session,
        usages: Usages {
            total,
            ..Default::default()
        },
    };
    let follow = |name: &str| Action::LspHoverFollow {
        name: name.to_string(),
    };
    let nothing = |session| Action::LspHover {
        session,
        section: HoverSection::Description,
        blocks: Vec::new(),
    };
    let levels = |store: &Store| {
        let hover = &store.state.ui.hover;
        let levels = hover.trail.iter().chain([hover]);
        levels
            .map(|level| level.title().to_string())
            .collect::<Vec<_>>()
    };

    let _ = store.dispatch(card(1, "entries"));
    let _ = store.dispatch(usages(1, 7));
    let _ = store.dispatch(follow("Entry"));
    // 说明到了才换过去。
    assert!(!store.dispatch(nothing(5)).state_changed);
    assert_eq!(levels(&store), ["entries"]);
    let _ = store.dispatch(card(5, "Entry"));
    let _ = store.dispatch(follow("Info"));
    let _ = store.dispatch(card(9, "ValueInfo"));
    // 点的是别名，写的还是点的那个名字。
    assert_eq!(levels(&store), ["entries", "Entry", "Info"]);
    assert_eq!(store.state.ui.hover.root, 1);

    assert!(
        store
            .dispatch(Action::LspHoverBack { depth: 0 })
            .state_changed
    );
    assert_eq!(levels(&store), ["entries"]);
    // 里面那层用在哪里，晚到了不算在外面这层上。
    assert!(!store.dispatch(usages(9, 3)).state_changed);
    assert_eq!(store.state.ui.hover.usages.as_ref().unwrap().total, 7);
    assert!(
        !store
            .dispatch(Action::LspHoverBack { depth: 0 })
            .state_changed
    );

    // 接着点，或者停到别处，都照常。
    let _ = store.dispatch(follow("Entry"));
    let _ = store.dispatch(card(12, "Entry"));
    assert_eq!(levels(&store), ["entries", "Entry"]);
    let _ = store.dispatch(card(15, "other"));
    assert_eq!(levels(&store), ["other"]);
}

#[test]
fn signature_help_lives_as_long_as_the_cursor_is_in_the_call() {
    let (mut store, _) = store_with_rust_file();
    let press = |store: &mut Store, command| {
        let result = store.dispatch(Action::RunCommand(command));
        let asked = |effect: &Effect| matches!(effect, Effect::LspSignatureHelpRequest { .. });
        result.effects.iter().any(asked)
    };
    let answer = || Action::LspSignatureHelp {
        payload: LspSignatureHelpPayload {
            signatures: vec![
                LspSignatureInfo {
                    label: "fn f(甲: i32, b: i32)".to_string(),
                    documentation: Some(LspMarkup::Markdown("Adds.".to_string())),
                    parameters: vec![
                        LspParameterLabel::Offsets { start: 5, end: 11 },
                        LspParameterLabel::Simple("b: i32".to_string()),
                    ],
                },
                LspSignatureInfo {
                    label: "fn f()".to_string(),
                    documentation: None,
                    parameters: Vec::new(),
                },
            ],
            active_signature: None,
            active_parameter: None,
        },
    };
    let text = |store: &Store| store.state.ui.signature_help.text.clone();

    assert!(
        !press(&mut store, Command::InsertChar(',')),
        "not in a call"
    );
    assert!(press(&mut store, Command::InsertChar('(')));
    let _ = store.dispatch(answer());
    let shown = text(&store);
    assert_eq!(shown.as_deref(), Some("fn f([甲: i32], b: i32) (2)\nAdds."));

    press(&mut store, Command::InsertChar('1'));
    assert_eq!(text(&store), shown);
    press(&mut store, Command::DELETE_BACKWARD);
    assert_eq!(text(&store), shown);
    // 新的还没到之前不闪。
    assert!(press(&mut store, Command::InsertChar(',')));
    assert_eq!(text(&store), shown);
    press(&mut store, Command::Move(Motion::Left, 1));
    press(&mut store, Command::Move(Motion::Left, 1));
    assert!(!store.state.ui.signature_help.is_active());
}

#[test]
fn an_outdated_answer_is_asked_for_again_while_it_is_still_wanted() {
    let (mut store, _) = store_with_rust_file();
    let run = |store: &mut Store, command| store.dispatch(Action::RunCommand(command)).effects;
    let ask_again = |store: &mut Store, command| {
        let outdated = Action::LspAnswerOutdated { command };
        let effects = store.dispatch(outdated).effects;
        effects.into_iter().find_map(|effect| match effect {
            Effect::LspSignatureHelpRequest { position, .. }
            | Effect::LspCompletionRequest { position, .. } => Some(position.character),
            _ => None,
        })
    };

    let signature = Command::LspSignatureHelp;
    assert_eq!(ask_again(&mut store, signature.clone()), None);
    run(&mut store, Command::InsertChar('('));
    run(&mut store, Command::InsertChar('1'));
    assert_eq!(ask_again(&mut store, signature.clone()), Some(2));
    run(&mut store, Command::InsertChar(')'));
    assert_eq!(ask_again(&mut store, signature), None);

    // 按键要的补全，光标处没有名字也要重新问；改过之后就看还是不是在写名字。
    let completion = Command::LspCompletion;
    run(&mut store, completion.clone());
    assert_eq!(ask_again(&mut store, completion.clone()), Some(3));
    run(&mut store, Command::InsertChar('a'));
    assert_eq!(ask_again(&mut store, completion.clone()), Some(4));
    run(&mut store, Command::InsertChar(';'));
    assert_eq!(ask_again(&mut store, completion), None);
    assert_eq!(store.state.ui.completion.pending_request, None);
}

#[test]
fn a_command_the_file_cannot_use_says_why() {
    let (mut store, path) = store_with_rust_file();
    let run = |store: &mut Store, command| {
        store.state.ui.notice = None;
        let result = store.dispatch(Action::RunCommand(command));
        let notice = store.state.ui.notice.take();
        (result.effects.len(), notice.map(|notice| notice.text))
    };
    // 服务器还没说自己会什么时先问着。
    assert_eq!(run(&mut store, Command::LspDefinition), (1, None));

    let key = store.state.lsp_client_key(&path).unwrap();
    let _ = store.dispatch(Action::LspServerCapabilities {
        server: key.server,
        root: key.root,
        capabilities: LspServerCapabilities {
            range_format: true,
            ..Default::default()
        },
    });
    let refused = "This language server has no support for go to definition";
    let refused = (0, Some(refused.to_string()));
    assert_eq!(run(&mut store, Command::LspDefinition), refused);
    let _ = store.dispatch(Action::RunCommand(Command::SelectAll));
    assert_eq!(run(&mut store, Command::LspFormatSelection), (1, None));

    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        path: path.with_file_name("notes.txt"),
        content: String::new(),
    }));
    let refused = (0, Some("No language server for this file".to_string()));
    assert_eq!(run(&mut store, Command::LspRename), refused);
}
