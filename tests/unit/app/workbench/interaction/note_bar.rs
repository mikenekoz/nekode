use super::super::super::tests::{create_test_runtime, drive_until};
use super::*;
use crate::core::event::{InputEvent, KeyEventKind};
use crate::kernel::notes::{summary, Side};
use crate::kernel::services::adapters::AppMessage;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::{EditorAction, OverlayKind};
use crate::test_support::TestRepo;
use crate::ui::backend::test::TestBackend;
use crate::ui::core::geom::Rect;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

const OLD: &str = "fn a() {\n    check();\n    one();\n}\n";
const NEW: &str = "fn a() {\n    two();\n    one();\n}\n";
const OTHER: &str = "fn b() {\n    check();\n    if ok {}\n}\n";
const LONG: Duration = Duration::from_secs(10);

/// 一个仓库里：`main.rs` 改过一行，`utils.rs` 没改，`new.rs` 是新的，`gone.rs` 删掉了。
struct Screen {
    test: TestRepo,
    workbench: Workbench,
    messages: Receiver<AppMessage>,
    size: (u16, u16),
}

impl Screen {
    fn new(vim_mode: bool, size: (u16, u16)) -> Self {
        let committed = [
            ("src/main.rs", OLD),
            ("src/utils.rs", OTHER),
            ("gone.rs", "fn gone() {}\n"),
        ];
        let test = TestRepo::with_files(&committed);
        test.write("src/main.rs", NEW);
        test.write("new.rs", "fn new() {}\n// end\n");
        std::fs::remove_file(test.root.join("gone.rs")).unwrap();
        let (runtime, messages) = create_test_runtime();
        let mut workbench = Workbench::new(&test.root, runtime).unwrap();
        let config = EditorConfig {
            vim_mode,
            ..EditorConfig::default()
        };
        workbench.dispatch_kernel(KernelAction::EditorConfigUpdated { config });
        let mut screen = Self {
            test,
            workbench,
            messages,
            size,
        };
        screen.wait(|w| w.git.repo().is_some());
        screen.rows();
        screen
    }

    fn wait(&mut self, done: impl FnMut(&Workbench) -> bool) {
        drive_until(&mut self.workbench, &self.messages, LONG, done);
    }

    fn review(&mut self) -> &mut Self {
        self.workbench.run_command(Command::ReviewChanges);
        self.wait(|w| w.review.is_loaded);
        self.rows();
        self
    }

    fn open(&mut self, name: &str) -> &mut Self {
        let path = self.test.root.join(name);
        self.workbench.open_file(path.clone());
        self.wait(|w| {
            let tab = w.active_editor_tab();
            tab.is_some_and(|tab| tab.path.as_ref() == Some(&path))
        });
        self.rows();
        self
    }

    fn rows(&mut self) -> Vec<String> {
        let (w, h) = self.size;
        let mut backend = TestBackend::new(w, h);
        self.workbench.render(&mut backend, Rect::new(0, 0, w, h));
        let _ = self.workbench.flush_post_render_sync();
        let cell = |x, y| backend.buffer().cell(x, y).map(|cell| cell.symbol.clone());
        let row = |y| (0..w).filter_map(|x| cell(x, y)).collect();
        (0..h).map(row).collect()
    }

    /// `text` 第一次出现在第几列、第几行；`from` 列之前的不算。
    fn find(&mut self, text: &str, from: u16) -> (u16, u16) {
        let rows = self.rows();
        let find = |(y, row): (usize, &String)| {
            let skipped: usize = row.chars().take(from.into()).map(char::len_utf8).sum();
            let at = row[skipped..].find(text)? + skipped;
            Some((row[..at].chars().count() as u16, y as u16))
        };
        let found = rows.iter().enumerate().find_map(find);
        found.unwrap_or_else(|| panic!("no {text:?} in\n{}", rows.join("\n")))
    }

    fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> &mut Self {
        let _ = self.workbench.handle_input(&InputEvent::Key(KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
        }));
        self.rows();
        self
    }

    fn press(&mut self, code: KeyCode) -> &mut Self {
        self.key(code, KeyModifiers::NONE)
    }

    fn add(&mut self) -> &mut Self {
        self.press(KeyCode::F(4))
    }

    fn type_text(&mut self, text: &str) -> &mut Self {
        for ch in text.chars() {
            self.press(KeyCode::Char(ch));
        }
        self
    }

    fn mouse(&mut self, kind: MouseEventKind, (column, row): (u16, u16)) -> &mut Self {
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let _ = self.workbench.handle_input(&InputEvent::Mouse(event));
        self.rows();
        self
    }

    fn drag(&mut self, from: (u16, u16), to: (u16, u16)) -> &mut Self {
        self.mouse(MouseEventKind::Down(MouseButton::Left), from)
            .mouse(MouseEventKind::Drag(MouseButton::Left), to)
            .mouse(MouseEventKind::Up(MouseButton::Left), to)
    }

    fn click(&mut self, at: (u16, u16)) -> &mut Self {
        self.mouse(MouseEventKind::Down(MouseButton::Left), at)
            .mouse(MouseEventKind::Up(MouseButton::Left), at)
    }

    /// 每条批注的意见和位置，位置写成 `文件 改动前/现在 行号`。
    fn notes(&self) -> Vec<(String, Vec<String>)> {
        let state = self.workbench.store.state();
        let notes = state.notes.all().iter().map(|note| {
            let places = note.places.iter().map(|place| {
                let side = match place.side {
                    Side::Before => "before",
                    Side::Now => "now",
                };
                let (first, last) = (place.rows.start + 1, place.rows.end);
                let changed = if place.is_changed { " changed" } else { "" };
                let file = state.relative_label(&place.path);
                format!("{file} {side} {first}-{last}{changed}")
            });
            (note.text.clone(), places.collect())
        });
        notes.collect()
    }

    fn places(&self) -> Vec<String> {
        self.notes()
            .into_iter()
            .flat_map(|(_, places)| places)
            .collect()
    }

    fn summary(&self) -> String {
        let state = self.workbench.store.state();
        summary(state.notes.all(), |path: &Path| state.relative_label(path))
    }

    fn active_text(&self) -> String {
        self.workbench.active_editor_tab().unwrap().buffer.text()
    }
}

#[test]
fn old_code_from_the_review_and_code_from_another_file_go_into_one_note() {
    let mut screen = Screen::new(false, (160, 40));
    screen.review();
    // 左边是改动前的。
    let (x, y) = screen.find("fn a()", 0);
    screen.drag((x, y), (x, y + 1)).add();
    assert_eq!(screen.places(), ["src/main.rs before 1-2"]);
    assert!(screen.workbench.review.is_open);

    // 批注栏开着，用 Ctrl+P 去别的文件再加一处。
    screen.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
    screen.wait(|w| !w.store.state().file_finder.scanning);
    screen.type_text("utils").press(KeyCode::Enter);
    screen.wait(|w| w.active_editor_tab().is_some());
    screen.rows();
    assert!(!screen.workbench.review.is_open && !screen.workbench.is_writing_note());
    screen.press(KeyCode::Down).add();
    screen.find("Note · 2 cites", 0);
    screen.type_text("照着补回来").press(KeyCode::Enter);
    let places = ["src/main.rs before 1-2", "src/utils.rs now 2-2"];
    let expected = ("照着补回来".to_string(), places.map(String::from).to_vec());
    assert_eq!(screen.notes(), [expected]);
    assert!(screen.workbench.frame_layout.note_bar.is_none());

    let expected = "1. 照着补回来

[1] src/main.rs:1-2（改动前）
```rust
fn a() {
    check();
```
[2] src/utils.rs:2
```rust
    check();
```
";
    assert_eq!(screen.summary(), expected);
}

