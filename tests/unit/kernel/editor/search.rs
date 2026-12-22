use crate::core::edit::Motion;
use crate::core::Command;
use crate::kernel::editor::{EditorAction, EditorState, SearchBarState};
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

fn editor_with(text: &str) -> EditorState {
    let mut editor = EditorState::new(EditorConfig::default());
    open(&mut editor, "a.txt", text);
    editor
}

fn open(editor: &mut EditorState, name: &str, text: &str) {
    editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from(name),
        content: text.to_string(),
    });
}

fn run(editor: &mut EditorState, command: Command) {
    editor.apply_command(0, command);
}

fn input(editor: &mut EditorState, text: &str) {
    editor.dispatch_action(EditorAction::SearchBarInput {
        pane: 0,
        text: text.to_string(),
    });
}

fn bar(editor: &EditorState) -> &SearchBarState {
    &editor.pane(0).unwrap().search_bar
}

/// 当前匹配的序号、匹配总数、光标位置。
fn place(editor: &EditorState) -> (Option<usize>, usize, (usize, usize)) {
    let bar = bar(editor);
    let tab = editor.pane(0).unwrap().active_tab().unwrap();
    (
        bar.current_match_index,
        bar.matches.len(),
        tab.buffer.cursor(),
    )
}

fn text(editor: &EditorState) -> String {
    let tab = editor.pane(0).unwrap().active_tab().unwrap();
    tab.buffer.text()
}

#[test]
fn typing_jumps_to_the_first_match_after_the_cursor() {
    let mut editor = editor_with("foo\nbar\nfob foo\n");
    run(&mut editor, Command::Move(Motion::Down, 1));
    run(&mut editor, Command::Find);
    input(&mut editor, "fo");
    assert_eq!(place(&editor), (Some(1), 3, (2, 0)));
    input(&mut editor, "o");
    assert_eq!(place(&editor), (Some(1), 2, (2, 4)));
}

#[test]
fn stepping_wraps_around_and_follows_the_cursor() {
    let mut editor = editor_with("x\nx\nx\n");
    run(&mut editor, Command::Find);
    input(&mut editor, "x");
    run(&mut editor, Command::FindPrev);
    assert_eq!(place(&editor), (Some(2), 3, (2, 0)));
    run(&mut editor, Command::FindNext);
    assert_eq!(place(&editor), (Some(0), 3, (0, 0)));

    // 用鼠标把光标放到第一处后面，下一处就是第二处，上一处就是第一处。
    let click = EditorAction::PlaceCursor {
        pane: 0,
        row: 0,
        col: 1,
        granularity: crate::models::Granularity::Char,
    };
    editor.dispatch_action(click.clone());
    run(&mut editor, Command::FindNext);
    assert_eq!(place(&editor).2, (1, 0));
    editor.dispatch_action(click);
    run(&mut editor, Command::FindPrev);
    assert_eq!(place(&editor).2, (0, 0));
}

#[test]
fn results_follow_the_text_and_the_active_tab() {
    let mut editor = editor_with("x x");
    run(&mut editor, Command::Find);
    input(&mut editor, "x");
    editor.dispatch_action(EditorAction::InsertText {
        pane: 0,
        text: "xx".to_string(),
    });
    assert_eq!(bar(&editor).matches.len(), 4);
    run(&mut editor, Command::Undo);
    assert_eq!(bar(&editor).matches.len(), 2);

    open(&mut editor, "b.txt", "x");
    assert_eq!(bar(&editor).matches.len(), 1);
    run(&mut editor, Command::PrevTab);
    assert_eq!(bar(&editor).matches.len(), 2);
}

#[test]
fn closing_forgets_the_results_but_not_the_query() {
    let mut editor = editor_with("x");
    run(&mut editor, Command::Find);
    input(&mut editor, "x");
    run(&mut editor, Command::EditorSearchBarClose);
    assert!(!bar(&editor).visible);
    assert!(bar(&editor).matches.is_empty());
    run(&mut editor, Command::Find);
    assert_eq!(bar(&editor).query.pattern, "x");
    assert_eq!(bar(&editor).matches.len(), 1);
}

#[test]
fn opening_with_a_selection_searches_for_it() {
    let mut editor = editor_with("one two\ntwo\n");
    editor.dispatch_action(EditorAction::PlaceCursor {
        pane: 0,
        row: 0,
        col: 5,
        granularity: crate::models::Granularity::Word,
    });
    run(&mut editor, Command::Find);
    assert_eq!(bar(&editor).query.pattern, "two");
    assert_eq!(place(&editor), (Some(0), 2, (0, 4)));
    run(&mut editor, Command::FindNext);
    assert_eq!(place(&editor).2, (1, 0));
}

#[test]
fn a_broken_regex_is_reported_until_it_is_fixed() {
    let mut editor = editor_with("(a)");
    run(&mut editor, Command::Find);
    run(&mut editor, Command::EditorSearchBarToggleRegex);
    input(&mut editor, r"\(a");
    assert_eq!(bar(&editor).matches.len(), 1);
    input(&mut editor, "(");
    assert!(bar(&editor).last_error.is_some());
    assert!(bar(&editor).matches.is_empty());
    run(&mut editor, Command::EditorSearchBarBackspace);
    assert!(bar(&editor).last_error.is_none());
    assert_eq!(bar(&editor).matches.len(), 1);
}

