use super::super::super::tests::{create_test_runtime, drive_until};
use super::*;
use crate::core::event::KeyEventKind;
use crate::kernel::services::adapters::AppMessage;
use crate::kernel::services::ports::EditorConfig;
use crate::ui::backend::test::TestBackend;
use crate::ui::core::geom::Rect;
use std::sync::mpsc::Receiver;
use tempfile::{tempdir, TempDir};

struct Screen {
    dir: TempDir,
    workbench: Workbench,
    messages: Receiver<AppMessage>,
}

fn set_vim_mode(workbench: &mut Workbench, vim_mode: bool) {
    let config = EditorConfig {
        vim_mode,
        ..EditorConfig::default()
    };
    workbench.dispatch_kernel(KernelAction::EditorConfigUpdated { config });
}

/// 打开一个文件，vim 模式。
fn open(name: &str, text: &str) -> Screen {
    let dir = tempdir().unwrap();
    let (runtime, messages) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    set_vim_mode(&mut workbench, true);
    let path = workbench.store.state().workspace_root.join(name);
    std::fs::write(&path, text).unwrap();
    workbench.dispatch_editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: text.to_string(),
    });
    workbench.dispatch_kernel(KernelAction::RunCommand(Command::FocusEditor));
    Screen {
        dir,
        workbench,
        messages,
    }
}