#[test]
fn both_sides_and_the_current_change_can_be_noted() {
    let mut screen = Screen::new(false, (160, 40));
    screen.review();
    // 右边是现在的代码。
    let (x, y) = screen.find("fn a()", 0);
    let right = screen.find("fn a()", x + 1);
    assert_eq!(right.1, y);
    screen.drag((right.0, y + 3), right).add();
    assert_eq!(screen.places(), ["src/main.rs now 1-4"]);
    screen.press(KeyCode::Esc);
    assert!(screen.workbench.review.is_open, "Esc only hides the bar");

    // Note 按钮等同 F4：没有选区时是这处改动。
    screen.workbench.dispatch_note(NoteAction::ClearAll);
    screen.press(KeyCode::Char('d'));
    assert!(screen.notes().is_empty());
    for (text, place) in [
        ("fn gone()", "gone.rs before 1-1"),
        ("fn new()", "new.rs now 1-2"),
        ("two();", "src/main.rs now 2-2"),
    ] {
        let (_, y) = screen.find(text, 0);
        let button = screen.find(" Note ", 0);
        screen.mouse(MouseEventKind::Moved, (100, y));
        let (button, _) = match button.1 == y {
            true => button,
            false => screen.find(" Note ", 0),
        };
        screen.click((button + 1, y));
        assert_eq!(screen.places(), [place], "{text}");
        screen
            .workbench
            .store
            .dispatch(KernelAction::Note(NoteAction::RemovePlace(0)));
        screen.press(KeyCode::Esc);
        assert!(screen.notes().is_empty());
    }
}

#[test]
fn lines_are_selected_with_the_keyboard() {
    let mut screen = Screen::new(false, (160, 40));
    screen.review();
    // 正在看的是最后一处：`src/main.rs` 的第 2 行。
    screen.type_text("nn");
    screen.type_text("vjjk").add();
    assert_eq!(screen.places(), ["src/main.rs now 2-3"]);
    // 换另一头往上，再换到左边。
    screen.click((3, 1));
    assert!(screen.workbench.review.is_selecting() || !screen.workbench.is_writing_note());
    screen.workbench.review.clear_selection();
    screen.type_text("vokh").add();
    assert_eq!(screen.places()[1], "src/main.rs before 1-2");

    screen.press(KeyCode::Esc);
    screen.press(KeyCode::Esc);
    assert!(!screen.workbench.review.is_selecting());
    assert!(
        screen.workbench.review.is_open,
        "Esc cancels the selection first"
    );
    screen.press(KeyCode::Esc);
    assert!(!screen.workbench.review.is_open);
}

#[test]
fn the_stacked_layout_takes_everything_that_is_highlighted() {
    let mut screen = Screen::new(false, (90, 40));
    screen.review();
    assert!(!screen.workbench.review.side_by_side);
    let (x, y) = screen.find("fn a()", 0);
    // 三行：没改的、删掉的、新加的。
    screen.drag((x, y), (x, y + 2)).add();
    let places = ["src/main.rs before 2-2", "src/main.rs now 1-2"];
    assert_eq!(screen.places(), places);
    assert_eq!(screen.notes()[0].0, "");
}

#[test]
fn a_selection_survives_a_reload() {
    let mut screen = Screen::new(false, (160, 40));
    screen.review().type_text("nnvj");
    let before = screen.workbench.review.selection().unwrap();
    // 前面多出一个改过的文件，这个文件上面也多了一行。
    screen.test.write("another.rs", "x\n");
    screen.test.write("src/main.rs", &format!("//\n{NEW}"));
    screen.workbench.review.refresh_soon();
    screen.wait(|w| w.review.files().count() == 4);
    let after = screen.workbench.review.selection().unwrap();
    assert!(after.first > before.first);
    screen.add();
    assert_eq!(screen.places(), ["src/main.rs now 3-4"]);
}

#[test]
fn vim_letters_are_text_in_the_note_bar() {
    let mut screen = Screen::new(true, (120, 30));
    screen.open("src/utils.rs").add();
    screen.type_text("dd :w x").press(KeyCode::Enter);
    assert_eq!(screen.notes()[0].0, "dd :w x");
    assert_eq!(screen.active_text(), OTHER);
    // 选中代码写完，退回普通模式。
    screen
        .type_text("Vj")
        .add()
        .type_text("x")
        .press(KeyCode::Enter);
    assert_eq!(screen.places()[1], "src/utils.rs now 1-2");
    // 回到代码，字母又是命令了。
    screen.type_text("dd");
    assert_eq!(
        screen.active_text(),
        OTHER.replacen("    check();\n", "", 1)
    );
}

