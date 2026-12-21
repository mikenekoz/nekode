use super::*;

fn typed(input: &str) -> CommandLineState {
    let mut line = CommandLineState::open();
    input.chars().for_each(|ch| line.insert(ch));
    line
}

fn first(input: &str) -> Command {
    typed(input).matches[0].command.clone()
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
    assert_eq!(line.selected, line.matches.len() - 1);
    assert!(line.move_selection(1));
    assert_eq!(line.selected, 0);
    line.move_selection(2);
    line.insert('h');
    assert_eq!(line.selected, 0);
}
