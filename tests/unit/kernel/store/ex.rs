use super::*;
use crate::core::edit::Motion;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::{Action, AppState, Store};
use crate::models::FileTree;

const FILE: &str = "/ws/a.txt";

/// 打开一个文件，vim 模式，光标在第 `row` 行开头。
fn open(text: &str, row: usize) -> Store {
    let root = PathBuf::from("/ws");
    let config = EditorConfig {
        vim_mode: true,
        ..EditorConfig::default()
    };
    let tree = FileTree::new(root.clone());
    let mut store = Store::new(AppState::new(root, tree, config));
    for action in [
        EditorAction::OpenFile {
            pane: 0,
            path: PathBuf::from(FILE),
            content: text.to_string(),
        },
        EditorAction::SetViewportSize {
            pane: 0,
            width: 80,
            height: 10,
        },
    ] {
        let _ = store.dispatch(Action::Editor(action));
    }
    place(&mut store, row, 0);
    store
}

fn place(store: &mut Store, row: usize, col: usize) {
    let pane = &mut store.state.editor.panes[0];
    pane.active_tab_mut().unwrap().buffer.set_cursor(row, col);
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

fn type_line(store: &mut Store, line: &str) -> Vec<Effect> {
    let mut effects = run(store, Command::Vim(VimCommand::CommandLine { rows: None }));
    for ch in line.chars() {
        effects.extend(store.dispatch(Action::CommandLineAppend(ch)).effects);
    }
    effects
}

fn ex(store: &mut Store, line: &str) -> Vec<Effect> {
    type_line(store, line);
    run(store, Command::CommandLineConfirm)
}

fn tab(store: &Store) -> &EditorTabState {
    store.state.active_tab().unwrap()
}

/// 屏幕上的第一行。
fn top(store: &Store) -> usize {
    let tab = tab(store);
    tab.screen_rows(&tab.viewport)[0].line
}

fn text(store: &Store) -> String {
    tab(store).buffer.text()
}

fn notice(store: &Store) -> &str {
    let notice = store.state.ui.notice.as_ref();
    notice.map_or("", |notice| notice.text.as_str())
}

/// 在 `text` 的第 `row` 行执行 `line` 之后的正文。
fn after(before: &str, row: usize, line: &str) -> String {
    let mut store = open(before, row);
    ex(&mut store, line);
    text(&store)
}

fn answer(store: &mut Store, label: &str) {
    let dialog = store.state.ui.confirm_dialog.as_ref().expect("a question");
    let index = dialog
        .choices
        .iter()
        .position(|choice| choice.label == label);
    let _ = store.dispatch(Action::ConfirmDialogChoose(index.unwrap()));
}

#[test]
fn line_commands_change_the_lines_they_name() {
    let abc = "a\nb\nc\nd\n";
    for (row, line, expected) in [
        (1, "d", "a\nc\nd\n"),
        (0, "2,3d", "a\nd\n"),
        (0, "3,2d", "a\nd\n"),
        (1, ".,$d", "a\n"),
        (0, "$t0", "d\na\nb\nc\nd\n"),
        (0, "m$", "b\nc\nd\na\n"),
        (3, "m0", "d\na\nb\nc\n"),
        (0, "1,2m3", "c\na\nb\nd\n"),
        (0, "t.", "a\na\nb\nc\nd\n"),
        (0, "1,3j", "a b c\nd\n"),
        (0, "1,3j!", "abc\nd\n"),
        (0, "sort!", "d\nc\nb\na\n"),
        (0, "g/[bc]/d", "a\nd\n"),
        (0, "v/[bc]/d", "b\nc\n"),
        (0, "/c/d", "a\nb\nd\n"),
        (0, "2,3>", "a\n\tb\n\tc\nd\n"),
    ] {
        assert_eq!(after(abc, row, line), expected, "{line}");
    }
}

#[test]
fn a_file_without_a_last_line_break_keeps_its_lines_apart() {
    assert_eq!(after("a\nb", 0, "m$"), "b\na");
    assert_eq!(after("a\nb", 0, "t$"), "a\nb\na");
    assert_eq!(after("a\nb", 0, "2d"), "a");
    assert_eq!(after("b\na", 0, "sort"), "a\nb");
    assert_eq!(after("a\nb\nb", 0, "g/b/d"), "a");
}

#[test]
fn sorting_can_ignore_case_and_read_numbers() {
    assert_eq!(after("b\nA\na\n", 0, "sort i"), "A\na\nb\n");
    assert_eq!(after("x10\nx9\ny\n", 0, "sort n"), "y\nx9\nx10\n");
    assert_eq!(after("b\na\nb\n", 0, "sort u"), "a\nb\n");
}

#[test]
fn replacing_is_one_step_to_undo() {
    let mut store = open("a a\na a\n", 0);
    ex(&mut store, "%s/a/b/g");
    assert_eq!(text(&store), "b b\nb b\n");
    assert_eq!(notice(&store), "4 replacements on 2 lines");
    assert_eq!(tab(&store).buffer.cursor().0, 1);
    run(&mut store, Command::Vim(VimCommand::Undo { count: 1 }));
    assert_eq!(text(&store), "a a\na a\n");
}

#[test]
fn a_replacement_can_be_repeated() {
    let mut store = open("a\na\na\n", 0);
    ex(&mut store, "s/a/b/");
    place(&mut store, 1, 0);
    ex(&mut store, "s");
    place(&mut store, 2, 0);
    run(
        &mut store,
        Command::Vim(VimCommand::Play {
            register: ':',
            count: 1,
        }),
    );
    assert_eq!(text(&store), "b\nb\nb\n");
}

#[test]
fn the_search_goes_on_with_what_was_replaced() {
    let mut store = open("x\nfoo\nfoo\n", 0);
    ex(&mut store, r"2s/\<foo\>/bar/");
    let next = Motion::Search { reversed: false };
    run(&mut store, Command::Move(next, 1));
    assert_eq!(tab(&store).buffer.cursor(), (2, 0));
}

#[test]
fn matching_lines_can_be_changed_on_their_own() {
    let text = "keep a\ndrop a\nkeep a\n";
    let expected = "keep b\ndrop a\nkeep b\n";
    assert_eq!(after(text, 0, "g/keep/s/a$/b/"), expected);
}

#[test]
fn what_will_change_is_shown_while_typing() {
    let mut store = open("a\nb a\n", 0);
    type_line(&mut store, "%s/a");
    assert_eq!(tab(&store).previewed_in(1)[0].new, None);
    for ch in "/xy".chars() {
        let _ = store.dispatch(Action::CommandLineAppend(ch));
    }
    let shown = tab(&store).previewed_in(1);
    assert_eq!(
        (shown[0].start, shown[0].end, shown[0].new),
        (2, 3, Some("xy"))
    );
    assert_eq!(text(&store), "a\nb a\n");
    run(&mut store, Command::CommandLineClose);
    assert!(tab(&store).preview.is_none());
}

#[test]
fn the_preview_scrolls_there_and_back() {
    let lines: String = (0..100).map(|n| format!("line {n}\n")).collect();
    let mut store = open(&lines, 0);
    type_line(&mut store, "%s/line 80/x");
    assert!((70..=80).contains(&top(&store)));
    run(&mut store, Command::CommandLineClose);
    assert_eq!(top(&store), 0);
}

#[test]
fn each_replacement_can_be_asked_about() {
    let mut store = open("a\na\na\na\n", 0);
    ex(&mut store, "%s/a/b/c");
    answer(&mut store, "Yes");
    answer(&mut store, "No");
    answer(&mut store, "All");
    assert_eq!(text(&store), "b\na\nb\nb\n");
    assert!(tab(&store).preview.is_none());
    run(&mut store, Command::Vim(VimCommand::Undo { count: 1 }));
    assert_eq!(text(&store), "a\na\na\na\n");

    ex(&mut store, "%s/a/b/c");
    answer(&mut store, "Yes");
    let _ = store.dispatch(Action::ConfirmDialogCancel);
    assert_eq!(text(&store), "b\na\na\na\n");
}

#[test]
fn quitting_only_drops_what_was_said() {
    let mut store = open("a\n", 0);
    ex(&mut store, "d");
    ex(&mut store, "q");
    assert!(store.state.ui.confirm_dialog.is_some());
    let _ = store.dispatch(Action::ConfirmDialogCancel);
    assert!(!store.state.ui.should_quit);
    ex(&mut store, "q!");
    assert!(store.state.ui.should_quit);
}

#[test]
fn files_are_named_from_the_workspace() {
    let mut store = open("a\n", 0);
    let effects = ex(&mut store, "e src/../b.txt");
    assert!(matches!(&effects[..], [Effect::EditFile(path)] if path == Path::new("/ws/b.txt")));
    let effects = ex(&mut store, "w copy.txt");
    assert!(matches!(
        &effects[..],
        [Effect::SaveCopy { path, overwrite: false, .. }] if path == Path::new("/ws/copy.txt")
    ));
    let effects = ex(&mut store, "w a.txt");
    assert!(matches!(&effects[..], [Effect::WriteFile { path, .. }] if path == Path::new(FILE)));
}

#[test]
fn only_the_named_lines_are_written_to_another_file() {
    for (before, line, expected) in [
        ("a\nb\nc\n", "1,2w part.txt", "a\nb\n"),
        ("a\nb\nc", "2,$w part.txt", "b\nc"),
        ("a\nb\nc", "w part.txt", "a\nb\nc"),
    ] {
        let mut store = open(before, 0);
        let effects = ex(&mut store, line);
        let [Effect::SaveCopy { rope, .. }] = &effects[..] else {
            panic!("{effects:?}");
        };
        assert_eq!(rope.to_string(), expected, "{line}");
    }
}

#[test]
fn finding_nothing_can_be_allowed() {
    let mut store = open("a\nb\n", 0);
    ex(&mut store, "%s/zzz//e | 1d");
    assert_eq!(text(&store), "b\n");
    assert_eq!(notice(&store), "");
    ex(&mut store, "%s/zzz// | 1d");
    assert_eq!(text(&store), "b\n");
    assert_eq!(notice(&store), "Not found: zzz");
}

#[test]
fn a_key_bound_to_an_unknown_command_says_so() {
    let mut store = open("a\n", 0);
    run(&mut store, Command::from_name("sav"));
    assert_eq!(notice(&store), "No such command: sav");
}

#[test]
fn paths_ask_for_the_folder_they_are_in() {
    let mut store = open("a\n", 0);
    let effects = type_line(&mut store, "e src/m");
    let folders: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::ListFolder { path, .. } => Some(path.as_path()),
            _ => None,
        })
        .collect();
    assert_eq!(folders.last(), Some(&Path::new("/ws/src")));
}