impl Screen {
    fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> &mut Self {
        self.workbench.handle_key_event(&KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
        });
        self
    }

    fn ctrl(&mut self, ch: char) -> &mut Self {
        self.key(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    /// `␛` 是 Esc，`⏎` 是回车。
    fn press(&mut self, keys: &str) -> &mut Self {
        for ch in keys.chars() {
            let code = match ch {
                '␛' => KeyCode::Esc,
                '⏎' => KeyCode::Enter,
                ch => KeyCode::Char(ch),
            };
            self.key(code, KeyModifiers::NONE);
        }
        self
    }

    fn text(&self) -> String {
        self.workbench
            .store
            .state()
            .active_tab()
            .unwrap()
            .buffer
            .text()
    }

    fn cursor(&self) -> (usize, usize) {
        self.workbench
            .store
            .state()
            .active_tab()
            .unwrap()
            .buffer
            .cursor()
    }

    fn mode(&self) -> Option<VimMode> {
        self.workbench.vim_mode()
    }

    /// 屏幕上的光标在哪一列。
    fn caret_x(&mut self) -> u16 {
        let mut backend = TestBackend::new(80, 24);
        self.workbench.render(&mut backend, Rect::new(0, 0, 80, 24));
        backend.cursor().expect("a caret").x
    }
}

#[test]
fn letters_are_commands_until_i_is_pressed() {
    let mut screen = open("a.txt", "one two\n");
    assert_eq!(screen.mode(), Some(VimMode::Normal));
    screen.press("xw");
    assert_eq!(
        (screen.text().as_str(), screen.cursor()),
        ("ne two\n", (0, 3))
    );
    screen.press("iab␛");
    assert_eq!(
        (screen.text().as_str(), screen.mode()),
        ("ne abtwo\n", Some(VimMode::Normal))
    );
}

#[test]
fn the_usual_shortcuts_work_in_every_mode() {
    let mut screen = open("a.txt", "one\none\none\n");
    // `Ctrl+D` 照旧选中下一个相同的词。
    screen.ctrl('d').ctrl('d');
    let carets = screen
        .workbench
        .store
        .state()
        .active_tab()
        .unwrap()
        .cursor_ranges()
        .count();
    assert_eq!(carets, 2);
    screen.press("cx␛␛");
    assert_eq!(screen.text(), "x\nx\none\n");
    screen.press("u");
    assert_eq!(screen.text(), "one\none\none\n");
    screen.press("ggiab").ctrl('s');
    assert_eq!(screen.mode(), Some(VimMode::Insert));
    let path = screen.dir.path().join("a.txt");
    drive_until(
        &mut screen.workbench,
        &screen.messages,
        Duration::from_secs(5),
        |_| std::fs::read_to_string(&path).unwrap().starts_with("ab"),
    );
}

#[test]
fn escape_glued_to_the_next_key_is_still_escape() {
    let mut screen = open("a.txt", "one\n");
    screen
        .press("ix")
        .key(KeyCode::Char('A'), KeyModifiers::ALT);
    assert_eq!(
        (screen.cursor(), screen.mode()),
        ((0, 4), Some(VimMode::Insert))
    );
    screen
        .key(KeyCode::Char(':'), KeyModifiers::ALT)
        .press("2,");
    assert_eq!(screen.workbench.store.state().ui.command_line.input, "2,");
}

#[test]
fn a_file_can_be_saved_from_the_command_line() {
    let mut screen = open("a.txt", "one\n");
    screen.press("Atwo␛:w⏎");
    let path = screen.dir.path().join("a.txt");
    drive_until(
        &mut screen.workbench,
        &screen.messages,
        Duration::from_secs(5),
        |_| std::fs::read_to_string(&path).unwrap() == "onetwo\n",
    );
    screen.press(":w b.txt⏎");
    let path = screen.dir.path().join("b.txt");
    drive_until(
        &mut screen.workbench,
        &screen.messages,
        Duration::from_secs(5),
        |_| path.exists(),
    );
    // 换了个名字存，打开的还是原来那个。
    let tab = screen.workbench.store.state().active_tab().unwrap();
    assert_eq!(tab.title, "a.txt");
}

#[test]
fn the_caret_sits_on_the_last_selected_letter() {
    let mut screen = open("a.txt", "abcdef\n");
    let start = screen.caret_x();
    screen.press("vll");
    assert_eq!(screen.caret_x(), start + 2);
    screen.press("$");
    assert_eq!(screen.caret_x(), start + 6);
    screen.press("hd");
    assert_eq!((screen.text().as_str(), screen.caret_x()), ("\n", start));
    // 反着选，光标在开头。
    screen.press("iabc␛vh");
    assert_eq!(screen.caret_x(), start + 1);
}

#[test]
fn recorded_keys_can_be_played_again() {
    let mut screen = open("a.txt", "a\nb\nc\nd\n");
    screen.press("qqA;␛jq");
    assert_eq!(screen.text(), "a;\nb\nc\nd\n");
    screen.press("2@q");
    assert_eq!(screen.text(), "a;\nb;\nc;\nd\n");
    screen.press("@@");
    assert_eq!(screen.text(), "a;\nb;\nc;\nd;\n");
}

#[test]
fn a_macro_stops_where_it_fails() {
    let mut screen = open("a.txt", "x x x x\n");
    screen.press("qafxrywq");
    screen.press("0100@a");
    assert_eq!(
        (screen.text().as_str(), screen.cursor()),
        ("x y y x\n", (0, 6))
    );
}

#[test]
fn a_macro_can_run_the_command_line() {
    let mut screen = open("a.txt", "a\na\na\n");
    screen.press("qa:s/a/b/⏎jq2@a");
    assert_eq!(screen.text(), "b\nb\nb\n");
}

#[test]
fn a_new_tab_starts_in_normal_mode() {
    let mut screen = open("a.txt", "a\n");
    screen.press("ib");
    let path = screen.dir.path().join("b.txt");
    screen.workbench.dispatch_editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "b\n".to_string(),
    });
    assert_eq!(screen.mode(), Some(VimMode::Normal));
    screen
        .press("i")
        .key(KeyCode::Tab, KeyModifiers::CONTROL | KeyModifiers::SHIFT);
    let active = screen.workbench.store.state().active_tab().unwrap();
    assert_eq!(
        (active.title.as_str(), screen.mode()),
        ("a.txt", Some(VimMode::Normal))
    );
}

#[test]
fn pasted_text_goes_after_the_letter_under_the_caret() {
    let mut screen = open("a.txt", "ab\n");
    screen.workbench.handle_paste("X");
    assert_eq!(screen.text(), "aXb\n");
    screen.press("i");
    screen.workbench.handle_paste("Y");
    assert!(screen.text().contains('Y') && screen.mode() == Some(VimMode::Insert));
}

#[test]
fn nothing_changes_when_vim_mode_is_off() {
    let mut screen = open("a.txt", "a\n");
    set_vim_mode(&mut screen.workbench, false);
    screen.press("dd:␛");
    assert_eq!((screen.text().as_str(), screen.mode()), ("dd:a\n", None));
}
