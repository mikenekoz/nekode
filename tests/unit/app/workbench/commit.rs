use crate::app::workbench::tests::{create_test_runtime, drive_until, render_once, screen};
use crate::app::{EventResult, Workbench};
use crate::core::event::{InputEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::core::Command;
use crate::kernel::notes::{NoteAction, Side};
use crate::kernel::services::adapters::AppMessage;
use crate::kernel::{Action as KernelAction, EditorAction};
use crate::test_support::TestRepo;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_secs(20);

/// 一个窗口，和送给它的消息。
struct Window(Workbench, Receiver<AppMessage>);

impl Window {
    fn wait(&mut self, done: impl FnMut(&Workbench) -> bool) {
        drive_until(&mut self.0, &self.1, LONG, done);
    }

    fn press(&mut self, code: KeyCode, modifiers: KeyModifiers) -> EventResult {
        self.0.handle_input(&InputEvent::Key(KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
        }))
    }

    fn key(&mut self, ch: char) -> EventResult {
        self.press(KeyCode::Char(ch), KeyModifiers::NONE)
    }

    fn screen(&mut self) -> Vec<String> {
        screen(&mut self.0, 160, 40)
    }

    fn shows(&mut self, text: &str) -> bool {
        self.screen().iter().any(|row| row.contains(text))
    }

    /// 换到准备好的提交。
    fn enter(&mut self) -> Window {
        self.wait(|w| w.commit.opened.is_some());
        assert_eq!(self.0.take_exit(), Some(EventResult::ViewCommit));
        let (runtime, messages) = create_test_runtime();
        let mut window = Window(self.0.open_commit(runtime).unwrap(), messages);
        assert_eq!(self.0.take_exit(), None);
        render_once(&mut window.0, 160, 40);
        window
    }

    fn review(&mut self, name: &str) -> Window {
        self.0.review_commit(name.to_string(), None);
        let mut window = self.enter();
        window.wait(|w| w.review.is_loaded && w.commit.has_code());
        window
    }

    fn text(&self) -> String {
        self.0.active_editor_tab().unwrap().buffer.text()
    }

    fn notice(&self) -> String {
        let notice = self.0.state().ui.notice.as_ref();
        notice.map_or(String::new(), |notice| notice.text.clone())
    }

    fn write_note(&mut self, text: &str) {
        self.press(KeyCode::F(4), KeyModifiers::NONE);
        self.0
            .dispatch_kernel(KernelAction::Note(NoteAction::Input(text.to_string())));
        self.0.dispatch_kernel(KernelAction::Note(NoteAction::Save));
    }

    /// 去批注列表里的第 `index` 条。
    fn visit_note(&mut self, index: usize) {
        self.0.run_command(Command::ShowNotes);
        for _ in 0..index {
            self.0.run_command(Command::SearchResultsMoveDown);
        }
        self.0.run_command(Command::SearchResultsOpenSelected);
    }
}

/// `a.txt` 和 `other.txt` 各有一次提交，工作区里又往前走了。
fn repo() -> (TestRepo, Window) {
    let mut test = TestRepo::with_files(&[("a.txt", "one\ntwo\n"), ("other.txt", "then\n")]);
    test.use_own_cache();
    test.write("a.txt", "one\nTWO\n");
    test.git(&["commit", "-qam", "Shout two\n\nBecause it matters."]);
    test.write("a.txt", "zero\none\nTWO\n");
    test.write("other.txt", "now\n");
    test.git(&["commit", "-qam", "later"]);
    let (runtime, messages) = create_test_runtime();
    let workbench = Workbench::new(&test.root, runtime).unwrap();
    (test, Window(workbench, messages))
}