#[test]
fn settings_change_for_now() {
    let mut store = open("a\n", 0);
    ex(&mut store, "set rnu ts=4");
    let config = &store.state.editor.config;
    assert!(config.relative_line_numbers);
    assert_eq!(config.tab_size, 4);
    ex(&mut store, "set nornu | set nu!");
    let config = &store.state.editor.config;
    assert!(!config.relative_line_numbers && !config.show_line_numbers);
    ex(&mut store, "set wrap");
    assert_eq!(notice(&store), "Unknown setting: wrap");
}

#[test]
fn mistakes_change_nothing_and_are_named() {
    for (line, message) in [
        ("wirte", "No such command: wirte"),
        ("99d", "There is no such line"),
        ("%s/zzz/x/", "Not found: zzz"),
        ("1,3m2", "Cannot move lines into themselves"),
        ("'zd", "No such mark"),
    ] {
        let mut store = open("a\nb\nc\n", 0);
        ex(&mut store, line);
        assert_eq!(notice(&store), message, "{line}");
        assert_eq!(text(&store), "a\nb\nc\n", "{line}");
        assert!(store.state.editor.vim.failed);
    }
}

#[test]
fn copied_lines_can_be_put_elsewhere() {
    let mut store = open("a\nb\nc\n", 2);
    ex(&mut store, "1,2y");
    assert_eq!(tab(&store).buffer.cursor().0, 2);
    ex(&mut store, "0pu");
    assert_eq!(text(&store), "a\nb\na\nb\nc\n");
}