#[test]
fn the_note_bar_takes_pasted_text_even_over_the_review() {
    let mut screen = Screen::new(false, (160, 40));
    screen.review().type_text("nn").add();
    let _ = screen.workbench.handle_paste("第一行\r\n  第二行\n");
    assert_eq!(screen.notes()[0].0, "第一行 第二行");
}

#[test]
fn code_can_be_edited_while_the_bar_is_open() {
    let mut screen = Screen::new(false, (120, 30));
    screen.open("src/utils.rs").add().type_text("x");
    let (x, y) = screen.find("check();", 0);
    screen.click((x, y));
    assert!(!screen.workbench.is_writing_note());
    screen.type_text("re");
    assert!(screen.active_text().contains("recheck();"));
    assert!(screen.workbench.frame_layout.note_bar.is_some());

    // 点批注栏接着写，再点 × 去掉位置。
    let bar = screen.workbench.frame_layout.note_bar.clone().unwrap();
    screen.click((bar.text.x + 5, bar.text.y)).type_text("y");
    assert_eq!(screen.notes()[0].0, "xy");
    let (_, _, remove) = bar.places[0];
    screen.click((remove.right() - 1, remove.y));
    assert!(screen.places().is_empty());
}

#[test]
fn marks_open_their_note_and_follow_the_code() {
    let mut screen = Screen::new(false, (120, 30));
    screen.open("src/main.rs");
    screen.press(KeyCode::Down).add();
    screen.type_text("why").press(KeyCode::Enter);
    let mark = screen.find("◆", 0);
    screen.click(mark);
    assert_eq!(
        screen
            .workbench
            .store
            .state()
            .notes
            .writing()
            .unwrap()
            .0
            .text,
        "why"
    );
    screen.press(KeyCode::Enter);

    // 上面插一行，标记跟着走；改掉这一行就换成空心的。
    screen
        .key(KeyCode::Up, KeyModifiers::NONE)
        .press(KeyCode::Home);
    screen.press(KeyCode::Enter);
    assert_eq!(screen.find("◆", 0).1, mark.1 + 1);
    screen.press(KeyCode::Down).type_text("z");
    assert_eq!(screen.find("◇", 0).1, mark.1 + 1);
    assert_eq!(screen.places(), ["src/main.rs now 3-3 changed"]);

    // 审阅里也看得到，点一下也能打开。
    screen.review();
    let mark = screen.find("◇", 0);
    screen.click(mark);
    assert!(screen.workbench.is_writing_note() && screen.workbench.review.is_open);
}

#[test]
fn a_closed_file_that_changes_on_disk_is_followed() {
    let mut screen = Screen::new(false, (120, 30));
    screen.open("src/utils.rs");
    screen.press(KeyCode::Down).add();
    screen.type_text("x").press(KeyCode::Enter);
    screen.workbench.run_command(Command::CloseTab);
    assert!(screen.workbench.active_editor_tab().is_none());

    screen
        .test
        .write("src/utils.rs", &format!("//\n//\n{OTHER}"));
    screen.workbench.read_noted_files();
    assert_eq!(screen.places(), ["src/utils.rs now 4-4"]);
    std::fs::remove_file(screen.test.root.join("src/utils.rs")).unwrap();
    screen.workbench.read_noted_files();
    assert_eq!(screen.places(), ["src/utils.rs now 1-1 changed"]);
}

