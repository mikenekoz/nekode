use super::*;

fn typed(input: &str) -> CommandLineState {
    let mut line = CommandLineState::open();
    input.chars().for_each(|ch| line.insert(ch));
    line
}

fn typed_vim(input: &str) -> CommandLineState {
    let mut line = CommandLineState::open_vim(String::new());
    input.chars().for_each(|ch| line.insert(ch));
    line
}

fn first(input: &str) -> Command {
    match typed(input).matches.remove(0).choice {
        Choice::Run(command) => command,
        other => panic!("{input} chose {other:?}"),
    }
}

fn labels(line: &CommandLineState) -> Vec<&str> {
    line.matches
        .iter()
        .map(|found| found.label.as_str())
        .collect()
}

fn folder(names: &[&str]) -> Vec<DirEntryInfo> {
    let entry = |name: &&str| DirEntryInfo {
        name: name.trim_end_matches('/').to_string(),
        is_dir: name.ends_with('/'),
    };
    names.iter().map(entry).collect()
}

#[test]
fn vim_abbreviations_win_over_names() {
    assert_eq!(first("w"), Command::Save);
    assert_eq!(first("q"), Command::Quit);
    assert_eq!(first("wq"), Command::SaveAndQuit);
}

#[test]
fn names_match_by_initials_and_words() {
    assert_eq!(first("ts"), Command::ToggleSidebar);
    assert_eq!(first("gtd"), Command::LspDefinition);
    assert_eq!(first("def go"), Command::LspDefinition);
    assert!(typed("zzz").matches.is_empty());
}

#[test]
fn numbers_go_to_a_line() {
    let at = |line, column| Command::GoToLine { line, column };
    assert_eq!(first("42"), at(42, None));
    assert_eq!(first("42:7"), at(42, Some(7)));
    assert_eq!(first("42:"), at(42, None));
}

#[test]
fn the_selection_wraps_and_resets_when_typing() {
    let mut line = typed("lsp");
    assert!(line.move_selection(-1));
    assert_eq!(line.selected, Some(line.matches.len() - 1));
    assert!(line.move_selection(1));
    assert_eq!(line.selected, Some(0));
    line.move_selection(2);
    line.insert('h');
    assert_eq!(line.selected, Some(0));
}

#[test]
fn full_vim_commands_come_before_names_in_the_list() {
    for input in ["%s/a/b/g", "10,20d", "wa", "e src/main.rs", "set rnu", "q!"] {
        assert_eq!(typed(input).matches[0].choice, Choice::Typed, "{input}");
    }
    // 找命令时打的一个词碰巧是会改正文的 vim 命令，回车不能就这么改了。
    for input in ["sort", "d", "red"] {
        assert_ne!(typed(input).matches[0].choice, Choice::Typed, "{input}");
    }
}

#[test]
fn the_vim_line_only_suggests() {
    assert!(typed_vim("").matches.is_empty());
    let line = typed_vim("w");
    assert_eq!(line.selected, None);
    assert_eq!(line.matches[0].choice, Choice::Fill("w".to_string()));
    assert!(typed_vim("10,20d").matches.is_empty());
}

#[test]
fn tab_walks_through_the_suggestions() {
    let mut line = typed_vim("no");
    assert!(line.complete(1));
    assert_eq!(line.input, "noh");

    let mut line = typed_vim("w");
    let names: Vec<_> = (0..3)
        .map(|_| {
            line.complete(1);
            line.input.clone()
        })
        .collect();
    assert_eq!(names, ["wa", "wq", "wqa"]);
    line.complete(-1);
    assert_eq!(line.input, "wq");
}

#[test]
fn paths_are_completed_folder_by_folder() {
    let mut line = typed_vim("e ");
    assert!(line.needs_folder());
    assert_eq!(line.folder_being_typed(), Some(""));
    assert!(line.set_folder(
        String::new(),
        folder(&["README.md", ".git/", "src/", "my notes.md"])
    ));
    assert!(!line.needs_folder());
    assert_eq!(labels(&line), ["src/", "my notes.md", "README.md"]);

    line.insert('s');
    assert!(line.complete(1));
    assert_eq!(line.input, "e src/");
    assert_eq!(line.folder_being_typed(), Some("src/"));
    assert!(line.needs_folder());
    // 别的文件夹的结果来晚了，不要。
    assert!(!line.set_folder(String::new(), folder(&["old"])));
    assert!(line.set_folder("src/".to_string(), folder(&["main.rs", "lib.rs"])));
    line.complete(1);
    assert_eq!(line.input, "e src/lib.rs");
    line.complete(1);
    assert_eq!(line.input, "e src/main.rs");
}

#[test]
fn spaces_in_names_are_escaped() {
    let mut line = typed_vim("w! my");
    line.set_folder(String::new(), folder(&["my notes.md"]));
    line.complete(1);
    assert_eq!(line.input, "w! my\\ notes.md");
}

#[test]
fn hidden_files_show_up_once_asked_for() {
    let mut line = typed_vim("e .");
    line.set_folder(String::new(), folder(&[".github/", "src/"]));
    assert_eq!(labels(&line), [".github/"]);
}

#[test]
fn settings_are_completed() {
    let mut line = typed_vim("set r");
    line.complete(1);
    assert_eq!(line.input, "set rnu");
}

#[test]
fn history_only_shows_what_begins_the_same() {
    let history = ["w", "%s/a/b/", "e x", "%s/c/d/"].map(String::from);
    let mut line = typed_vim("%s");
    let mut recall = |older| {
        line.recall(&history, older);
        line.input.clone()
    };
    assert_eq!(recall(true), "%s/c/d/");
    assert_eq!(recall(true), "%s/a/b/");
    assert_eq!(recall(true), "%s/a/b/");
    assert_eq!(recall(false), "%s/c/d/");
    assert_eq!(recall(false), "%s");
    assert_eq!(recall(false), "%s");
}

#[test]
fn the_caret_moves_inside_the_line() {
    let mut line = typed_vim("s/旧/new/");
    line.move_to_start();
    line.insert('%');
    assert_eq!(line.input, "%s/旧/new/");
    line.move_right();
    line.move_right();
    assert!(line.delete_forward());
    assert_eq!(line.input, "%s//new/");
    assert!(line.delete_to_start());
    assert_eq!((line.input.as_str(), line.cursor), ("/new/", 0));
}