/// 一行一个用例：`[正文, 行, 列, 命令, 执行后的正文, 行, 列, 寄存器]`，答案是 Neovim 0.12 给的。
const FROM_NVIM: &str = include_str!("../../../fixtures/vim_lines.jsonl");

#[test]
fn command_lines_do_what_they_do_in_neovim() {
    type Case = (String, usize, usize, String, String, usize, usize, String);
    let mut wrong = Vec::new();
    for case in FROM_NVIM.lines() {
        let (before, row, col, keys, to, to_row, to_col, register): Case =
            serde_json::from_str(case).unwrap();
        let mut store = open(&before, 0);
        place(&mut store, row, col);
        let registers = &mut store.state.editor.vim.registers;
        registers.take_deleted('"', Clip::from_text("ab"));
        ex(&mut store, keys[1..].trim_end_matches("<CR>"));
        let buffer = &tab(&store).buffer;
        let (got_row, _) = buffer.cursor();
        let got_col = buffer.cursor_char_offset() - buffer.rope().line_to_char(got_row);
        let same_text = text(&store).trim_end_matches('\n') == to.trim_end_matches('\n');
        let taken = store.state.editor.vim.registers.get('"').unwrap().text();
        if !same_text || (got_row, got_col) != (to_row, to_col) || taken != register {
            let got = text(&store);
            wrong.push(format!(
                "{keys} in {before:?}\n  {got:?} {got_row},{got_col} {taken:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn questions_stop_when_another_program_changes_the_file() {
    let mut store = open("foo\nfoo\nfoo\n", 0);
    ex(&mut store, "%s/foo/bar/c");
    let config = EditorConfig::default();
    let pane = &mut store.state.editor.panes[0];
    let tab = pane.active_tab_mut().unwrap();
    tab.reload_from_content("a\n", &config);
    let _ = store.answer_substitute(SubstituteAnswer::All);
    assert_eq!(text(&store), "a\n");
    assert!(store.state.ui.substituting.is_none());
    assert!(store.state.ui.notice.as_ref().unwrap().is_error);
}

#[test]
fn putting_the_clipboard_adds_whole_lines() {
    let mut store = open("abc\ndef\n", 0);
    let effects = ex(&mut store, "put +");
    let [Effect::RequestClipboardText { put: Some(put), .. }] = effects[..] else {
        panic!("{effects:?}");
    };
    let text_from_outside = "foo".to_string();
    store.editor(EditorAction::PutText {
        pane: 0,
        text: text_from_outside,
        put,
    });
    assert_eq!(text(&store), "abc\nfoo\ndef\n");
}

#[test]
fn replacing_on_matching_lines_can_count_or_ask_first() {
    let mut store = open("a\nb\n", 0);
    ex(&mut store, "g/a/s/a//n");
    assert_eq!(text(&store), "a\nb\n");
    assert_eq!(notice(&store), "1 match on 1 line");

    ex(&mut store, "g/a/s/a/x/c");
    assert_eq!(text(&store), "a\nb\n");
    answer(&mut store, "Yes");
    assert_eq!(text(&store), "x\nb\n");
}

#[test]
fn new_line_breaks_are_the_ones_the_file_uses() {
    let cases = [
        ("b\r\na\r\n", "%sort", "a\r\nb\r\n"),
        ("a\r\nb\r\n", "t.", "a\r\na\r\nb\r\n"),
        ("a\r\nb\r\nc\r\n", "m$", "b\r\nc\r\na\r\n"),
        ("a,b\r\n", r"s/,/,\r/", "a,\r\nb\r\n"),
        ("a,b\n", r"s/,/,\r/", "a,\nb\n"),
    ];
    for (before, line, expected) in cases {
        assert_eq!(after(before, 0, line), expected, "{line}");
    }
}