#[test]
fn the_list_shows_every_note_and_jumps_to_old_code() {
    let mut screen = Screen::new(false, (160, 40));
    screen.review();
    let (x, y) = screen.find("check();", 0);
    screen.drag((x, y), (x, y)).add();
    screen.type_text("检查呢").press(KeyCode::Enter);
    screen.press(KeyCode::Esc).press(KeyCode::Esc);
    assert!(!screen.workbench.review.is_open);

    screen.key(KeyCode::F(4), KeyModifiers::SHIFT);
    let overlay = screen.workbench.store.state().ui.overlay.active;
    assert_eq!(overlay, Some(OverlayKind::Notes));
    let (_, row) = screen.find("检", 0);
    assert!(screen.rows()[usize::from(row)].contains("src/main.rs:2 (before)"));
    screen.press(KeyCode::Enter);
    assert!(screen.workbench.review.is_open);
    screen.wait(|w| w.review.is_loaded && w.review.look_for.is_none());
    screen.find("check();", 0);
    assert_eq!(screen.workbench.store.state().ui.overlay.active, None);

    // 改动撤回之后，审阅里没有它了。
    screen.press(KeyCode::Esc);
    screen.test.write("src/main.rs", OLD);
    screen.key(KeyCode::F(4), KeyModifiers::SHIFT);
    screen.press(KeyCode::Enter);
    screen.wait(|w| w.review.look_for.is_none());
    let notice = screen.workbench.store.state().ui.notice.as_ref().unwrap();
    assert!(
        notice.text.contains("no uncommitted changes"),
        "{}",
        notice.text
    );
}

#[test]
fn pasted_text_is_not_a_key_in_the_notes_list() {
    let mut screen = Screen::new(false, (100, 30));
    screen
        .open("src/main.rs")
        .add()
        .type_text("第一条")
        .press(KeyCode::Enter);
    screen.workbench.run_command(Command::ShowNotes);
    for text in ["d", "D", "e"] {
        screen.workbench.handle_paste(text);
        assert_eq!(screen.notes().len(), 1, "{text}");
        let overlay = &screen.workbench.store.state().ui.overlay;
        assert!(overlay.is_visible(), "{text}");
        assert!(screen.workbench.store.state().ui.confirm_dialog.is_none());
    }
    screen.type_text("d");
    assert_eq!(screen.notes().len(), 0);
}

#[test]
fn a_tiny_window_still_works() {
    for size in [(30, 10), (12, 6), (4, 3)] {
        let mut screen = Screen::new(false, size);
        screen
            .open("src/utils.rs")
            .add()
            .type_text("照着 [1] 改一下吧");
        screen
            .key(KeyCode::F(4), KeyModifiers::SHIFT)
            .press(KeyCode::Esc);
        screen.review().type_text("nnvj").add();
        screen.press(KeyCode::Esc);
        assert_eq!(screen.notes().len(), 1);
    }
}

#[test]
fn files_opened_from_a_string_work_without_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    let (runtime, _messages) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    let path = workbench.store.state().workspace_root.join("a.py");
    workbench.dispatch_editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "x = 1\n".to_string(),
    });
    workbench.run_command(Command::AddNote);
    workbench.dispatch_note(NoteAction::Input("why".to_string()));
    workbench.dispatch_note(NoteAction::Save);
    let state = workbench.store.state();
    let text = summary(state.notes.all(), |path: &Path| state.relative_label(path));
    assert!(
        text.ends_with("1. why\n\na.py:1\n```python\nx = 1\n```\n"),
        "{text}"
    );
}

#[test]
fn the_bar_does_not_hide_the_code_it_is_about() {
    let mut screen = Screen::new(false, (160, 14));
    // 选到屏幕最后一行，批注栏弹出来之后还看得见。
    let long: String = (0..40).map(|n| format!("// line {n}\n")).collect();
    screen.test.write("new.rs", &long);
    screen.review().type_text("nv");
    screen.type_text(&"j".repeat(12)).add();
    let last = screen.workbench.review.selection().unwrap().last;
    let rows = screen.workbench.review.rows[last];
    let crate::views::ReviewRow::Line {
        new: Some(line), ..
    } = rows
    else {
        panic!("{rows:?}");
    };
    screen.find(&format!("// line {line}"), 0);

    screen.press(KeyCode::Esc);
    screen.open("new.rs");
    screen.workbench.review.close();
    screen.workbench.run_command(Command::FocusEditor);
    for _ in 0..20 {
        screen.press(KeyCode::Down);
    }
    screen.add();
    screen.find("// line 20", 0);
}