fn start_replacing(editor: &mut EditorState, pattern: &str, replacement: &str) {
    run(editor, Command::Replace);
    input(editor, pattern);
    run(editor, Command::EditorSearchBarSwitchField);
    input(editor, replacement);
}

#[test]
fn replacing_one_moves_on_to_the_next() {
    let mut editor = editor_with("a b a a");
    start_replacing(&mut editor, "a", "aa");
    run(&mut editor, Command::EditorSearchBarReplaceCurrent);
    assert_eq!(text(&editor), "aa b a a");
    assert_eq!(place(&editor), (Some(2), 4, (0, 5)));
}

#[test]
fn replacing_shows_the_match_before_changing_it() {
    let mut editor = editor_with("a b a");
    start_replacing(&mut editor, "a", "c");
    run(&mut editor, Command::Move(Motion::Right, 1));
    run(&mut editor, Command::EditorSearchBarReplaceCurrent);
    assert_eq!(text(&editor), "a b a");
    run(&mut editor, Command::EditorSearchBarReplaceCurrent);
    assert_eq!(text(&editor), "c b a");
}

#[test]
fn replacing_all_is_one_undo_step() {
    let mut editor = editor_with("中=1\nb=2\n");
    run(&mut editor, Command::Replace);
    run(&mut editor, Command::EditorSearchBarToggleRegex);
    input(&mut editor, r"(\w)=(\d)");
    run(&mut editor, Command::EditorSearchBarSwitchField);
    input(&mut editor, "$2:$1!");
    run(&mut editor, Command::EditorSearchBarReplaceAll);
    assert_eq!(text(&editor), "1:中!\n2:b!\n");
    assert!(bar(&editor).matches.is_empty());
    run(&mut editor, Command::Undo);
    assert_eq!(text(&editor), "中=1\nb=2\n");
    assert_eq!(bar(&editor).matches.len(), 2);
    run(&mut editor, Command::Redo);
    assert_eq!(text(&editor), "1:中!\n2:b!\n");
}

#[test]
fn replacing_all_matches_that_touch_each_other() {
    let mut editor = editor_with("aaaaa");
    start_replacing(&mut editor, "aa", "b");
    run(&mut editor, Command::EditorSearchBarReplaceAll);
    assert_eq!(text(&editor), "bba");
}

fn replace_with(editor: &mut EditorState, search: &str, with: &str) {
    run(editor, Command::Replace);
    input(editor, search);
    run(editor, Command::EditorSearchBarSwitchField);
    input(editor, with);
}

#[test]
fn replacing_with_the_same_text_moves_on() {
    let mut editor = editor_with("foo Foo foo\n");
    replace_with(&mut editor, "foo", "Foo");
    for _ in 0..3 {
        run(&mut editor, Command::EditorSearchBarReplaceCurrent);
    }
    assert_eq!(text(&editor), "Foo Foo Foo\n");

    // 什么都没换，结果也还在。
    let (_, count, _) = place(&editor);
    run(&mut editor, Command::EditorSearchBarReplaceAll);
    assert_eq!(place(&editor).1, count);
}

#[test]
fn shrinking_matches_can_still_be_replaced_one_by_one() {
    let mut editor = editor_with("aaa aaa");
    run(&mut editor, Command::Find);
    run(&mut editor, Command::EditorSearchBarToggleRegex);
    run(&mut editor, Command::EditorSearchBarClose);
    replace_with(&mut editor, "a+", "a");
    run(&mut editor, Command::EditorSearchBarReplaceAll);
    assert_eq!(text(&editor), "a a");
    run(&mut editor, Command::EditorSearchBarReplaceCurrent);
    assert_eq!(text(&editor), "a a");
}

#[test]
fn whole_words_last_until_the_search_text_is_edited() {
    let mut editor = editor_with("foo foobar foo\n");
    editor.config.vim_mode = true;
    let word = Motion::WordAtCaret {
        forward: true,
        whole: true,
    };
    run(&mut editor, Command::Move(word, 1));
    run(&mut editor, Command::Replace);
    run(&mut editor, Command::EditorSearchBarSwitchField);
    input(&mut editor, "x");
    assert_eq!(place(&editor).1, 2);
    run(&mut editor, Command::EditorSearchBarSwitchField);
    run(&mut editor, Command::EditorSearchBarBackspace);
    assert_eq!(place(&editor).1, 3);
    run(&mut editor, Command::EditorSearchBarClose);

    // 选中一段再查找，找的就是这一段，不要求是整个词。
    run(&mut editor, Command::Move(word, 1));
    run(&mut editor, Command::Move(Motion::Right, 1));
    run(&mut editor, Command::Move(Motion::Left, 1));
    for _ in 0..6 {
        run(&mut editor, Command::Move(Motion::Right, 1));
    }
    run(&mut editor, Command::Select(Motion::Right, 3));
    run(&mut editor, Command::Find);
    assert_eq!(place(&editor).1, 1);
}
