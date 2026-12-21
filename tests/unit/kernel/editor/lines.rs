use crate::core::Command;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

struct Editor {
    tab: EditorTabState,
    config: EditorConfig,
}

impl Editor {
    fn new(name: &str, text: &str) -> Self {
        let config = EditorConfig::default();
        let path = PathBuf::from(name);
        Self {
            tab: EditorTabState::from_file(TabId::new(1), path, text, &config),
            config,
        }
    }

    fn run(&mut self, command: Command) -> &mut Self {
        let _ = self.tab.apply_command(command, 0, &self.config);
        self
    }

    fn at(&mut self, row: usize, col: usize) -> &mut Self {
        self.tab.buffer.set_cursor(row, col);
        self
    }

    fn select_down(&mut self, rows: usize) -> &mut Self {
        for _ in 0..rows {
            self.run(Command::ExtendSelectionDown);
        }
        self
    }

    fn text(&self) -> String {
        self.tab.buffer.text()
    }

    fn selected(&self) -> String {
        self.tab.buffer.get_selection_text().unwrap_or_default()
    }
}

#[test]
fn tab_indents_the_selected_lines_and_shift_tab_undoes_it() {
    let mut editor = Editor::new("a.rs", "a\n\n  b\nc\n");
    editor.select_down(3).run(Command::InsertTab);
    assert_eq!(editor.text(), "\ta\n\n\t  b\nc\n");
    assert_eq!(editor.selected(), "\ta\n\n\t  b\n");

    editor.run(Command::Outdent);
    assert_eq!(editor.text(), "a\n\n  b\nc\n");
    editor.run(Command::Outdent);
    assert_eq!(editor.text(), "a\n\nb\nc\n");
    editor.run(Command::Undo).run(Command::Undo);
    assert_eq!(editor.text(), "\ta\n\n\t  b\nc\n");
}

#[test]
fn one_indent_level_is_two_tabs_in_c() {
    let mut editor = Editor::new("a.c", "\t\ta\n");
    editor.at(0, 3).run(Command::Outdent);
    assert_eq!(editor.text(), "a\n");
    assert_eq!(editor.tab.buffer.cursor(), (0, 1));
}

#[test]
fn comments_line_up_with_the_shallowest_line() {
    let source = "\tif x {\n\n\t\ty();\n\t}\n";
    let mut editor = Editor::new("a.rs", source);
    editor.select_down(4).run(Command::ToggleComment);
    assert_eq!(editor.text(), "\t// if x {\n\n\t// \ty();\n\t// }\n");
    editor.run(Command::ToggleComment);
    assert_eq!(editor.text(), source);
}

#[test]
fn a_partly_commented_block_is_commented_again() {
    let mut editor = Editor::new("a.py", "# a\nb\n");
    editor.select_down(2).run(Command::ToggleComment);
    assert_eq!(editor.text(), "# # a\n# b\n");
}

#[test]
fn comments_with_an_end_marker_wrap_each_line() {
    let mut editor = Editor::new("a.html", "  <p>中</p>\n");
    editor.at(0, 4).run(Command::ToggleComment);
    assert_eq!(editor.text(), "  <!-- <p>中</p> -->\n");
    assert_eq!(editor.tab.buffer.cursor(), (0, 9));
    editor.run(Command::ToggleComment);
    assert_eq!(editor.text(), "  <p>中</p>\n");
    assert_eq!(editor.tab.buffer.cursor(), (0, 4));
}

#[test]
fn a_comment_can_be_started_on_an_empty_line() {
    let mut editor = Editor::new("a.rs", "\n");
    editor.run(Command::ToggleComment);
    assert_eq!(editor.text(), "// \n");
    assert_eq!(editor.tab.buffer.cursor(), (0, 3));
}

#[test]
fn moving_lines_keeps_the_selection_and_stops_at_the_edges() {
    let mut editor = Editor::new("a.txt", "one\ntwo\nthree\nfour");
    editor.at(1, 0).select_down(2);
    editor.run(Command::MoveLineDown);
    assert_eq!(editor.text(), "one\nfour\ntwo\nthree");
    assert_eq!(editor.selected(), "two\nthree");

    editor.run(Command::MoveLineDown);
    assert_eq!(editor.text(), "one\nfour\ntwo\nthree");
    editor.run(Command::MoveLineUp).run(Command::MoveLineUp);
    assert_eq!(editor.text(), "two\nthree\none\nfour");
    editor.run(Command::MoveLineUp);
    assert_eq!(editor.text(), "two\nthree\none\nfour");
}

#[test]
fn line_endings_stay_where_they_are_when_lines_move() {
    let mut editor = Editor::new("a.txt", "one\r\ntwo\nthree");
    editor.at(2, 1).run(Command::MoveLineUp);
    assert_eq!(editor.text(), "one\r\nthree\ntwo");
    editor.run(Command::MoveLineUp);
    assert_eq!(editor.text(), "three\r\none\ntwo");
}

#[test]
fn every_cursor_moves_its_own_line() {
    let mut editor = Editor::new("a.txt", "a\nb\nc\nd\ne\n");
    editor.at(1, 0).run(Command::AddCursorBelow);
    editor.run(Command::AddCursorBelow);
    editor.tab.secondary_cursors.retain(|c| c.pos.0 != 2);
    editor.run(Command::MoveLineUp);
    assert_eq!(editor.text(), "b\na\nd\nc\ne\n");
    assert_eq!(editor.tab.buffer.cursor(), (2, 0));
    assert_eq!(editor.tab.secondary_cursors[0].pos, (0, 0));
}

#[test]
fn duplicating_leaves_the_cursor_in_the_chosen_copy() {
    let mut editor = Editor::new("a.txt", "one\ntwo");
    editor.at(1, 2).run(Command::DuplicateLineDown);
    assert_eq!(editor.text(), "one\ntwo\ntwo");
    assert_eq!(editor.tab.buffer.cursor(), (2, 2));
    editor.at(0, 1).run(Command::DuplicateLineUp);
    assert_eq!(editor.text(), "one\none\ntwo\ntwo");
    assert_eq!(editor.tab.buffer.cursor(), (0, 1));
}