#[test]
fn a_commit_opens_next_to_the_code_of_its_time() {
    let (test, mut window) = repo();
    let input = "review HEAD~1".to_string();
    window.0.run_command(Command::OpenCommandLine);
    for ch in input.chars() {
        window.key(ch);
    }
    window.press(KeyCode::Enter, KeyModifiers::NONE);
    let mut commit = window.enter();
    commit.wait(|w| w.review.is_loaded && w.commit.has_code());
    let short = test.ask_git(&["rev-parse", "--short", "HEAD~1"]);

    let rows = commit.screen();
    assert!(rows[0].contains(&short) && rows[0].contains("Shout two"));
    assert!(rows[0].contains("1 file"), "{}", rows[0]);
    assert!(rows[1].contains("▸ t ·") && rows[1].contains("1 more line"));
    assert!(rows[39].contains(&format!("@{short} read-only")));
    assert!(commit.shows("- two") && commit.shows("+ TWO"));
    assert!(!commit.shows("Revert"));
    assert!(!commit.shows("Because it matters."));
    commit.key('m');
    assert!(commit.shows("Because it matters."));
    commit.key('m');

    // 整个文件也是那时候的，而且标着这次改了哪里。
    commit.press(KeyCode::Enter, KeyModifiers::NONE);
    commit.wait(|w| {
        w.active_editor_tab()
            .is_some_and(|tab| tab.changes().is_some())
    });
    assert!(!commit.0.review.is_open);
    assert_eq!(commit.text(), "one\nTWO\n");
    let tab = commit.0.active_editor_tab().unwrap();
    assert_eq!(tab.buffer.cursor().0, 1);
    assert!(tab.hunk_at(1).is_some());
    let other = commit.0.state().workspace_root.join("other.txt");
    commit.0.open_file(other);
    commit.wait(|w| {
        w.active_editor_tab()
            .is_some_and(|tab| tab.title == "other.txt")
    });
    assert_eq!(commit.text(), "then\n");

    commit.0.run_command(Command::ReviewChanges);
    assert!(commit.0.review.is_open && commit.0.review.is_loaded);
    let left = commit.press(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(left, EventResult::LeaveCommit);
    window.0.return_from(commit.0);
    assert_eq!(window.0.take_exit(), None);
    assert_eq!(test.read("a.txt"), "zero\none\nTWO\n");
}

#[test]
fn a_wrong_name_is_explained_and_nothing_opens() {
    let (_test, mut window) = repo();
    window.0.review_commit("nope".to_string(), None);
    assert!(window.shows("Opening nope…"));
    window.wait(|w| w.state().ui.notice.is_some());
    assert!(!window.shows("Opening nope…"));
    assert_eq!(window.notice(), "No such commit: nope");
    assert_eq!(window.0.take_exit(), None);
}

#[test]
fn only_the_commit_asked_for_last_opens() {
    let (test, mut window) = repo();
    for name in ["HEAD~2", "nope", "HEAD"] {
        window.0.review_commit(name.to_string(), None);
    }
    let commit = window.enter();
    let head = test.ask_git(&["rev-parse", "HEAD"]);
    assert_eq!(commit.0.state().viewing.as_ref().unwrap().commit.hash, head);
}

#[test]
fn nothing_in_a_commit_can_be_changed() {
    let (_test, mut window) = repo();
    let mut commit = window.review("HEAD~1");
    let root = commit.0.state().workspace_root.clone();
    commit.key('r');
    assert!(commit.notice().starts_with("Read-only"));
    commit.press(KeyCode::Enter, KeyModifiers::NONE);
    commit.wait(|w| w.active_editor_tab().is_some());

    let names = "insertNewline insertTab outdent toggleComment moveLineUp moveLineDown \
        duplicateLineUp duplicateLineDown deleteBackward deleteForward deleteLine \
        deleteToLineEnd deleteSelection save undo redo cut paste revertChange explorerNewFile \
        explorerNewFolder explorerRename explorerDelete explorerCut explorerPaste lspFormat \
        lspFormatSelection lspRename lspCodeAction lspCompletion editorSearchBarReplaceAll";
    for name in names.split_whitespace() {
        commit
            .0
            .dispatch_kernel(KernelAction::ShowNotice(String::new()));
        commit.0.run_command(Command::SelectLine);
        commit.0.run_command(Command::from_name(name));
        assert!(commit.notice().starts_with("Read-only"), "{name}");
        assert!(!commit.0.state().ui.input_dialog.visible, "{name}");
    }
    commit
        .0
        .handle_input(&InputEvent::Paste("pasted".to_string()));
    commit.key('x');
    for line in ["%s/one/1/", "d", "w", "w copy.txt", "sort", "g/one/d", "m0"] {
        commit.0.run_command(Command::OpenCommandLine);
        for ch in line.chars() {
            commit.key(ch);
        }
        commit.press(KeyCode::Enter, KeyModifiers::NONE);
        assert!(commit.notice().starts_with("Read-only"), "{line}");
    }
    // 绕过命令、直接要写盘的也写不进去。
    let (from, to) = (root.join("a.txt"), root.join("b.txt"));
    commit
        .0
        .dispatch_kernel(KernelAction::ExplorerMovePath { from, to });

    std::thread::sleep(Duration::from_millis(100));
    commit.0.tick();
    assert_eq!(commit.text(), "one\nTWO\n");
    assert!(!commit.0.active_editor_tab().unwrap().dirty);
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\nTWO\n"
    );
    assert!(!root.join("b.txt").exists() && !root.join("copy.txt").exists());
}

#[test]
fn vim_can_move_and_copy_but_not_edit_in_a_commit() {
    let (_test, mut window) = repo();
    let mut commit = window.review("HEAD~1");
    let mut config = commit.0.state().editor.config.clone();
    config.vim_mode = true;
    commit
        .0
        .dispatch_kernel(KernelAction::EditorConfigUpdated { config });
    commit.press(KeyCode::Enter, KeyModifiers::NONE);
    commit.wait(|w| w.active_editor_tab().is_some());
    for keys in ["ix", "ox", "ccx", "dd", "x", "rz", "J", "~", "p", ">>", "."] {
        commit
            .0
            .dispatch_kernel(KernelAction::ShowNotice(String::new()));
        for ch in keys.chars() {
            commit.key(ch);
        }
        assert!(commit.notice().starts_with("Read-only"), "{keys}");
        commit.press(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(commit.text(), "one\nTWO\n", "{keys}");
    }
    commit
        .0
        .dispatch_kernel(KernelAction::ShowNotice(String::new()));
    for ch in "ggyyj".chars() {
        commit.key(ch);
    }
    assert_eq!(commit.notice(), "");
    assert_eq!(commit.0.active_editor_tab().unwrap().buffer.cursor().0, 1);
}

#[test]
fn notes_follow_between_windows_and_lead_back() {
    let (test, mut window) = repo();
    let file = test.root.join("other.txt");
    window.0.open_file(file.clone());
    window.wait(|w| w.active_editor_tab().is_some());
    window.write_note("now");

    let mut commit = window.review("HEAD~1");
    let short = commit
        .0
        .state()
        .viewing
        .as_ref()
        .unwrap()
        .commit
        .short
        .clone();
    commit.write_note("then");
    let notes = commit.0.state().notes.all();
    assert_eq!(notes.len(), 2);
    let cited = notes[1].places[0].commit.as_ref().unwrap();
    assert_eq!((&cited.short, cited.file.as_str()), (&short, "a.txt"));
    commit.0.run_command(Command::ShowNotes);
    assert!(commit.shows(&format!("a.txt:2 @{short}")));
    assert!(commit.shows("other.txt:1") && !commit.shows("/other.txt:1"));

    // 工作区里的批注要回到原来的窗口去看。
    commit.visit_note(0);
    assert_eq!(commit.0.take_exit(), Some(EventResult::LeaveCommit));
    window.0.return_from(commit.0);
    window.wait(|w| w.state().notes.all().len() == 2);
    let tab = window.0.active_editor_tab().unwrap();
    assert_eq!(tab.path.as_ref(), Some(&file));
    assert_eq!(tab.note_marks.len(), 1);

    // 提交里的又回到那次提交，标记还在。
    window.visit_note(1);
    let mut commit = window.enter();
    commit.wait(|w| w.active_editor_tab().is_some());
    assert_eq!(commit.text(), "one\nTWO\n");
    assert!(!commit.0.review.is_open);
    let tab = commit.0.active_editor_tab().unwrap();
    assert_eq!(tab.note_marks.len(), 1);
    assert_eq!(tab.buffer.cursor().0, 1);
}

#[test]
fn a_note_about_removed_code_opens_the_changes_of_its_commit() {
    let (_test, mut window) = repo();
    let mut commit = window.review("HEAD~1");
    commit.key('v');
    commit.key('h');
    commit.write_note("why?");
    let place = commit.0.state().notes.all()[0].places[0].clone();
    assert_eq!((place.side, place.rows.start), (Side::Before, 1));
    window.0.return_from(commit.0);

    window.visit_note(0);
    let mut commit = window.enter();
    commit.wait(|w| w.review.is_loaded && w.review.look_for.is_none());
    assert!(commit.0.review.is_open);
    assert_eq!(commit.0.review.current, Some((0, 0)));
}

#[test]
fn unsaved_work_waits_behind_the_commit() {
    let (test, mut window) = repo();
    let file: PathBuf = test.root.join("a.txt");
    window.0.open_file(file.clone());
    window.wait(|w| w.active_editor_tab().is_some());
    window.0.run_command(Command::InsertChar('!'));
    window.write_note("mine");
    let mut commit = window.review("HEAD~1");
    assert!(commit.0.commit.unsaved_behind.contains(&file));
    commit.0.run_command(Command::ShowNotes);
    let place = &commit.0.state().notes.all()[0].places[0];
    assert!(!place.is_changed, "the text on disk is not the latest");

    // 从一次提交换到另一次，也还记得。
    let next = commit.review("HEAD");
    assert!(next.0.commit.unsaved_behind.contains(&file));
    commit = next;
    // 重新载入时还是这次提交，不会变成可以改的普通窗口。
    commit.0.run_command(Command::HardReload);
    commit = commit.enter();

    commit.0.dispatch_editor(EditorAction::EndSelectionGesture);
    window.0.return_from(commit.0);
    let tab = window.0.active_editor_tab().unwrap();
    assert!(tab.dirty && tab.buffer.text().starts_with('!'));
}

#[test]
fn a_note_never_moves_with_later_edits_when_it_cites_a_commit() {
    let (test, mut window) = repo();
    let mut commit = window.review("HEAD~1");
    commit.write_note("then");
    window.0.return_from(commit.0);
    test.write("a.txt", "all\nnew\n");
    window.0.run_command(Command::CopyNotes);
    assert_eq!(window.notice(), "Copied 1 note");
    let place = &window.0.state().notes.all()[0].places[0];
    assert!(!place.is_changed);
    assert_eq!(place.lines, ["TWO"]);
    let notes = &window.0.state().notes;
    let text =
        crate::kernel::notes::summary(notes.all(), |place| window.0.state().place_label(place));
    let short = &place.commit.as_ref().unwrap().short;
    assert!(text.contains(&format!("a.txt:2（提交 {short}）")), "{text}");
}

#[test]
fn the_changes_do_not_wait_for_the_code_and_leaving_does_not_either() {
    let (test, _) = repo();
    let clone = test.partial_clone();
    let git = |args: &[&str]| test.git(&[&["-C", ".git/partial"], args].concat());
    // 改动已经下载过了，剩下的要等很久。
    git(&["checkout", "-q", "HEAD~1", "--", "a.txt"]);
    git(&["checkout", "-q", "HEAD~2", "--", "a.txt"]);
    let slow = "sleep 60; git-upload-pack";
    git(&["config", "remote.origin.uploadpack", slow]);

    let (runtime, messages) = create_test_runtime();
    let mut window = Window(Workbench::new(&clone, runtime).unwrap(), messages);
    window.0.review_commit("HEAD~1".to_string(), None);
    let mut commit = window.enter();
    commit.wait(|w| w.review.is_loaded);
    assert!(commit.shows("+ TWO"));
    commit.wait(|w| {
        w.commit
            .why_no_code()
            .is_some_and(|why| why.contains("Downloading"))
    });
    assert!(commit.shows("Downloading code…"));

    commit.0.run_command(Command::OpenFile);
    assert!(commit.notice().starts_with("Not all code is here yet"));
    commit.press(KeyCode::Esc, KeyModifiers::NONE);
    commit.press(KeyCode::Enter, KeyModifiers::NONE);
    commit.wait(|w| w.active_editor_tab().is_some());
    assert_eq!(commit.text(), "one\nTWO\n");
    assert!(!commit.0.commit.has_code());
    assert!(commit.shows("Not here yet") && !commit.shows("Empty folder"));

    let left = Instant::now();
    window.0.return_from(commit.0);
    // 还在准备打开的时候直接退出，也不用等。
    git(&["config", "remote.origin.url", "ext::sleep 60"]);
    window.0.review_commit("HEAD".to_string(), None);
    drop(window);
    assert!(
        left.elapsed() < Duration::from_secs(5),
        "{:?}",
        left.elapsed()
    );
}
