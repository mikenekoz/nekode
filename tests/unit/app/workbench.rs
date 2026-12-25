use super::*;
use crate::core::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crate::core::event::{MouseButton, MouseEvent, MouseEventKind};
use crate::kernel::editor::{ReloadCause, ReloadRequest};
use crate::kernel::{FocusTarget, ListPanel, OverlayKind};
use crate::models::NodeId;
use crate::ui::backend::test::TestBackend;
use crate::ui::core::geom::Rect;
use crate::ui::core::id::IdPath;
use crate::ui::core::tree::NodeKind;
use crate::views::{
    compute_editor_pane_layout, hit_test_search_bar, vertical_scrollbar_metrics, SearchBarHitResult,
};
use std::ffi::{OsStr, OsString};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tempfile::tempdir;

pub(super) fn create_test_runtime() -> (AsyncRuntime, mpsc::Receiver<AppMessage>) {
    let (tx, rx) = mpsc::channel();
    (AsyncRuntime::new(tx, None).unwrap(), rx)
}

fn drain_runtime_messages(workbench: &mut Workbench, rx: &mpsc::Receiver<AppMessage>) -> bool {
    let mut changed = false;
    while let Ok(msg) = rx.try_recv() {
        workbench.handle_message(msg);
        changed = true;
    }
    changed
}

pub(super) fn drive_until(
    workbench: &mut Workbench,
    rx: &mpsc::Receiver<AppMessage>,
    timeout: Duration,
    mut done: impl FnMut(&Workbench) -> bool,
) {
    let start = Instant::now();
    loop {
        drain_runtime_messages(workbench, rx);
        workbench.tick();
        if done(workbench) {
            return;
        }
        if start.elapsed() > timeout {
            panic!("timeout waiting for condition");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn has_notice(workbench: &Workbench, start: &str) -> bool {
    let notice = workbench.store.state().ui.notice.as_ref();
    notice.is_some_and(|notice| notice.text.starts_with(start))
}

pub(super) fn render_once(workbench: &mut Workbench, w: u16, h: u16) {
    let mut backend = TestBackend::new(w, h);
    workbench.render(&mut backend, Rect::new(0, 0, w, h));
    let _ = workbench.flush_post_render_sync();
}

fn mouse(kind: MouseEventKind, x: u16, y: u16) -> InputEvent {
    InputEvent::Mouse(MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    })
}

fn mouse_with_modifiers(
    kind: MouseEventKind,
    x: u16,
    y: u16,
    modifiers: KeyModifiers,
) -> InputEvent {
    InputEvent::Mouse(MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers,
    })
}

fn search_bar_button_pos(workbench: &Workbench, button: SearchBarHitResult) -> Option<(u16, u16)> {
    let state = workbench.store.state();
    let area = workbench.frame_layout.editor_area?;
    let pane = &state.editor.pane;
    let layout = compute_editor_pane_layout(area, pane, &state.editor.config);
    let search = layout.search_area?;
    for col in search.x..search.right() {
        if hit_test_search_bar(&layout, &pane.search_bar, col, search.y) == Some(button) {
            return Some((col, search.y));
        }
    }
    None
}

#[test]
fn test_file_watcher_tracks_workspace_and_syncs_open_files() {
    let dir = tempdir().unwrap();
    let open_path = dir.path().join("open.rs");
    let close_path = dir.path().join("close.rs");
    std::fs::write(&open_path, "fn open() {}\n").expect("write open path");
    std::fs::write(&close_path, "fn close() {}\n").expect("write close path");

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.dispatch_editor(EditorAction::OpenFile {
        path: open_path.clone(),
        content: "fn open() {}\n".to_string(),
    });
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: close_path.clone(),
        content: "fn close() {}\n".to_string(),
    });

    let watcher = workbench.file_watcher.as_ref().expect("file watcher");
    assert!(watcher.is_open(&open_path));
    assert!(watcher.is_open(&close_path));

    let close_tab_id = workbench
        .store
        .state()
        .editor
        .pane
        .tabs
        .iter()
        .find(|tab| tab.path.as_ref() == Some(&close_path))
        .map(|tab| tab.id)
        .expect("close tab id");

    workbench.dispatch_editor(EditorAction::CloseTabs {
        tab_ids: vec![close_tab_id],
    });

    let watcher = workbench.file_watcher.as_ref().expect("file watcher");
    assert!(watcher.is_open(&open_path));
    assert!(!watcher.is_open(&close_path));

    let created_path = dir.path().join("from-watcher.txt");
    std::fs::write(&created_path, "new").expect("write created path");

    drive_until(&mut workbench, &rx, Duration::from_secs(5), |wb| {
        wb.store
            .state()
            .explorer
            .rows
            .iter()
            .any(|row| row.name.as_os_str() == OsStr::new("from-watcher.txt"))
    });
}

#[test]
fn test_toggle_sidebar() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    assert!(workbench.state().ui.sidebar_visible);

    let key_event = KeyEvent {
        code: KeyCode::Char('b'),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
    };
    let result = workbench.handle_input(&InputEvent::Key(key_event));

    assert_eq!(result, EventResult::Consumed);
    assert!(!workbench.state().ui.sidebar_visible);
}

#[test]
fn test_ctrl_j_opens_diagnostics_overlay() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    assert!(!workbench.state().ui.overlay.is_visible());

    let key_event = KeyEvent {
        code: KeyCode::Char('j'),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
    };
    let result = workbench.handle_input(&InputEvent::Key(key_event));

    assert_eq!(result, EventResult::Consumed);
    assert!(workbench.state().ui.overlay.is_visible());
    assert_eq!(workbench.state().ui.focus, FocusTarget::Overlay);
}

#[test]
fn test_problems_overlay_click_uses_problems_scroll_offset() {
    use crate::kernel::{ProblemItem, ProblemRange, ProblemSeverity};

    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    // 注入 8 条诊断（同一文件、行号递增以保证排序后顺序稳定）。
    let path = dir.path().join("diag.rs");
    std::fs::write(&path, "\n".repeat(16)).unwrap();
    let items: Vec<ProblemItem> = (0..8)
        .map(|i| ProblemItem {
            path: path.clone(),
            range: ProblemRange {
                start_line: i,
                start_col: 0,
                end_line: i,
                end_col: 1,
            },
            severity: ProblemSeverity::Error,
            message: format!("diag {i}"),
            source: None,
        })
        .collect();
    workbench.dispatch_kernel(KernelAction::LspDiagnostics {
        path: path.clone(),
        items,
    });
    assert_eq!(workbench.store.state().problems.items().len(), 8);

    // 打开诊断浮层，焦点转到 Overlay。
    workbench.run_command(Command::OpenDiagnostics);
    assert_eq!(workbench.state().ui.focus, FocusTarget::Overlay);

    // 渲染一次以填充 frame_layout.overlay_area。
    render_once(&mut workbench, 80, 24);

    // 定死视口高度让滚动确定（max_scroll = 8 - 3 = 5）。
    workbench.dispatch_kernel(KernelAction::ListSetViewHeight {
        kind: OverlayKind::Problems,
        height: 3,
    });

    // 向下滚动 Problems 列表：scroll(3) → problems.scroll_offset == 3，
    // 而 search 浮层的滚动位置 始终保持 0。
    workbench.run_command(Command::SearchResultsScrollDown);
    assert_eq!(workbench.store.state().problems.list().scroll_offset(), 3);
    assert_eq!(workbench.store.state().search.list.scroll_offset(), 0);

    // 点击可见区第一行（visible_row = 0）。Problems 的列表从 popup.y + 2 起
    // （内层去边框 +1，标题 +1，见 overlay.rs 的 list_top 计算）。
    let popup = workbench
        .frame_layout
        .overlay_area
        .expect("overlay area should be laid out after render");
    let list_top = popup.y + 2;
    let click = mouse(
        MouseEventKind::Down(MouseButton::Left),
        popup.x + 1,
        list_top,
    );
    let result = workbench.handle_input(&click);
    assert_eq!(result, EventResult::Consumed);

    // 修复前：误用 search 偏移 0 → row = 0 + 0 = 0（click_row(0) 因已选中 0 而 no-op），selected 仍为 0。
    // 修复后：用 problems 偏移 3 → row = 0 + 3 = 3，selected 变为 3。
    assert_eq!(
        workbench.store.state().problems.list().selected_index(),
        3,
        "点击滚动后浮层的第一可见行，应选中 problems.scroll_offset 对应的诊断项"
    );
}

#[test]
fn test_command_line_opens_and_runs_command() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    // F1 唤起 `:` 命令行（无模态时不能用字面 `:`）。
    let _ = workbench.handle_input(&InputEvent::Key(KeyEvent {
        code: KeyCode::F(1),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    }));
    assert!(workbench.store.state().ui.command_line.active);
    assert_eq!(workbench.state().ui.focus, FocusTarget::CommandLine);

    // 输入命令名（匹配 "View: Diagnostics"）后回车执行 → 打开诊断浮层。
    for ch in "diagnostics".chars() {
        let _ = workbench.handle_input(&InputEvent::Key(KeyEvent {
            code: KeyCode::Char(ch),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
        }));
    }
    assert_eq!(workbench.store.state().ui.command_line.input, "diagnostics");

    let _ = workbench.handle_input(&InputEvent::Key(KeyEvent {
        code: KeyCode::Enter,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    }));

    assert!(!workbench.store.state().ui.command_line.active);
    assert!(workbench.state().ui.overlay.is_visible());
    assert_eq!(workbench.state().ui.focus, FocusTarget::Overlay);
}

#[test]
fn test_command_line_escape_closes() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let _ = workbench.handle_input(&InputEvent::Key(KeyEvent {
        code: KeyCode::F(1),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    }));
    assert!(workbench.store.state().ui.command_line.active);

    let _ = workbench.handle_input(&InputEvent::Key(KeyEvent {
        code: KeyCode::Esc,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    }));
    assert!(!workbench.store.state().ui.command_line.active);
    assert_eq!(workbench.state().ui.focus, FocusTarget::Editor);
}

#[test]
fn test_drag_tab_renders_ghost_label_near_cursor() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("ghost_drag.rs");
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: path.clone(),
        content: "fn main() {}\n".to_string(),
    });

    render_once(&mut workbench, 120, 40);

    let tab_id = workbench
        .store
        .state()
        .editor
        .pane
        .tabs
        .iter()
        .find(|t| t.path.as_ref() == Some(&path))
        .map(|t| t.id)
        .expect("tab id");

    let tab_node = workbench
        .ui_tree
        .nodes()
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Tab { tab_id: id } if id == tab_id.raw()))
        .expect("tab node");

    let start_x = tab_node.rect.x.saturating_add(1);
    let start_y = tab_node.rect.y;
    let drag_x = 50u16;
    let drag_y = 20u16;

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        start_x,
        start_y,
    ));
    // Drag start threshold is 2.
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        start_x.saturating_add(2),
        start_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        drag_x,
        drag_y,
    ));

    let mut backend = TestBackend::new(120, 40);
    workbench.render(&mut backend, Rect::new(0, 0, 120, 40));

    let buf = backend.buffer();
    let ghost_x = drag_x.saturating_add(1);
    let ghost_y = drag_y.saturating_add(1);
    assert_eq!(buf.cell(ghost_x, ghost_y).unwrap().symbol, "▏");
    assert_eq!(
        buf.cell(ghost_x.saturating_add(2), ghost_y).unwrap().symbol,
        "g"
    );
}

#[test]
fn test_drag_sidebar_splitter_updates_sidebar_width() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    render_once(&mut workbench, 120, 40);

    let splitter_id = IdPath::root("workbench")
        .push_str("sidebar_splitter")
        .finish();
    let splitter = workbench
        .ui_tree
        .node(splitter_id)
        .expect("sidebar splitter");
    assert!(splitter.rect.w > 0 && splitter.rect.h > 0);

    let start_x = splitter.rect.x;
    let start_y = splitter.rect.y.saturating_add(1);
    let drag_x = start_x.saturating_add(10);

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        start_x,
        start_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        drag_x,
        start_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Up(MouseButton::Left),
        drag_x,
        start_y,
    ));

    let container = workbench
        .frame_layout
        .sidebar_container_area
        .expect("sidebar container");
    let desired = drag_x.saturating_sub(container.x).saturating_add(1);
    let expected = util::clamp_sidebar_width(container.w, desired);

    assert_eq!(workbench.store.state().ui.sidebar_width, Some(expected));

    render_once(&mut workbench, 120, 40);
    assert_eq!(
        workbench.frame_layout.sidebar_area.expect("sidebar area").w,
        expected
    );
}

#[test]
fn command_line_entries_can_be_clicked_and_clicks_elsewhere_close_it() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    let mut open_and_click = |input: &str, at: Option<(u16, u16)>| {
        workbench.run_command(Command::OpenCommandLine);
        for ch in input.chars() {
            workbench.dispatch_kernel(KernelAction::CommandLineAppend(ch));
        }
        render_once(&mut workbench, 120, 40);
        let (first, _) = workbench.frame_layout.command_matches[0];
        let (x, y) = at.unwrap_or((first.x + 1, first.y));
        let _ = workbench.handle_input(&mouse(MouseEventKind::Down(MouseButton::Left), x, y));
        assert!(!workbench.store.state().ui.command_line.active);
        workbench.store.state().ui.sidebar_visible
    };
    assert!(open_and_click("toggle sidebar", Some((60, 5))));
    assert!(!open_and_click("toggle sidebar", None));
}

#[test]
fn quick_open_lists_recent_files_first_and_the_open_one_last_among_them() {
    let files = [("src/a.txt", ""), ("src/b.txt", ""), ("src/c.txt", "")];
    let mut test = ExplorerDrag::new(&files);
    for name in ["src/b.txt", "src/c.txt"] {
        let path = test.root.join(name);
        test.workbench.runtime.load_file(path.clone());
        test.wait(|w| w.active_editor_tab().and_then(|tab| tab.path.as_ref()) == Some(&path));
        let _ = test.workbench.tick();
    }
    test.workbench.run_command(Command::OpenFile);
    test.wait(|w| !w.store.state().file_finder.scanning);
    let found = test.workbench.store.state().file_finder.list.items();
    let found: Vec<_> = found.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(found, ["src/b.txt", "src/c.txt", "src/a.txt"]);
}

#[test]
fn test_splitter_capture_clears_when_sidebar_hidden_before_mouse_up() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    render_once(&mut workbench, 120, 40);

    let splitter_id = IdPath::root("workbench")
        .push_str("sidebar_splitter")
        .finish();
    let splitter = workbench
        .ui_tree
        .node(splitter_id)
        .expect("sidebar splitter");

    let start_x = splitter.rect.x;
    let start_y = splitter.rect.y.saturating_add(1);

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        start_x,
        start_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        start_x.saturating_add(1),
        start_y,
    ));
    assert!(workbench.ui_runtime.capture().is_some());

    workbench.run_command(Command::ToggleSidebar);
    assert!(!workbench.store.state().ui.sidebar_visible);

    workbench.run_command(Command::OpenDiagnostics);
    assert_eq!(workbench.store.state().ui.focus, FocusTarget::Overlay);

    let _ = workbench.handle_input(&mouse(MouseEventKind::Up(MouseButton::Left), 0, 0));

    assert_eq!(workbench.ui_runtime.capture(), None);
}

/// 从侧栏里的 `src/a.txt` 开始拖动；`files` 是工作区里的文件，以 `/` 结尾的是目录。
struct ExplorerDrag {
    _dir: tempfile::TempDir,
    root: PathBuf,
    workbench: Workbench,
    rx: mpsc::Receiver<AppMessage>,
}

impl ExplorerDrag {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for (path, content) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let (runtime, rx) = create_test_runtime();
        let workbench = Workbench::new(&root, runtime).unwrap();
        let mut drag = Self {
            _dir: dir,
            root,
            workbench,
            rx,
        };
        drag.expand("src");
        drag
    }

    /// 双击展开目录，等里面的内容读出来。
    fn expand(&mut self, dir: &str) {
        let rows = &self.workbench.store.state().explorer.rows;
        let row = rows.iter().position(|row| row.name == dir).unwrap();
        let depth = rows[row].depth;
        let now = Instant::now();
        for _ in 0..2 {
            self.workbench
                .dispatch_kernel(KernelAction::ExplorerClickRow { row, now });
        }
        self.wait(|w| {
            let below = w.store.state().explorer.rows.get(row + 1);
            below.is_some_and(|below| below.depth > depth)
        });
        render_once(&mut self.workbench, 120, 40);
    }

    fn wait(&mut self, done: impl FnMut(&Workbench) -> bool) {
        drive_until(&mut self.workbench, &self.rx, Duration::from_secs(5), done);
    }

    /// 等 `b.txt` 的这些副本写完。Linux 上文件先出现，内容后到。
    fn wait_for_copies(&mut self, copies: &[impl AsRef<str>]) {
        let copies = Vec::from_iter(copies.iter().map(|copy| self.root.join(copy.as_ref())));
        self.wait(|_| {
            let mut copies = copies.iter().map(std::fs::read_to_string);
            copies.all(|text| text.is_ok_and(|text| text == "b"))
        });
    }

    fn row_of(&self, path: &str) -> (u16, u16) {
        let path = self.root.join(path);
        let explorer = &self.workbench.store.state().explorer;
        let mut nodes = self.workbench.ui_tree.nodes().iter();
        let node = nodes
            .find(|node| {
                let NodeKind::ExplorerRow { node_id } = node.kind else {
                    return false;
                };
                let entry = explorer.path_and_kind_for(NodeId::from_raw(node_id));
                entry.is_some_and(|(entry, _)| entry == path)
            })
            .expect("row on screen");
        (node.rect.x + 1, node.rect.y)
    }

    fn mouse(&mut self, kind: MouseEventKind, (x, y): (u16, u16)) {
        let _ = self.workbench.handle_input(&mouse(kind, x, y));
    }

    fn drag_to(&mut self, to: (u16, u16)) {
        let from = self.row_of("src/a.txt");
        self.mouse(MouseEventKind::Down(MouseButton::Left), from);
        // 移动超过两格才算拖动。
        let started = (from.0 + 2, from.1);
        self.mouse(MouseEventKind::Drag(MouseButton::Left), started);
        self.mouse(MouseEventKind::Drag(MouseButton::Left), to);
    }

    fn drop_on(&mut self, to: (u16, u16)) {
        self.drag_to(to);
        self.mouse(MouseEventKind::Up(MouseButton::Left), to);
    }

    /// 等 `src/a.txt` 移到 `to`，磁盘和文件树都要对得上。
    fn assert_moved(&mut self, to: &str) {
        let (from, to) = (self.root.join("src/a.txt"), self.root.join(to));
        self.wait(|w| {
            let explorer = &w.store.state().explorer;
            let in_tree = |path| explorer.node_id_for_path(path).is_some();
            to.exists() && !from.exists() && in_tree(&to) && !in_tree(&from)
        });
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap()
    }
}

#[test]
fn dragging_a_file_onto_a_folder_moves_it_there() {
    let mut drag = ExplorerDrag::new(&[("src/a.txt", "a"), ("dst/b.txt", "b")]);
    drag.expand("dst");
    drag.drop_on(drag.row_of("dst"));
    drag.assert_moved("dst/a.txt");
}

#[test]
fn dragging_a_file_onto_another_file_moves_it_next_to_it() {
    let mut drag = ExplorerDrag::new(&[("src/a.txt", "a"), ("root.txt", "root")]);
    drag.drop_on(drag.row_of("root.txt"));
    drag.assert_moved("a.txt");
    assert_eq!(drag.read("root.txt"), "root");
}

#[test]
fn dragging_a_file_onto_empty_space_moves_it_to_the_root() {
    let mut drag = ExplorerDrag::new(&[("src/a.txt", "a")]);
    let below = drag.row_of("src/a.txt").1 + 3;
    drag.drop_on((2, below));
    drag.assert_moved("a.txt");
}

#[test]
fn dragging_onto_an_existing_file_asks_before_overwriting() {
    let mut drag = ExplorerDrag::new(&[("src/a.txt", "FROM"), ("dst/a.txt", "TO")]);
    drag.expand("dst");
    let asking = |drag: &ExplorerDrag| drag.workbench.store.state().ui.confirm_dialog.is_some();

    drag.drop_on(drag.row_of("dst"));
    assert!(asking(&drag));
    press(&mut drag.workbench, KeyCode::Esc);
    assert!(!asking(&drag));
    assert_eq!(
        (drag.read("src/a.txt"), drag.read("dst/a.txt")),
        ("FROM".into(), "TO".into())
    );

    drag.drop_on(drag.row_of("dst"));
    assert!(asking(&drag));
    press(&mut drag.workbench, KeyCode::Enter);
    drag.assert_moved("dst/a.txt");
    assert_eq!(drag.read("dst/a.txt"), "FROM");
}

#[test]
fn dialog_buttons_can_be_clicked_and_block_everything_else() {
    let mut drag = ExplorerDrag::new(&[("src/a.txt", "a")]);
    let row = drag.row_of("src/a.txt");
    drag.workbench.run_command(Command::ExplorerNewFile);
    render_once(&mut drag.workbench, 120, 40);
    let is_open = |drag: &ExplorerDrag| drag.workbench.store.state().ui.input_dialog.visible;
    let click = |drag: &mut ExplorerDrag, at| {
        drag.mouse(MouseEventKind::Down(MouseButton::Left), at);
        drag.mouse(MouseEventKind::Up(MouseButton::Left), at);
    };

    let selected = drag.workbench.store.state().explorer.selected();
    click(&mut drag, row);
    assert!(is_open(&drag));
    assert_eq!(drag.workbench.store.state().explorer.selected(), selected);

    let buttons = &drag.workbench.frame_layout.dialog_buttons;
    let (cancel, _) = buttons
        .iter()
        .find(|(_, key)| *key == KeyCode::Esc)
        .unwrap();
    let at = (cancel.x, cancel.y);
    click(&mut drag, at);
    assert!(!is_open(&drag));
}

#[test]
fn a_dragged_file_shows_its_name_next_to_the_pointer() {
    let mut drag = ExplorerDrag::new(&[("src/a.txt", "a")]);
    drag.drag_to((50, 20));
    let rows = screen(&mut drag.workbench, 120, 40);
    assert!(rows[21].contains("▏ a.txt"), "{}", rows[21]);
}

#[test]
fn test_explorer_highlights_active_open_file_when_another_row_is_selected() {
    let dir = tempdir().unwrap();
    let root = dir
        .path()
        .canonicalize()
        .unwrap_or_else(|_| dir.path().to_path_buf());
    let active_path = root.join("active.rs");
    let selected_path = root.join("selected.rs");
    std::fs::write(&active_path, "fn active() {}\n").unwrap();
    std::fs::write(&selected_path, "fn selected() {}\n").unwrap();

    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(&root, runtime).unwrap();

    workbench.dispatch_editor(EditorAction::OpenFile {
        path: active_path.clone(),
        content: "fn active() {}\n".to_string(),
    });

    let selected_row = workbench
        .store
        .state()
        .explorer
        .rows
        .iter()
        .position(|row| !row.is_dir && row.name.as_os_str() == OsStr::new("selected.rs"))
        .expect("selected file row");
    workbench.dispatch_kernel(KernelAction::ExplorerClickRow {
        row: selected_row,
        now: Instant::now(),
    });

    render_once(&mut workbench, 120, 40);

    let find_row_rect = |path: &std::path::Path| {
        workbench
            .ui_tree
            .nodes()
            .iter()
            .find_map(|n| match n.kind {
                NodeKind::ExplorerRow { node_id } => workbench
                    .store
                    .state()
                    .explorer
                    .path_and_kind_for(NodeId::from_raw(node_id))
                    .filter(|(row_path, is_dir)| !*is_dir && row_path == path)
                    .map(|_| n.rect),
                _ => None,
            })
            .expect("explorer row rect")
    };

    let active_rect = find_row_rect(&active_path);
    let selected_rect = find_row_rect(&selected_path);

    let mut backend = TestBackend::new(120, 40);
    workbench.render(&mut backend, Rect::new(0, 0, 120, 40));
    let buf = backend.buffer();

    let active_cell = buf
        .cell(active_rect.x + 3, active_rect.y)
        .expect("first letter of the active row");
    assert_eq!(active_cell.style.fg, Some(workbench.theme.core.header_fg));
    assert!(active_cell
        .style
        .mods
        .contains(crate::ui::core::style::Mod::BOLD));

    let selected_cell = buf
        .cell(selected_rect.x, selected_rect.y)
        .expect("selected row cell");
    assert_eq!(
        selected_cell.style.bg,
        Some(workbench.theme.core.palette_selected_bg)
    );
}

#[test]
fn test_open_file_and_save_runs_async_runtime() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("a.txt");
    std::fs::write(&file_path, "hello\n").unwrap();

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.dispatch_kernel(KernelAction::OpenPath(file_path.clone()));
    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        w.store
            .state()
            .editor
            .pane
            .active_tab()
            .and_then(|t| t.path.as_ref())
            .is_some_and(|p| p == &file_path)
    });

    let insert = KeyEvent {
        code: KeyCode::Char('X'),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    };
    let _ = workbench.handle_input(&InputEvent::Key(insert));

    let save = KeyEvent {
        code: KeyCode::Char('s'),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
    };
    let _ = workbench.handle_input(&InputEvent::Key(save));

    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        let Some(tab) = w.store.state().editor.pane.active_tab() else {
            return false;
        };
        !tab.dirty
    });

    assert_eq!(std::fs::read_to_string(&file_path).unwrap(), "Xhello\n");
}

#[test]
fn test_editor_search_bar_nav_buttons_click_dispatches_commands() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("a.txt");
    std::fs::write(&file_path, "hello world\nhello again\n").unwrap();

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.dispatch_kernel(KernelAction::OpenPath(file_path.clone()));
    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        w.store
            .state()
            .editor
            .pane
            .active_tab()
            .and_then(|t| t.path.as_ref())
            .is_some_and(|p| p == &file_path)
    });

    let find = KeyEvent {
        code: KeyCode::Char('f'),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
    };
    let _ = workbench.handle_input(&InputEvent::Key(find));
    for ch in "hello".chars() {
        let ev = KeyEvent {
            code: KeyCode::Char(ch),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
        };
        let _ = workbench.handle_input(&InputEvent::Key(ev));
    }

    render_once(&mut workbench, 120, 40);

    let (prev_x, row) = search_bar_button_pos(&workbench, SearchBarHitResult::PrevMatch)
        .expect("prev button position");
    let (next_x, _) =
        search_bar_button_pos(&workbench, SearchBarHitResult::NextMatch).expect("next button");
    let (close_x, _) =
        search_bar_button_pos(&workbench, SearchBarHitResult::Close).expect("close button");

    assert_eq!(
        workbench
            .store
            .state()
            .editor
            .pane
            .search_bar
            .current_match_index,
        Some(0)
    );

    let next_result =
        workbench.handle_input(&mouse(MouseEventKind::Down(MouseButton::Left), next_x, row));
    assert_eq!(next_result, EventResult::Consumed);
    assert_eq!(
        workbench
            .store
            .state()
            .editor
            .pane
            .search_bar
            .current_match_index,
        Some(1)
    );

    let prev_result =
        workbench.handle_input(&mouse(MouseEventKind::Down(MouseButton::Left), prev_x, row));
    assert_eq!(prev_result, EventResult::Consumed);
    assert_eq!(
        workbench
            .store
            .state()
            .editor
            .pane
            .search_bar
            .current_match_index,
        Some(0)
    );

    let close_result = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        close_x,
        row,
    ));
    assert_eq!(close_result, EventResult::Consumed);
    assert!(!workbench.store.state().editor.pane.search_bar.visible);
}

#[test]
fn test_global_search_runs_async_task_and_populates_results() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    std::fs::write(&a, "needle\n").unwrap();
    std::fs::write(&b, "x needle y\n").unwrap();

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.run_command(Command::FocusSearch);
    for ch in "needle".chars() {
        let ev = KeyEvent {
            code: KeyCode::Char(ch),
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
        };
        let _ = workbench.handle_input(&InputEvent::Key(ev));
    }

    let start = KeyEvent {
        code: KeyCode::Enter,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    };
    let _ = workbench.handle_input(&InputEvent::Key(start));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let s = &w.store.state().search;
        !s.searching && s.total_matches() > 0 && s.list.row_count() > 0
    });

    let s = &workbench.store.state().search;
    assert!(s.total_matches() >= 2);
    assert!(s.list.row_count() > 0);
}

#[test]
fn test_explorer_create_file_runs_async_fs_and_updates_tree() {
    let dir = tempdir().unwrap();
    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.run_command(Command::ExplorerNewFile);
    workbench.dispatch_kernel(KernelAction::InputDialogAppend('x'));
    workbench.dispatch_kernel(KernelAction::InputDialogAccept);

    let path = dir.path().join("x");
    let file_name = OsString::from("x");
    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        path.is_file()
            && w.store
                .state()
                .explorer
                .rows
                .iter()
                .any(|row| row.name == file_name)
    });

    assert!(path.is_file());
}

#[test]
fn test_explorer_create_dir_then_expand_loads_entries() {
    let dir = tempdir().unwrap();
    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.run_command(Command::ExplorerNewFolder);
    workbench.dispatch_kernel(KernelAction::InputDialogAppend('d'));
    workbench.dispatch_kernel(KernelAction::InputDialogAccept);

    let dir_path = dir.path().join("d");
    let dir_name = OsString::from("d");
    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        dir_path.is_dir()
            && w.store
                .state()
                .explorer
                .rows
                .iter()
                .any(|row| row.name == dir_name)
    });

    let child_path = dir_path.join("child.txt");
    std::fs::write(&child_path, "hello\n").unwrap();

    let dir_row = workbench
        .store
        .state()
        .explorer
        .rows
        .iter()
        .position(|row| row.name.as_os_str() == OsStr::new("d"))
        .expect("directory row exists");
    workbench.dispatch_kernel(KernelAction::ExplorerClickRow {
        row: dir_row,
        now: Instant::now(),
    });
    workbench.run_command(Command::FocusExplorer);
    workbench.run_command(Command::ExplorerActivate);

    let child_name = OsString::from("child.txt");
    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        w.store
            .state()
            .explorer
            .rows
            .iter()
            .any(|row| row.name == child_name)
    });

    assert!(child_path.is_file());
}

#[test]
fn test_explorer_expand_dir_load_error_collapses_node() {
    let dir = tempdir().unwrap();
    let gone_path = dir.path().join("gone");
    std::fs::create_dir_all(&gone_path).unwrap();

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    std::fs::remove_dir_all(&gone_path).unwrap();

    let row = workbench
        .store
        .state()
        .explorer
        .rows
        .iter()
        .position(|r| r.name.as_os_str() == OsStr::new("gone"))
        .expect("gone dir row exists");
    workbench.dispatch_kernel(KernelAction::ExplorerClickRow {
        row,
        now: Instant::now(),
    });
    workbench.run_command(Command::FocusExplorer);
    workbench.run_command(Command::ExplorerActivate);
    assert!(workbench.state().explorer.rows[row].is_expanded);

    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        let maybe_row = w
            .store
            .state()
            .explorer
            .rows
            .iter()
            .find(|r| r.name.as_os_str() == OsStr::new("gone"));
        if let Some(row) = maybe_row {
            matches!(row.load_state, crate::models::LoadState::NotLoaded) && !row.is_expanded
        } else {
            // With workspace-level watcher enabled, deleted directories may be removed from tree
            // before load error handling finishes.
            true
        }
    });
}

#[test]
fn test_explorer_delete_file_runs_async_fs_and_updates_tree() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("to_delete.txt");
    std::fs::write(&file_path, "x\n").unwrap();

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let row = workbench
        .store
        .state()
        .explorer
        .rows
        .iter()
        .position(|r| r.name.as_os_str() == OsStr::new("to_delete.txt"))
        .expect("file row exists");
    workbench.dispatch_kernel(KernelAction::ExplorerClickRow {
        row,
        now: Instant::now(),
    });

    workbench.run_command(Command::ExplorerDelete);
    workbench.dispatch_kernel(KernelAction::ConfirmDialogChoose(0));

    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        !file_path.exists()
            && !w
                .store
                .state()
                .explorer
                .rows
                .iter()
                .any(|r| r.name.as_os_str() == OsStr::new("to_delete.txt"))
    });

    assert!(!file_path.exists());
}

#[test]
fn creating_a_file_that_exists_tells_the_user() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("x");
    std::fs::write(&file_path, "exists\n").unwrap();

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.run_command(Command::ExplorerNewFile);
    workbench.dispatch_kernel(KernelAction::InputDialogAppend('x'));
    workbench.dispatch_kernel(KernelAction::InputDialogAccept);
    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        has_notice(w, "Could not create x")
    });

    let count = workbench
        .store
        .state()
        .explorer
        .rows
        .iter()
        .filter(|r| r.name.as_os_str() == OsStr::new("x"))
        .count();
    assert_eq!(count, 1);
}

#[test]
fn a_failed_save_tells_the_user_and_keeps_the_tab_dirty() {
    let dir = tempdir().unwrap();
    let subdir = dir.path().join("sub");
    std::fs::create_dir_all(&subdir).unwrap();
    let file_path = subdir.join("a.txt");
    std::fs::write(&file_path, "hello\n").unwrap();

    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    workbench.dispatch_kernel(KernelAction::OpenPath(file_path.clone()));
    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        w.store
            .state()
            .editor
            .pane
            .active_tab()
            .and_then(|t| t.path.as_ref())
            .is_some_and(|p| p == &file_path)
    });

    std::fs::remove_dir_all(&subdir).unwrap();

    let insert = KeyEvent {
        code: KeyCode::Char('X'),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    };
    let _ = workbench.handle_input(&InputEvent::Key(insert));

    let save = KeyEvent {
        code: KeyCode::Char('s'),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
    };
    let _ = workbench.handle_input(&InputEvent::Key(save));

    drive_until(&mut workbench, &rx, Duration::from_secs(2), |w| {
        has_notice(w, "Could not save")
    });

    let tab = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .expect("tab exists");
    assert!(tab.dirty);
}

#[test]
fn test_out_of_order_file_reloaded_messages_keep_latest_content() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("race.rs");
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: path.clone(),
        content: "base".to_string(),
    });

    workbench.handle_message(AppMessage::FileReloaded {
        request: ReloadRequest {
            path: path.clone(),
            cause: ReloadCause::ExternalSync,
            request_id: 2,
        },
        content: "newer".to_string(),
    });
    workbench.handle_message(AppMessage::FileReloaded {
        request: ReloadRequest {
            path: path.clone(),
            cause: ReloadCause::ExternalSync,
            request_id: 1,
        },
        content: "older".to_string(),
    });

    let tab = workbench
        .store
        .state()
        .editor
        .pane
        .tabs
        .iter()
        .find(|tab| tab.path.as_ref() == Some(&path))
        .expect("tab exists");

    assert_eq!(
        tab.buffer.text(),
        "newer",
        "stale reload result should not overwrite newer disk content"
    );
}

#[test]
fn test_context_menu_visible_mouse_events_do_not_steal_focus() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    render_once(&mut workbench, 120, 40);

    workbench.run_command(Command::OpenDiagnostics);
    assert_eq!(workbench.store.state().ui.focus, FocusTarget::Overlay);

    let editor_area = workbench.frame_layout.editor_area.expect("editor area");
    let menu_x = editor_area.x.saturating_add(1);
    let menu_y = editor_area.y.saturating_add(1);

    workbench.dispatch_kernel(KernelAction::ContextMenuOpen {
        request: crate::kernel::state::ContextMenuRequest::EditorArea,
        x: menu_x,
        y: menu_y,
    });
    assert!(workbench.store.state().ui.context_menu.visible);

    let focus_with_menu = workbench.store.state().ui.focus;

    let click_x = editor_area
        .x
        .saturating_add(editor_area.w.saturating_sub(1));
    let click_y = editor_area
        .y
        .saturating_add(editor_area.h.saturating_sub(1));

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        click_x,
        click_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Up(MouseButton::Left),
        click_x,
        click_y,
    ));

    assert_eq!(workbench.store.state().ui.focus, focus_with_menu);
}

#[test]
fn test_editor_right_click_selects_word_under_cursor_for_context_actions() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("main.rs");
    let line = "let content = content + 1;\n";
    workbench.dispatch_editor(EditorAction::OpenFile {
        path,
        content: line.to_string(),
    });

    render_once(&mut workbench, 120, 40);

    let (click_x, click_y) = {
        let state = workbench.store.state();
        let area = workbench.frame_layout.editor_area.expect("editor area");
        let pane = &state.editor.pane;
        let layout = crate::views::compute_editor_pane_layout(area, pane, &state.editor.config);
        let token_col = line.find("content").expect("content token") as u16;
        (
            layout
                .content_area
                .x
                .saturating_add(token_col)
                .saturating_add(1),
            layout.content_area.y,
        )
    };

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Right),
        click_x,
        click_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Up(MouseButton::Right),
        click_x,
        click_y,
    ));

    let tab = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .expect("active tab");
    let selection = tab
        .buffer
        .selection()
        .expect("right click should select token under cursor");
    let ((start_row, start_col), (end_row, end_col)) = selection.range();

    assert_eq!((start_row, start_col), (0, 4));
    assert_eq!((end_row, end_col), (0, 11));
    assert!(workbench.store.state().ui.context_menu.visible);
}

#[test]
fn test_editor_right_click_inside_selection_keeps_existing_selection() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("main.rs");
    let line = "fn to_ratatui_style(s: Style) -> RStyle {\n";
    workbench.dispatch_editor(EditorAction::OpenFile {
        path,
        content: line.to_string(),
    });

    render_once(&mut workbench, 120, 40);

    let (drag_start_x, drag_end_x, right_click_x, click_y) = {
        let state = workbench.store.state();
        let area = workbench.frame_layout.editor_area.expect("editor area");
        let pane = &state.editor.pane;
        let layout = crate::views::compute_editor_pane_layout(area, pane, &state.editor.config);

        let start_col = line.find("to_ratatui_style").expect("start token") as u16;
        let end_col = line.find('{').expect("line end token") as u16;
        let right_click_col = line.find("Style").expect("style token") as u16 + 1;

        (
            layout.content_area.x.saturating_add(start_col),
            layout.content_area.x.saturating_add(end_col),
            layout.content_area.x.saturating_add(right_click_col),
            layout.content_area.y,
        )
    };

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        drag_start_x,
        click_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        drag_end_x,
        click_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Up(MouseButton::Left),
        drag_end_x,
        click_y,
    ));

    let before_range = {
        let tab = workbench
            .store
            .state()
            .editor
            .pane
            .active_tab()
            .expect("active tab");
        let selection = tab.buffer.selection().expect("selection after drag");
        assert!(
            !selection.is_empty(),
            "drag should create non-empty selection"
        );
        selection.range()
    };

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Right),
        right_click_x,
        click_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Up(MouseButton::Right),
        right_click_x,
        click_y,
    ));

    let after_range = {
        let tab = workbench
            .store
            .state()
            .editor
            .pane
            .active_tab()
            .expect("active tab");
        tab.buffer
            .selection()
            .expect("selection should remain")
            .range()
    };

    assert_eq!(after_range, before_range);
    assert!(workbench.store.state().ui.context_menu.visible);
}

#[test]
fn test_editor_drag_overflow_keeps_horizontal_follow_on_later_drag() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("wide.txt");
    let long_line = "x".repeat(240);
    let content = (0..80)
        .map(|_| format!("{long_line}\n"))
        .collect::<String>();
    workbench.dispatch_editor(EditorAction::OpenFile { path, content });

    render_once(&mut workbench, 120, 40);

    let (start_x, start_y, overflow_drag_y, inside_drag_y, far_right_x) = {
        let area = workbench.frame_layout.editor_area.expect("editor area");
        let state = workbench.store.state();
        let pane = &state.editor.pane;
        let layout = compute_editor_pane_layout(area, pane, &state.editor.config);
        (
            layout.content_area.x,
            layout.content_area.y,
            layout.content_area.bottom().saturating_add(2),
            layout.content_area.bottom().saturating_sub(1),
            layout.content_area.right().saturating_add(30),
        )
    };

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        start_x,
        start_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        start_x,
        overflow_drag_y,
    ));

    let overflow_line_offset = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .map(|tab| tab.viewport.line_offset)
        .expect("active tab");
    assert!(
        overflow_line_offset > 0,
        "overflow drag should scroll viewport down"
    );

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        far_right_x,
        inside_drag_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Up(MouseButton::Left),
        far_right_x,
        inside_drag_y,
    ));

    let tab = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .expect("active tab");
    assert!(
        tab.viewport.horiz_offset > 0,
        "after overflow drag, dragging to far right should still auto-follow horizontally"
    );
}

#[test]
fn test_markdown_checkbox_click_toggles_task_marker() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("todo.md");
    workbench.dispatch_editor(EditorAction::OpenFile {
        path,
        content: "intro\n- [ ] finish refactor\n".to_string(),
    });

    render_once(&mut workbench, 120, 40);

    let (x, y) = {
        let area = workbench.frame_layout.editor_area.expect("editor area");
        let state = workbench.store.state();
        let pane = &state.editor.pane;
        let layout = compute_editor_pane_layout(area, pane, &state.editor.config);
        (
            layout.content_area.x.saturating_add(2), // "[" in "• [ ] ..."
            layout.content_area.y.saturating_add(1),
        )
    };

    let _ = workbench.handle_input(&mouse(MouseEventKind::Down(MouseButton::Left), x, y));
    let _ = workbench.handle_input(&mouse(MouseEventKind::Up(MouseButton::Left), x, y));

    let line_after_click = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .and_then(|tab| tab.buffer.line_slice(1))
        .expect("line 1");
    assert_eq!(
        line_after_click.to_string().trim_end_matches('\n'),
        "- [x] finish refactor"
    );
}

#[test]
fn test_shift_scroll_down_moves_editor_horizontally() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("wide.rs");
    let content = format!("{}\n", "x".repeat(240));
    workbench.dispatch_editor(EditorAction::OpenFile { path, content });

    render_once(&mut workbench, 120, 40);

    let (x, y, line_before) = {
        let area = workbench.frame_layout.editor_area.expect("editor area");
        let state = workbench.store.state();
        let pane = &state.editor.pane;
        let layout = compute_editor_pane_layout(area, pane, &state.editor.config);
        let line_before = pane.active_tab().expect("active tab").viewport.line_offset;
        (
            layout.content_area.x.saturating_add(1),
            layout.content_area.y,
            line_before,
        )
    };

    let _ = workbench.handle_input(&mouse_with_modifiers(
        MouseEventKind::ScrollDown,
        x,
        y,
        KeyModifiers::SHIFT,
    ));

    let tab = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .expect("active tab");
    // 滚多远和 Tab 显示多宽无关。
    assert_eq!(tab.viewport.horiz_offset, 4);
    assert_eq!(tab.viewport.line_offset, line_before);
}

#[test]
fn test_editor_vertical_scrollbar_shows_only_on_right_edge_hover() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("long.rs");
    let content = (0..200)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    workbench.dispatch_editor(EditorAction::OpenFile { path, content });

    render_once(&mut workbench, 120, 40);

    let (scrollbar, hover_y) = {
        let area = workbench.frame_layout.editor_area.expect("editor area");
        let state = workbench.store.state();
        let pane = &state.editor.pane;
        let layout = compute_editor_pane_layout(area, pane, &state.editor.config);
        (
            layout.v_scrollbar_area.expect("vertical scrollbar area"),
            layout.editor_area.y,
        )
    };

    let scrollbar_glyph_count = |workbench: &mut Workbench, scrollbar: Rect| -> usize {
        let mut backend = TestBackend::new(120, 40);
        workbench.render(&mut backend, Rect::new(0, 0, 120, 40));
        let buf = backend.buffer();

        let mut count = 0usize;
        for y in scrollbar.y..scrollbar.bottom() {
            let symbol = &buf
                .cell(scrollbar.x, y)
                .expect("scrollbar cell should exist")
                .symbol;
            if symbol == "█" || symbol == "│" {
                count += 1;
            }
        }
        count
    };

    let hidden_count = scrollbar_glyph_count(&mut workbench, scrollbar);
    assert_eq!(hidden_count, 0, "scrollbar should be hidden by default");

    let _ = workbench.handle_input(&mouse(MouseEventKind::Moved, scrollbar.x, hover_y));
    let shown_count = scrollbar_glyph_count(&mut workbench, scrollbar);
    assert!(
        shown_count > 0,
        "scrollbar should appear on right-edge hover"
    );

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Moved,
        scrollbar.x.saturating_sub(1),
        hover_y,
    ));
    let hidden_again_count = scrollbar_glyph_count(&mut workbench, scrollbar);
    assert_eq!(
        hidden_again_count, 0,
        "scrollbar should hide after leaving right edge"
    );
}

#[test]
fn test_editor_vertical_scrollbar_drag_updates_line_offset_without_selection() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("long.rs");
    let content = (0..200)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    workbench.dispatch_editor(EditorAction::OpenFile { path, content });

    render_once(&mut workbench, 120, 40);

    let (thumb_x, down_y, drag_y) = {
        let area = workbench.frame_layout.editor_area.expect("editor area");
        let state = workbench.store.state();
        let pane = &state.editor.pane;
        let layout = compute_editor_pane_layout(area, pane, &state.editor.config);
        let tab = pane.active_tab().expect("active tab");
        let metrics = vertical_scrollbar_metrics(
            &layout,
            tab.buffer.len_lines().max(1),
            layout.editor_area.h as usize,
            tab.viewport.line_offset,
        )
        .expect("vertical scrollbar metrics");
        (
            metrics.thumb_area.x,
            metrics.thumb_area.y,
            metrics.track_area.bottom().saturating_sub(1),
        )
    };

    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Down(MouseButton::Left),
        thumb_x,
        down_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Drag(MouseButton::Left),
        thumb_x,
        drag_y,
    ));
    let _ = workbench.handle_input(&mouse(
        MouseEventKind::Up(MouseButton::Left),
        thumb_x,
        drag_y,
    ));

    let tab = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .expect("active tab");
    assert!(tab.viewport.line_offset > 0);
    assert!(tab.buffer.selection().is_none());
}

#[test]
fn test_lsp_definition_sets_transient_destination_highlight() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let path = dir.path().join("main.rs");
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: path.clone(),
        content: "fn target() {}\nfn main() { target(); }\n".to_string(),
    });

    assert!(workbench.definition_jump_highlight.is_none());
    assert!(workbench.pending_definition_highlight.is_none());

    workbench.dispatch_kernel(KernelAction::LspDefinition {
        path: path.clone(),
        line: 0,
        column: 3,
    });

    let tab = workbench
        .store
        .state()
        .editor
        .pane
        .active_tab()
        .expect("active tab");
    let (row, _col) = tab.buffer.cursor();

    let highlight = workbench
        .definition_jump_highlight
        .expect("definition jump should arm transient highlight");
    assert_eq!(highlight.tab_id, tab.id);
    assert_eq!(highlight.row, row);
    assert_eq!(highlight.row, 0);
    assert!(workbench.pending_definition_highlight.is_none());
}

#[test]
fn test_lsp_definition_highlight_is_deferred_until_target_file_opens() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();

    let current_path = dir.path().join("current.rs");
    let target_path = dir.path().join("target.rs");
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: current_path,
        content: "fn main() { helper(); }\n".to_string(),
    });

    workbench.dispatch_kernel(KernelAction::LspDefinition {
        path: target_path.clone(),
        line: 1,
        column: 0,
    });

    assert!(workbench.definition_jump_highlight.is_none());
    let pending = workbench
        .pending_definition_highlight
        .as_ref()
        .expect("target should be pending before file load");
    assert_eq!(pending.path, target_path);
    assert_eq!(pending.row, 1);

    workbench.dispatch_editor(EditorAction::OpenFile {
        path: target_path.clone(),
        content: "line0\nline1\n".to_string(),
    });

    let highlight = workbench
        .definition_jump_highlight
        .expect("highlight should activate once target file opens");
    assert_eq!(highlight.row, 1);
    assert!(workbench.pending_definition_highlight.is_none());

    let expired = DefinitionJumpHighlight {
        started_at: Instant::now() - DEFINITION_JUMP_HIGHLIGHT_DURATION - Duration::from_millis(1),
        ..highlight
    };
    workbench.definition_jump_highlight = Some(expired);

    assert!(workbench.tick());
    assert!(workbench.definition_jump_highlight.is_none());
}

// --- 点击落点 vs 光标渲染对齐 ---
// 在内容区从最左列起逐列单击，单击后渲染一帧并读回 TestBackend 收到的硬件光标 x，
// 返回每列的 `光标x - 点击x`。点击经 screen_to_col 解析为源列、再经 cursor_position_editor
// 反算回屏幕 x；二者应按“最近字形边界”对称落点。
//
// 回归点：宽字形（CJK 宽 2、Tab 宽 4）此前用 w/2 阈值把单元格按左边缘归边，导致点击字形
// 右半也判成“字形前”，光标恒偏到点击位置左边一格。改为 (w-1)/2 后按单元格中心归最近边界。
fn click_cursor_deltas(content: &str, clicks: u16) -> Vec<i32> {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    let path = dir.path().join("align.txt");
    workbench.dispatch_editor(EditorAction::OpenFile {
        path,
        content: content.to_string(),
    });
    workbench.run_command(Command::FocusEditor);

    let (w, h) = (100u16, 24u16);
    render_once(&mut workbench, w, h);

    let (cax, cay) = {
        let area = workbench.frame_layout.editor_area.unwrap();
        let state = workbench.store.state();
        let pane = &state.editor.pane;
        let layout = compute_editor_pane_layout(area, pane, &state.editor.config);
        (layout.content_area.x, layout.content_area.y)
    };

    let mut out = Vec::new();
    let click = |workbench: &mut Workbench, x: u16| {
        let _ = workbench.handle_input(&mouse(MouseEventKind::Down(MouseButton::Left), x, cay));
        let _ = workbench.handle_input(&mouse(MouseEventKind::Up(MouseButton::Left), x, cay));
    };
    for k in 0..clicks {
        let click_x = cax + k;
        // 先点远处一下，免得连着点相邻的格子被当成双击。
        click(&mut workbench, cax + 60);
        click(&mut workbench, click_x);
        let mut backend = TestBackend::new(w, h);
        workbench.render(&mut backend, Rect::new(0, 0, w, h));
        let cx = backend.cursor().map(|p| p.x).unwrap_or(9999);
        out.push(cx as i32 - click_x as i32);
    }
    out
}

#[test]
fn click_cursor_alignment_is_exact_for_ascii() {
    // 窄字符无歧义：每次点击光标都落在被点单元格本身，零偏移。
    let deltas = click_cursor_deltas("abcdefghijklmnopqrst\n", 14);
    assert!(
        deltas.iter().all(|&d| d == 0),
        "ASCII 点击应零偏移，实际 {deltas:?}"
    );
}

#[test]
fn click_cursor_alignment_wide_chars_round_to_nearest_boundary() {
    // 宽 2 的 CJK：左半单元格 → 字形前(0)，右半单元格 → 字形后(+1)。
    // 修复前为 [0, -1, 0, -1, ...]（右半被判成字形前，光标偏左一格）。
    let deltas = click_cursor_deltas("你好世界中文字符测试内容\n", 14);
    assert!(
        deltas.iter().all(|&d| d >= 0),
        "宽字形点击不应把光标偏到点击位置左侧，实际 {deltas:?}"
    );
    let expected: Vec<i32> = (0..14).map(|k| if k % 2 == 0 { 0 } else { 1 }).collect();
    assert_eq!(deltas, expected, "宽字形应按最近边界对称落点");
}

#[test]
fn click_cursor_alignment_tab_splits_symmetrically() {
    // 宽 8 的 Tab：点左半四格落到起点，点右半四格落到终点。
    let deltas = click_cursor_deltas("\t\tabcdefgh\n", 8);
    assert_eq!(deltas, [0, -1, -2, -3, 4, 3, 2, 1]);
}

fn paste(workbench: &mut Workbench, text: &str) {
    let _ = workbench.handle_input(&InputEvent::Paste(text.to_string()));
}

/// 打开一个内容为 `content` 的文件并返回 workbench；`TempDir` 一并返回以保持目录存活。
fn workbench_with_file(content: &str) -> (tempfile::TempDir, Workbench) {
    // 与正式启动一致，用规范化后的路径（macOS 的临时目录是个符号链接）。
    let temp = std::env::temp_dir().canonicalize().unwrap();
    let dir = tempfile::tempdir_in(temp).unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, content).unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    workbench.dispatch_editor(EditorAction::OpenFile {
        path,
        content: content.to_string(),
    });
    (dir, workbench)
}

fn active_text(workbench: &Workbench) -> String {
    let pane = &workbench.store.state().editor.pane;
    pane.active_tab().unwrap().buffer.text()
}

#[test]
fn paste_is_one_verbatim_edit_with_unix_newlines() {
    let (_dir, mut workbench) = workbench_with_file("end");
    paste(&mut workbench, "if (a) {\r\n    b(\"x\");\r}\r\n");
    assert_eq!(
        active_text(&workbench),
        "if (a) {\n    b(\"x\");\n}\nend",
        "不能触发自动缩进或括号、引号补全"
    );

    workbench.run_command(Command::Undo);
    assert_eq!(active_text(&workbench), "end", "一次撤销就回到粘贴前");
}

#[test]
fn paste_goes_to_the_dialog_not_the_file_behind_it() {
    let (_dir, mut workbench) = workbench_with_file("untouched");
    workbench.run_command(Command::ExplorerNewFile);
    assert!(workbench.store.state().ui.input_dialog.visible);

    paste(&mut workbench, "new_name.rs\r\nsecond line");

    assert_eq!(workbench.store.state().ui.input_dialog.value, "new_name.rs");
    assert!(workbench.store.state().ui.input_dialog.visible);
    assert_eq!(active_text(&workbench), "untouched");
}

#[test]
fn paste_into_command_line_keeps_first_line_and_does_not_run_it() {
    let (_dir, mut workbench) = workbench_with_file("");
    workbench.run_command(Command::OpenCommandLine);
    paste(&mut workbench, "\ndiagnostics\x1b\nquit\n");
    let line = &workbench.store.state().ui.command_line;
    assert!(line.active);
    assert_eq!(line.input, "diagnostics");
}

#[test]
fn key_release_events_do_nothing() {
    let (_dir, mut workbench) = workbench_with_file("");
    for kind in [KeyEventKind::Press, KeyEventKind::Release] {
        let _ = workbench.handle_input(&InputEvent::Key(KeyEvent {
            code: KeyCode::Char('a'),
            modifiers: KeyModifiers::NONE,
            kind,
        }));
    }
    assert_eq!(active_text(&workbench), "a");
}

pub(super) fn screen(workbench: &mut Workbench, w: u16, h: u16) -> Vec<String> {
    let mut backend = TestBackend::new(w, h);
    workbench.render(&mut backend, Rect::new(0, 0, w, h));
    let _ = workbench.flush_post_render_sync();
    (0..h)
        .map(|y| {
            (0..w)
                .filter_map(|x| backend.buffer().cell(x, y).map(|cell| cell.symbol))
                .collect::<String>()
        })
        .collect()
}

fn find_on_screen(rows: &[String], text: &str) -> Option<(u16, u16)> {
    rows.iter().enumerate().find_map(|(y, row)| {
        let byte = row.find(text)?;
        Some((row[..byte].chars().count() as u16, y as u16))
    })
}

fn press(workbench: &mut Workbench, code: KeyCode) -> EventResult {
    workbench.handle_input(&InputEvent::Key(KeyEvent {
        code,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
    }))
}

fn click(workbench: &mut Workbench, (x, y): (u16, u16)) {
    let _ = workbench.handle_input(&mouse(MouseEventKind::Down(MouseButton::Left), x, y));
    let _ = workbench.handle_input(&mouse(MouseEventKind::Up(MouseButton::Left), x, y));
}

#[test]
fn start_page_lists_recent_files_and_opens_them_by_number_or_click() {
    let dir = tempdir().unwrap();
    for name in ["one.txt", "two.txt"] {
        std::fs::write(dir.path().join(name), name).unwrap();
    }
    for by_click in [false, true] {
        let (runtime, rx) = create_test_runtime();
        let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
        let root = workbench.store.state().workspace_root.clone();
        workbench.recent_files.record(&root.join("one.txt"));
        workbench.recent_files.record(&root.join("two.txt"));

        let rows = screen(&mut workbench, 140, 40);
        assert!(find_on_screen(&rows, "Recent").is_some());
        let second = find_on_screen(&rows, "2  one.txt").expect("second recent file");
        if by_click {
            click(&mut workbench, second);
        } else {
            let _ = press(&mut workbench, KeyCode::Char('2'));
        }
        drive_until(&mut workbench, &rx, Duration::from_secs(5), |w| {
            w.active_editor_tab().is_some()
        });
        assert_eq!(active_text(&workbench), "one.txt");
        // 打开的文件排到最前。
        let recent: Vec<_> = workbench.recent_files.existing().collect();
        assert_eq!(recent, [OsStr::new("one.txt"), OsStr::new("two.txt")]);
    }
}

#[test]
fn start_page_digits_only_work_without_an_open_file() {
    let (_dir, mut workbench) = workbench_with_file("");
    let root = workbench.store.state().workspace_root.clone();
    workbench.recent_files.record(&root.join("a.txt"));
    let _ = press(&mut workbench, KeyCode::Char('1'));
    assert_eq!(active_text(&workbench), "1");
}

#[test]
fn start_page_fits_any_size() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    for (w, h) in [(1, 1), (20, 5), (50, 12), (80, 24), (200, 60)] {
        let _ = screen(&mut workbench, w, h);
        for (area, _) in &workbench.frame_layout.start_page {
            assert!(area.right() <= w && area.bottom() <= h, "{w}x{h}: {area:?}");
        }
    }
}

#[test]
fn start_page_picture_needs_room_and_never_covers_the_menu() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    let left_edge = |workbench: &mut Workbench, w, h| {
        let deadline = Instant::now() + Duration::from_secs(20);
        let _ = screen(workbench, w, h);
        while workbench.mascot.is_drawing() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
            let _ = workbench.poll_background();
        }
        let rows = screen(workbench, w, h);
        let edges = rows.iter().filter_map(|row| {
            let menu = workbench.frame_layout.start_page[0].0.right() as usize;
            row.chars().skip(menu).position(|c| "▀▄".contains(c))
        });
        edges.min()
    };
    // 没设置图片，窗口再大也不显示。
    assert_eq!(left_edge(&mut workbench, 160, 40), None);
    let path = dir.path().join("mine.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([200, 30, 30, 255]))
        .save(&path)
        .unwrap();
    workbench.mascot.set_path(Some(path));
    assert_eq!(left_edge(&mut workbench, 80, 24), None);
    assert!(left_edge(&mut workbench, 160, 40).is_some_and(|gap| gap > 0));
}

#[test]
fn a_long_notice_is_shortened_to_leave_room_for_the_position() {
    let (_dir, mut workbench) = workbench_with_file("one\ntwo\n");
    for text in [
        "The text changed meanwhile, nothing applied",
        "没能存盘：磁盘已经满了，请先清理一下再试",
    ] {
        workbench.dispatch_kernel(KernelAction::ShowInfo(text.to_string()));
        for width in 24..40 {
            let row = screen(&mut workbench, width, 10).pop().unwrap();
            let (notice, position) = row.split_once('…').expect(&row);
            // 宽字符后面那一格是空的。
            let shown = notice.replace(' ', "");
            assert!(
                shown.len() > 6 && text.replace(' ', "").starts_with(&shown),
                "{row}"
            );
            assert_eq!(position.trim(), "1:1", "{row}");
        }
        let row = screen(&mut workbench, 100, 10).pop().unwrap();
        assert!(
            row.replace(' ', "").contains(&text.replace(' ', "")),
            "{row}"
        );
    }
}

fn workbench_with_rust_file(content: &str) -> (tempfile::TempDir, Workbench) {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: dir.path().join("a.rs"),
        content: content.to_string(),
    });
    (dir, workbench)
}

#[test]
fn outline_click_jumps_to_the_symbol_and_focuses_the_editor() {
    let (_dir, mut workbench) =
        workbench_with_rust_file("struct Alpha;\n\nimpl Alpha {\n    fn beta(&self) {}\n}\n");
    let rows = screen(&mut workbench, 120, 30);
    let beta = find_on_screen(&rows, "ƒ beta").expect("beta in outline");
    click(&mut workbench, beta);
    assert_eq!(
        workbench.active_editor_tab().unwrap().buffer.cursor(),
        (3, 4)
    );
    assert_eq!(workbench.state().ui.focus, FocusTarget::Editor);

    workbench.run_command(Command::ToggleOutline);
    let rows = screen(&mut workbench, 120, 30);
    assert_eq!(find_on_screen(&rows, "OUTLINE"), None);
    assert_eq!(workbench.frame_layout.outline_list_area, None);
}

#[test]
fn outline_updates_after_typing_stops() {
    let (_dir, mut workbench) = workbench_with_rust_file("fn one() {}\n");
    let _ = screen(&mut workbench, 120, 30);
    paste(&mut workbench, "fn zero() {}\n");
    let _ = workbench.tick();
    assert_eq!(workbench.outline.items().len(), 1, "还在输入，先不更新");

    std::thread::sleep(super::OUTLINE_IDLE_DELAY + Duration::from_millis(20));
    let _ = workbench.tick();
    let names: Vec<_> = workbench.outline.items().iter().map(|i| &i.name).collect();
    assert_eq!(names, ["zero", "one"]);
}

#[test]
fn references_overlay_shows_code_around_the_selected_location() {
    use crate::kernel::LocationItem;

    let (dir, mut workbench) = workbench_with_rust_file("fn main() {}\n");
    let other = dir.path().join("other.rs");
    std::fs::write(&other, "// top\nfn target() { body(); }\n").unwrap();
    workbench.run_command(Command::LspReferences);
    workbench.dispatch_kernel(KernelAction::LspReferences {
        items: vec![LocationItem {
            path: other,
            line: 1,
            column: 3,
        }],
    });
    let rows = screen(&mut workbench, 160, 40);
    assert!(find_on_screen(&rows, "References").is_some());
    assert!(find_on_screen(&rows, "2 fn target() { body(); }").is_some());

    // 窄屏没有预览，列表仍然可用。
    let rows = screen(&mut workbench, 80, 24);
    assert!(find_on_screen(&rows, "other.rs:2:4").is_some());
    assert_eq!(find_on_screen(&rows, "body();"), None);
}

#[test]
fn reload_settings_command_asks_for_the_terminal_colors_once() {
    let (_dir, mut workbench) = workbench_with_file("");
    assert!(!workbench.take_palette_refresh_request());
    workbench.run_command(Command::ReloadSettings);
    assert!(workbench.take_palette_refresh_request());
    assert!(!workbench.take_palette_refresh_request());
}

#[test]
fn diagnostics_show_in_the_editor_the_file_list_and_the_popup() {
    use crate::kernel::{ProblemItem, ProblemRange, ProblemSeverity};

    let (dir, mut workbench) = workbench_with_file("let good = 1;\nlet broken = nope;\n");
    let path = dir.path().join("a.txt");
    workbench.dispatch_kernel(KernelAction::LspDiagnostics {
        path: path.clone(),
        items: vec![ProblemItem {
            path,
            range: ProblemRange {
                start_line: 1,
                start_col: 13,
                end_line: 1,
                end_col: 17,
            },
            severity: ProblemSeverity::Error,
            message: "cannot find value".to_string(),
            source: None,
        }],
    });

    let rows = screen(&mut workbench, 100, 20);
    assert!(find_on_screen(&rows, "nope;   ✕ cannot find value").is_some());
    let (_, y) = find_on_screen(&rows, "  a.txt").expect("file list row");
    assert!(
        rows[y as usize][..30].contains(" 1 "),
        "{}",
        rows[y as usize]
    );

    // F8 跳到问题处，F2 在悬浮窗里显示全文。
    let _ = press(&mut workbench, KeyCode::F(8));
    let cursor = workbench.active_editor_tab().unwrap().buffer.cursor();
    assert_eq!(cursor, (1, 13));
    let _ = press(&mut workbench, KeyCode::F(2));
    let rows = screen(&mut workbench, 100, 20);
    assert!(find_on_screen(&rows, "error cannot find value").is_some());

    // 编辑后消息跟着代码走；离开该位置后悬浮窗消失。
    let _ = press(&mut workbench, KeyCode::Home);
    let _ = press(&mut workbench, KeyCode::Enter);
    let rows = screen(&mut workbench, 100, 20);
    let (_, y) = find_on_screen(&rows, "✕ cannot find value").unwrap();
    assert!(rows[y as usize].contains("3"), "{}", rows[y as usize]);
    assert!(find_on_screen(&rows, "error cannot find value").is_none());
}

#[test]
fn opening_a_file_shows_problems_reported_earlier() {
    use crate::kernel::{ProblemItem, ProblemRange, ProblemSeverity};

    let (dir, mut workbench) = workbench_with_file("one\n");
    let path = dir.path().join("b.txt");
    workbench.dispatch_kernel(KernelAction::LspDiagnostics {
        path: path.clone(),
        items: vec![ProblemItem {
            path: path.clone(),
            range: ProblemRange {
                start_line: 0,
                start_col: 0,
                end_line: 0,
                end_col: 3,
            },
            severity: ProblemSeverity::Warning,
            message: "stale".to_string(),
            source: None,
        }],
    });
    workbench.dispatch_editor(EditorAction::OpenFile {
        path,
        content: "two\n".to_string(),
    });
    let rows = screen(&mut workbench, 100, 20);
    assert!(find_on_screen(&rows, "two   ▲ stale").is_some());
}

#[test]
fn breadcrumbs_show_the_enclosing_symbols_and_jump_on_click() {
    let (_dir, mut workbench) = workbench_with_rust_file(
        "struct A;\nimpl A {\n    fn one() {}\n    fn two() {\n    }\n}\n",
    );
    workbench.dispatch_editor(EditorAction::GotoByteOffset {
        byte_offset: "struct A;\nimpl A {\n    fn one() {}\n    fn two() {".len(),
    });
    let rows = screen(&mut workbench, 100, 20);
    assert!(rows[1].contains("a.rs › ◇ A › ƒ two"), "{}", rows[1]);

    let (x, y) = find_on_screen(&rows[..2], "◇ A").unwrap();
    click(&mut workbench, (x + 2, y));
    let cursor = workbench.active_editor_tab().unwrap().buffer.cursor();
    assert_eq!(cursor.0, 1);

    // 窗口很矮时把这一行让给正文。
    let rows = screen(&mut workbench, 100, 10);
    assert!(!rows[1].contains("a.rs ›"), "{}", rows[1]);
}

/// 打开了一个文件、侧栏里有目录树的工作台，以及侧栏和编辑区里各一个位置。
fn workbench_with_tree() -> (ExplorerDrag, (u16, u16), (u16, u16)) {
    let mut app = ExplorerDrag::new(&[("src/a.txt", "a"), ("src/b.txt", "b")]);
    app.workbench.dispatch_editor(EditorAction::OpenFile {
        path: app.root.join("src/a.txt"),
        content: "first\nsecond\n".to_string(),
    });
    app.workbench.run_command(Command::FocusEditor);
    render_once(&mut app.workbench, 120, 40);
    let tree = app.row_of("src/b.txt");
    let area = app.workbench.frame_layout.editor_area.unwrap();
    (app, tree, (area.x + 20, area.y + 5))
}

#[test]
fn focus_follows_the_pointer_between_the_sidebar_and_the_editor() {
    let (mut app, tree, editor) = workbench_with_tree();
    let focus = |app: &ExplorerDrag| app.workbench.store.state().ui.focus;
    app.mouse(MouseEventKind::Moved, editor);
    app.mouse(MouseEventKind::Moved, tree);
    assert_eq!(focus(&app), FocusTarget::Explorer);
    app.mouse(MouseEventKind::Moved, editor);
    assert_eq!(focus(&app), FocusTarget::Editor);

    // 键盘换了焦点，指针在原来那边动一动不算进去。
    app.workbench.run_command(Command::FocusExplorer);
    app.mouse(MouseEventKind::Moved, (editor.0 + 1, editor.1));
    assert_eq!(focus(&app), FocusTarget::Explorer);
    app.mouse(MouseEventKind::ScrollDown, editor);
    assert_eq!(focus(&app), FocusTarget::Editor);

    // 从编辑区拖着选文字进了侧栏，焦点不变。
    app.mouse(MouseEventKind::Down(MouseButton::Left), editor);
    app.mouse(MouseEventKind::Drag(MouseButton::Left), tree);
    app.mouse(MouseEventKind::Up(MouseButton::Left), tree);
    assert_eq!(focus(&app), FocusTarget::Editor);
}

#[test]
fn typing_over_a_merely_hovered_tree_goes_to_the_editor() {
    let (mut app, tree, editor) = workbench_with_tree();
    let text = |app: &ExplorerDrag| {
        let tab = app.workbench.active_editor_tab().unwrap();
        tab.buffer.rope().to_string()
    };
    app.mouse(MouseEventKind::Moved, tree);
    press(&mut app.workbench, KeyCode::Down);
    assert_eq!(
        app.workbench.store.state().ui.focus,
        FocusTarget::Explorer,
        "arrows belong to the tree"
    );
    // 在文件树里，`d` 加回车是删除。
    press(&mut app.workbench, KeyCode::Char('d'));
    press(&mut app.workbench, KeyCode::Enter);
    assert!(app.workbench.store.state().ui.confirm_dialog.is_none());
    assert_eq!(text(&app), "d\nfirst\nsecond\n");

    app.mouse(MouseEventKind::Moved, editor);
    app.mouse(MouseEventKind::Moved, tree);
    let _ = app
        .workbench
        .handle_input(&InputEvent::Paste("pasted ".to_string()));
    assert_eq!(text(&app), "d\npasted first\nsecond\n");

    // 点过之后，文件树的单键命令照旧。
    app.mouse(MouseEventKind::Down(MouseButton::Left), tree);
    app.mouse(MouseEventKind::Up(MouseButton::Left), tree);
    press(&mut app.workbench, KeyCode::Char('d'));
    assert!(app.workbench.store.state().ui.confirm_dialog.is_some());
}

fn press_ctrl(app: &mut ExplorerDrag, ch: char) {
    let _ = app.workbench.handle_input(&InputEvent::Key(KeyEvent {
        code: KeyCode::Char(ch),
        modifiers: KeyModifiers::CONTROL,
        kind: KeyEventKind::Press,
    }));
}

fn click_on(app: &mut ExplorerDrag, path: &str) {
    let at = app.row_of(path);
    app.mouse(MouseEventKind::Down(MouseButton::Left), at);
    app.mouse(MouseEventKind::Up(MouseButton::Left), at);
}

#[test]
fn files_are_copied_cut_and_deleted_with_ctrl_keys() {
    let (mut app, ..) = workbench_with_tree();
    // 贴回原处就在旁边多一份，再贴一次又是一份。
    click_on(&mut app, "src/b.txt");
    press_ctrl(&mut app, 'c');
    assert!(has_notice(&app.workbench, "Copied src/b.txt"));
    for copy in ["src/b copy.txt", "src/b copy 2.txt"] {
        press_ctrl(&mut app, 'v');
        app.wait_for_copies(&[copy]);
    }
    // 文件夹贴在自己身上也是这样。
    click_on(&mut app, "src");
    press_ctrl(&mut app, 'c');
    press_ctrl(&mut app, 'v');
    app.wait_for_copies(&["b", "b copy", "b copy 2"].map(|name| format!("src copy/{name}.txt")));

    app.wait(|w| {
        let mut rows = w.store.state().explorer.rows.iter();
        rows.any(|row| row.name == "src copy")
    });

    // 剪切的文件贴回原处没有意义。
    render_once(&mut app.workbench, 120, 40);
    click_on(&mut app, "src/b.txt");
    press_ctrl(&mut app, 'x');
    press_ctrl(&mut app, 'v');
    click_on(&mut app, "src copy");
    press_ctrl(&mut app, 'v');
    assert!(app.workbench.store.state().ui.confirm_dialog.is_some());
    press(&mut app.workbench, KeyCode::Esc);
    assert_eq!(app.read("src/b.txt"), "b");

    // 删除先问一句。
    click_on(&mut app, "src/b.txt");
    press_ctrl(&mut app, 'd');
    assert_eq!(app.read("src/b.txt"), "b");
    press(&mut app.workbench, KeyCode::Enter);
    let deleted = app.root.join("src/b.txt");
    app.wait(|_| !deleted.exists());
}

#[test]
fn ctrl_keys_over_a_merely_hovered_tree_go_to_the_editor() {
    for ch in ['c', 'x', 'd', 'v'] {
        let (mut app, tree, _) = workbench_with_tree();
        click_on(&mut app, "src/b.txt");
        app.workbench.run_command(Command::FocusEditor);
        app.workbench.interaction.pointer_area = None;
        app.mouse(MouseEventKind::Moved, tree);
        press_ctrl(&mut app, ch);
        let ui = &app.workbench.store.state().ui;
        assert!(ui.confirm_dialog.is_none(), "{ch}");
        assert!(ui.notice.is_none(), "{ch}");
        assert_eq!(ui.focus, FocusTarget::Editor, "{ch}");
    }
}

#[test]
fn ctrl_n_creates_a_file_where_the_user_is_and_opens_it() {
    let (mut app, ..) = workbench_with_tree();
    let title = |app: &ExplorerDrag| app.workbench.store.state().ui.input_dialog.title.clone();
    let create = |app: &mut ExplorerDrag, name: &str| {
        press(
            &mut app.workbench,
            KeyCode::Char(name.chars().next().unwrap()),
        );
        press(&mut app.workbench, KeyCode::Enter);
    };
    let is_open = |workbench: &Workbench, path: &Path| {
        let tab = workbench.active_editor_tab();
        tab.is_some_and(|tab| tab.path.as_deref() == Some(path))
    };
    // 正在编辑 `src/a.txt`，新文件和它放在一起。
    press_ctrl(&mut app, 'n');
    assert_eq!(title(&app), "New File in src");
    create(&mut app, "x");
    let created = app.root.join("src/x");
    app.wait(|w| is_open(w, &created));
    assert_eq!(app.workbench.store.state().ui.focus, FocusTarget::Editor);

    // 快速打开和命令行让开。
    for opened_first in [Command::OpenFile, Command::OpenCommandLine] {
        app.workbench.run_command(opened_first);
        press_ctrl(&mut app, 'n');
        assert_eq!(title(&app), "New File in src");
        let ui = &app.workbench.store.state().ui;
        assert!(ui.overlay.active.is_none() && !ui.command_line.active);
        press(&mut app.workbench, KeyCode::Esc);
    }

    // 在文件树里点了根目录下的东西，就放在根目录。
    std::fs::write(app.root.join("top.txt"), "").unwrap();
    app.workbench
        .dispatch_kernel(KernelAction::ExplorerPathCreated {
            path: app.root.join("top.txt"),
            is_dir: false,
        });
    render_once(&mut app.workbench, 120, 40);
    click_on(&mut app, "top.txt");
    press_ctrl(&mut app, 'n');
    assert_eq!(title(&app), "New File");
    create(&mut app, "y");
    let created = app.root.join("y");
    app.wait(|w| is_open(w, &created));
}

#[test]
fn outline_and_breadcrumbs_follow_what_is_on_screen() {
    let (mut app, _, editor) = workbench_with_tree();
    let functions = (0..50).map(|i| format!("fn f{i}() {{\n    work();\n}}\n\n"));
    app.workbench.dispatch_editor(EditorAction::OpenFile {
        path: app.root.join("many.rs"),
        content: functions.collect(),
    });
    let mut line_in_view = |lines: isize| {
        app.workbench
            .dispatch_editor(EditorAction::Scroll { delta_lines: lines });
        render_once(&mut app.workbench, 120, 40);
        let tab = app.workbench.active_editor_tab().unwrap();
        (tab.line_in_view(), tab.viewport.line_offset)
    };
    assert_eq!(line_in_view(0).0, 0, "the cursor is on screen");
    for step in 0..4 {
        let (line, top) = line_in_view(if step == 0 { 100 } else { 1 });
        assert_eq!(top, 100 + step);
        assert!((top + 1..top + 20).contains(&line), "{line}");
        assert_ne!(line % 4, 3, "blank lines between functions do not count");
    }
    assert_eq!(line_in_view(-103).0, 0, "back at the cursor");
    app.mouse(MouseEventKind::Down(MouseButton::Left), editor);
    let tab = app.workbench.active_editor_tab().unwrap();
    assert_eq!(tab.line_in_view(), tab.buffer.cursor().0);
}

#[test]
fn the_function_header_stays_on_top_and_jumps_on_click() {
    let body = "    work();\n".repeat(60);
    let (_dir, mut workbench) = workbench_with_rust_file(&format!("fn long() {{\n{body}}}\n"));
    render_once(&mut workbench, 100, 30);
    let lines = 20;
    let scroll = |delta_lines| EditorAction::Scroll { delta_lines };
    workbench.dispatch_editor(scroll(lines));
    let rows = screen(&mut workbench, 100, 30);
    let (x, y) = find_on_screen(&rows, "fn long() {").expect("header is pinned");
    assert!(rows[y as usize].contains(" 1"), "with its own line number");
    assert!(
        rows[y as usize + 1].contains("22 "),
        "{}",
        rows[y as usize + 1]
    );

    click(&mut workbench, (x + 3, y));
    let tab = workbench.active_editor_tab().unwrap();
    assert_eq!(tab.buffer.cursor(), (0, 3));
    assert_eq!(tab.viewport.line_offset, 0);
}

#[test]
fn pictures_take_rows_below_their_line_in_markdown() {
    let dir = tempdir().unwrap();
    let picture = image::RgbImage::from_pixel(100, 80, image::Rgb([200, 30, 30]));
    picture.save(dir.path().join("a.png")).unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: dir.path().join("a.md"),
        content: "top\n![red](a.png)\nbelow\n![gone](b.png)\nend\n".to_string(),
    });
    render_once(&mut workbench, 100, 30);
    let mut rows = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while find_on_screen(&rows, "▀").is_none() || find_on_screen(&rows, "Cannot show").is_none() {
        assert!(Instant::now() < deadline, "{rows:#?}");
        std::thread::sleep(Duration::from_millis(5));
        workbench.poll_background();
        rows = screen(&mut workbench, 100, 30);
    }
    let row_of = |text| find_on_screen(&rows, text).expect(text).1;
    let caption = row_of("red");
    // 100 × 80 像素放大一倍，每格 10 × 20 像素。
    assert_eq!(row_of("▀"), caption + 1);
    assert_eq!(row_of("below"), caption + 9);
    assert_eq!(row_of("Cannot show"), row_of("gone") + 1);
    assert_eq!(row_of("end"), row_of("gone") + 2);

    // 点图片等于点它那一行，点下面的文字不会错位。
    let (x, y) = find_on_screen(&rows, "below").unwrap();
    click(&mut workbench, (x + 2, y));
    assert_eq!(
        workbench.active_editor_tab().unwrap().buffer.cursor(),
        (2, 2)
    );
    click(&mut workbench, (x + 2, y - 3));
    assert_eq!(
        workbench.active_editor_tab().unwrap().buffer.cursor(),
        (1, 0)
    );
    let rows = screen(&mut workbench, 100, 30);
    let (_, source) = find_on_screen(&rows, "![red](a.png)").expect("source at the cursor");
    assert_eq!(source, caption, "nothing moves when the cursor gets there");
}

#[test]
fn formulas_cover_their_source_until_the_cursor_gets_there() {
    let dir = tempdir().unwrap();
    let (runtime, _rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir.path(), runtime).unwrap();
    workbench.dispatch_editor(EditorAction::OpenFile {
        path: dir.path().join("a.md"),
        content: "top\n$$\\frac{a+b}{c}$$\nso $x^2$\n$$\n\\frac{a}{b\n$$\n".to_string(),
    });
    let rows = screen(&mut workbench, 100, 30);
    let row_of = |rows: &[String], text| find_on_screen(rows, text).expect(text).1;
    // 一行原文，三行公式，下面空出两行。
    let top = row_of(&rows, "top");
    assert_eq!(row_of(&rows, "a + b"), top + 1);
    assert_eq!(row_of(&rows, "─────"), top + 2);
    assert_eq!(row_of(&rows, "so x²"), top + 4);
    assert_eq!(find_on_screen(&rows, "frac{a+b}"), None);
    let (error, y) = find_on_screen(&rows, "Unexpected").expect("what is wrong");
    assert_eq!(y, top + 7, "after the last row of the formula");
    assert!(rows[y as usize][..error as usize].contains("$$"));

    // 点公式就回到原文，公式挪到原文下面。
    click(&mut workbench, find_on_screen(&rows, "a + b").unwrap());
    let rows = screen(&mut workbench, 100, 30);
    assert_eq!(row_of(&rows, "$$\\frac{a+b}{c}$$"), top + 1);
    assert_eq!(row_of(&rows, "a + b"), top + 2);
    assert_eq!(row_of(&rows, "so x²"), top + 5);

    // 写到一半时留着上一次的样子。
    let (x, y) = find_on_screen(&rows, "\\frac{a+b}").unwrap();
    click(&mut workbench, (x, y));
    workbench.dispatch_editor(EditorAction::InsertText {
        text: "\\frac{".to_string(),
    });
    let rows = screen(&mut workbench, 100, 30);
    assert_eq!(row_of(&rows, "Unexpected"), top + 1);
    assert_eq!(row_of(&rows, "a + b"), top + 2);
    assert_eq!(row_of(&rows, "so x²"), top + 5);
}

/// 打开审阅，等它读好。
fn open_review(test: &crate::test_support::TestRepo) -> (Workbench, mpsc::Receiver<AppMessage>) {
    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(&test.root, runtime).unwrap();
    let long = Duration::from_secs(10);
    drive_until(&mut workbench, &rx, long, |w| w.git.repo().is_some());
    render_once(&mut workbench, 160, 40);
    workbench.run_command(Command::ReviewChanges);
    drive_until(&mut workbench, &rx, long, |w| w.review.is_loaded);
    (workbench, rx)
}

#[test]
fn pasting_over_the_review_goes_to_what_is_on_top() {
    let test = crate::test_support::TestRepo::with_files(&[("a.txt", "a\n")]);
    test.write("a.txt", "b\n");
    let (mut workbench, _rx) = open_review(&test);
    paste(&mut workbench, "ignored");
    workbench.run_command(Command::OpenCommandLine);
    paste(&mut workbench, "reload\n");
    assert_eq!(workbench.store.state().ui.command_line.input, "reload");
    assert!(workbench.review.is_open);
}

#[test]
fn the_cursor_is_hidden_while_a_question_is_asked() {
    let (_dir, mut workbench) = workbench_with_file("text");
    paste(&mut workbench, "new ");
    let cursor = |workbench: &mut Workbench| {
        let mut backend = TestBackend::new(80, 24);
        workbench.render(&mut backend, Rect::new(0, 0, 80, 24));
        backend.cursor()
    };
    assert!(cursor(&mut workbench).is_some());
    workbench.run_command(Command::CloseTab);
    assert!(workbench.store.state().ui.confirm_dialog.is_some());
    assert_eq!(cursor(&mut workbench), None);
    press(&mut workbench, KeyCode::Esc);
    assert!(cursor(&mut workbench).is_some());
}

#[test]
fn review_reverts_one_change_and_undoes_it() {
    use crate::test_support::TestRepo;
    let (old, new) = ("a\nb\nc\nd\ne\nf\ng\nh\ni\n", "a\nB\nc\nd\ne\nf\ng\nH\ni\n");
    let test = TestRepo::with_files(&[("one.txt", old), ("gone.sh", "echo\n")]);
    test.write("one.txt", new);
    std::fs::remove_file(test.root.join("gone.sh")).unwrap();
    let (mut workbench, rx) = open_review(&test);
    let long = Duration::from_secs(10);

    let rows = screen(&mut workbench, 160, 40);
    assert!(rows[0].contains("2 files"), "{rows:?}");
    let (x, y) = find_on_screen(&rows, "Revert").unwrap();
    assert!(rows[y as usize].contains("echo"), "the first change");
    workbench.handle_input(&mouse(MouseEventKind::Down(MouseButton::Left), x + 1, y));
    assert_eq!(test.read("gone.sh"), "echo\n");
    drive_until(&mut workbench, &rx, long, |w| w.review.files().count() == 1);

    // 剩下的文件没有打开过：先打开，撤回当前这处，再存盘。
    press(&mut workbench, KeyCode::Char('n'));
    press(&mut workbench, KeyCode::Char('r'));
    let reverted = new.replace('H', "h");
    drive_until(&mut workbench, &rx, long, |_| {
        test.read("one.txt") == reverted
    });
    press(&mut workbench, KeyCode::Char('u'));
    drive_until(&mut workbench, &rx, long, |w| {
        active_text(w) == new && w.active_editor_tab().is_some_and(|tab| !tab.dirty)
    });

    press(&mut workbench, KeyCode::Enter);
    assert!(!workbench.review.is_open);
    assert_eq!(workbench.store.state().ui.focus, FocusTarget::Editor);
}

#[test]
fn review_reverts_exactly_even_without_a_final_newline() {
    use crate::test_support::TestRepo;
    let test = TestRepo::with_files(&[("one.txt", "a\nb")]);
    test.write("one.txt", "a\nB");
    let (mut workbench, rx) = open_review(&test);
    let long = Duration::from_secs(10);
    let has_saved = |w: &Workbench, text: &str| {
        let tab = w.active_editor_tab();
        tab.is_some_and(|tab| !tab.dirty && tab.buffer.text() == text)
    };
    press(&mut workbench, KeyCode::Char('r'));
    drive_until(&mut workbench, &rx, long, |w| has_saved(w, "a\nb"));
    assert_eq!(test.read("one.txt"), "a\nb");
    press(&mut workbench, KeyCode::Char('u'));
    drive_until(&mut workbench, &rx, long, |w| has_saved(w, "a\nB"));
    assert_eq!(test.read("one.txt"), "a\nB");
}

#[test]
fn review_leaves_a_file_that_changed_meanwhile_alone() {
    use crate::test_support::TestRepo;
    let test = TestRepo::with_files(&[("one.txt", "a\nb\n")]);
    test.write("one.txt", "a\nB\n");
    let (mut workbench, rx) = open_review(&test);
    test.write("one.txt", "new\na\nB\n");
    press(&mut workbench, KeyCode::Char('r'));
    let long = Duration::from_secs(10);
    drive_until(&mut workbench, &rx, long, |w| {
        has_notice(w, "This file has just changed")
    });
    assert_eq!(test.read("one.txt"), "new\na\nB\n");
}

#[test]
fn review_shows_unsaved_edits_and_keeps_its_place() {
    use crate::test_support::TestRepo;
    let test = TestRepo::with_files(&[("one.txt", "a\n"), ("two.txt", "a\n")]);
    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(&test.root, runtime).unwrap();
    let long = Duration::from_secs(10);
    drive_until(&mut workbench, &rx, long, |w| w.git.repo().is_some());
    workbench.open_file(test.root.join("two.txt"));
    drive_until(&mut workbench, &rx, long, |w| {
        w.active_editor_tab().is_some()
    });
    workbench.run_command(Command::InsertChar('x'));

    workbench.run_command(Command::ReviewChanges);
    drive_until(&mut workbench, &rx, long, |w| w.review.is_loaded);
    let rows = screen(&mut workbench, 160, 20);
    assert!(
        rows[1].contains("two.txt") && rows[1].contains("unsaved"),
        "{rows:?}"
    );

    // 前面又多出一个改过的文件，正在看的还是原来那处。
    test.write("one.txt", "b\n");
    workbench.review.refresh_soon();
    drive_until(&mut workbench, &rx, long, |w| w.review.files().count() == 2);
    assert_eq!(workbench.review.current, Some((1, 0)));
}

/// 打开审阅，里面这些文件各有一处改动。
fn review_of(names: &[&str]) -> (crate::test_support::TestRepo, Workbench) {
    let files: Vec<_> = names.iter().map(|name| (*name, "old\n")).collect();
    let test = crate::test_support::TestRepo::with_files(&files);
    for name in names {
        test.write(name, "new\n");
    }
    let (workbench, _rx) = open_review(&test);
    (test, workbench)
}

#[test]
fn a_collapsed_change_is_shown_before_it_can_be_reverted() {
    let (test, mut workbench) = review_of(&["a.txt", "b.txt", "c.txt"]);
    render_once(&mut workbench, 160, 40);
    workbench.review.toggle_file(1);
    workbench.review.show_file(1);
    press(&mut workbench, KeyCode::Char('n'));
    assert_eq!(workbench.review.current, Some((2, 0)));
    workbench.review.show_file(1);
    press(&mut workbench, KeyCode::Char('p'));
    assert_eq!(workbench.review.current, Some((0, 0)));

    workbench.review.show_file(1);
    let is_shown = |w: &Workbench| w.review.rows.iter().any(|row| row.hunk() == Some((1, 0)));
    assert!(!is_shown(&workbench));
    press(&mut workbench, KeyCode::Char('r'));
    assert!(is_shown(&workbench));
    assert_eq!(workbench.review.current, Some((1, 0)));
    assert!(workbench.active_editor_tab().is_none(), "nothing reverted");
    assert_eq!(test.read("b.txt"), "new\n");
}

#[test]
fn the_review_scrolls_sideways_with_the_side_wheel_or_shift() {
    let (_test, mut workbench) = review_of(&["a.txt"]);
    let (none, shift) = (KeyModifiers::NONE, KeyModifiers::SHIFT);
    let mut scroll = |kind, modifiers| {
        let _ = workbench.handle_input(&mouse_with_modifiers(kind, 10, 5, modifiers));
        workbench.review.skip
    };
    assert_eq!(scroll(MouseEventKind::ScrollRight, none), 4);
    assert_eq!(scroll(MouseEventKind::ScrollDown, shift), 8);
    assert_eq!(scroll(MouseEventKind::ScrollDown, none), 8);
    assert_eq!(scroll(MouseEventKind::ScrollLeft, none), 4);
    assert_eq!(scroll(MouseEventKind::ScrollUp, shift), 0);
}

#[test]
fn an_open_list_does_not_cover_the_review() {
    let (_test, mut workbench) = review_of(&["a.txt"]);
    press(&mut workbench, KeyCode::Esc);
    assert!(!workbench.review.is_open);
    workbench.run_command(Command::OpenDiagnostics);
    assert!(workbench.store.state().ui.overlay.is_visible());
    workbench.run_command(Command::ReviewChanges);
    assert!(!workbench.store.state().ui.overlay.is_visible());
    assert!(workbench.review.is_open);
    press(&mut workbench, KeyCode::Esc);
    assert!(!workbench.review.is_open);
}

#[test]
fn opening_something_from_a_list_over_the_review_closes_the_review() {
    let (test, mut workbench) = review_of(&["a.txt"]);
    workbench.run_command(Command::OpenFile);
    let files = vec!["a.txt".to_string()];
    workbench.dispatch_kernel(KernelAction::FilesListed(files));
    assert!(workbench.review.is_open);
    workbench.run_command(Command::SearchResultsOpenSelected);
    assert!(!workbench.review.is_open);
    drop(test);
}

#[test]
fn a_change_taller_than_the_screen_keeps_its_buttons() {
    use crate::test_support::TestRepo;
    let test = TestRepo::with_files(&[("a.txt", "")]);
    let long: String = (0..100).map(|line| format!("line {line}\n")).collect();
    test.write("long.txt", &long);
    let (mut workbench, _rx) = open_review(&test);
    render_once(&mut workbench, 160, 30);
    workbench.review.scroll_by(30);
    let rows = screen(&mut workbench, 160, 30);
    let body = workbench.frame_layout.review_body.unwrap();
    let (x, y) = find_on_screen(&rows, " Open ").expect("the button");
    assert_eq!(y, body.y + 1);

    click(&mut workbench, (x + 1, y + 1));
    assert!(workbench.review.is_open, "no button there");
    click(&mut workbench, (x + 1, y));
    assert!(!workbench.review.is_open);
}

#[test]
fn dragging_out_of_the_text_still_ends_where_the_button_is_released() {
    let code = "struct Alpha;\n\nimpl Alpha {\n    fn beta(&self) {}\n}\n".repeat(30);
    let (_dir, mut workbench) = workbench_with_rust_file(&code);
    let rows = screen(&mut workbench, 120, 30);
    let (x, y) = find_on_screen(&rows, "fn beta").unwrap();
    let outline = workbench.frame_layout.outline_list_area.unwrap();
    assert!(outline.x < x && (outline.y..outline.bottom()).contains(&(y + 1)));
    let left = MouseButton::Left;
    workbench.handle_input(&mouse(MouseEventKind::Down(left), x + 3, y));
    workbench.handle_input(&mouse(MouseEventKind::Drag(left), outline.x, y + 1));
    let tab = workbench.active_editor_tab().unwrap();
    let selection = tab.buffer.selection().expect("still selecting");
    assert_eq!(selection.cursor(), (4, 0));
    workbench.handle_input(&mouse(MouseEventKind::Up(left), outline.x, y + 1));
    assert!(!workbench.interaction.is_dragging_in_editor());

    // 滚动条也一样。
    workbench.interaction.editor_scrollbar_drag = Some(0);
    workbench.handle_input(&mouse(MouseEventKind::Up(left), outline.x, y + 1));
    assert_eq!(workbench.interaction.editor_scrollbar_drag, None);
}

/// 打开着这些文件，最后一个在前面。
fn with_files(dir: &Path, files: &[(&str, &str)]) -> (Workbench, mpsc::Receiver<AppMessage>) {
    let (runtime, rx) = create_test_runtime();
    let mut workbench = Workbench::new(dir, runtime).unwrap();
    for (name, content) in files {
        workbench.dispatch_editor(EditorAction::OpenFile {
            path: dir.join(name),
            content: content.to_string(),
        });
    }
    workbench.run_command(Command::FocusEditor);
    (workbench, rx)
}

#[test]
fn keys_over_a_picture_or_the_review_do_not_edit_the_file_behind() {
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.txt", "abc")]);
    let key = |code, modifiers| {
        InputEvent::Key(KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
        })
    };
    let (none, shift, alt) = (KeyModifiers::NONE, KeyModifiers::SHIFT, KeyModifiers::ALT);
    let erasing = [
        key(KeyCode::Backspace, none),
        key(KeyCode::Delete, none),
        key(KeyCode::Backspace, alt),
    ];
    let typing = [
        key(KeyCode::Char('A'), shift),
        key(KeyCode::Enter, shift),
        key(KeyCode::Tab, none),
        key(KeyCode::BackTab, shift),
    ];
    workbench.pictures.viewing = Some(dir.path().join("a.png"));
    for event in erasing.iter().chain(&typing) {
        workbench.handle_input(event);
        assert!(workbench.pictures.viewing.is_some(), "{event:?}");
        assert_eq!(active_text(&workbench), "abc", "{event:?}");
    }
    // 别的快捷键照常收起它，再生效。
    workbench.handle_input(&key(KeyCode::Char('p'), KeyModifiers::CONTROL));
    assert!(workbench.pictures.viewing.is_none());
    assert_eq!(
        workbench.store.state().ui.overlay.active,
        Some(OverlayKind::Files)
    );
    workbench.handle_input(&key(KeyCode::Esc, none));

    workbench.review.is_open = true;
    for event in &erasing {
        workbench.handle_input(event);
        assert!(workbench.review.is_open, "{event:?}");
        assert_eq!(active_text(&workbench), "abc", "{event:?}");
    }
}

#[test]
fn tabs_can_be_reordered_while_the_sidebar_is_hidden() {
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.txt", "a"), ("b.txt", "b")]);
    if workbench.store.state().ui.sidebar_visible {
        workbench.run_command(Command::ToggleSidebar);
    }
    render_once(&mut workbench, 120, 40);
    let tabs = |workbench: &Workbench| {
        let nodes = workbench.ui_tree.nodes().iter();
        let tabs = nodes.filter(|node| matches!(node.kind, NodeKind::Tab { .. }));
        tabs.map(|node| node.rect).collect::<Vec<_>>()
    };
    let [first, second] = tabs(&workbench)[..] else {
        panic!("expected two tabs");
    };
    let left = MouseButton::Left;
    let mut send = |kind, x| {
        workbench.handle_input(&mouse(kind, x, first.y));
        render_once(&mut workbench, 120, 40);
    };
    send(MouseEventKind::Down(left), first.x + 1);
    send(MouseEventKind::Drag(left), first.x + 4);
    send(MouseEventKind::Drag(left), second.right() - 1);
    send(MouseEventKind::Up(left), second.right() - 1);
    let titles = workbench.store.state().editor.pane.tabs.iter();
    let titles: Vec<_> = titles.map(|tab| tab.title.as_str()).collect();
    assert_eq!(titles, ["b.txt", "a.txt"]);
}

#[test]
fn a_covered_hover_popup_neither_opens_nor_takes_the_wheel() {
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.rs", "fn main() {}\n")]);
    workbench.dispatch_kernel(KernelAction::LspHover {
        session: 1,
        section: crate::kernel::state::HoverSection::Description,
        blocks: vec![crate::kernel::services::ports::LspHoverBlock::Markdown(
            "docs".to_string(),
        )],
    });
    workbench.ui.hover_popup.last_anchor = Some((40, 5));
    render_once(&mut workbench, 120, 40);
    let shows_popup = |workbench: &Workbench| {
        let viewport = &workbench.ui.hover_popup.viewport;
        (0..40).any(|y| (0..120).any(|x| viewport.contains(x, y)))
    };
    assert!(shows_popup(&workbench));
    workbench.review.is_open = true;
    render_once(&mut workbench, 120, 40);
    assert!(!shows_popup(&workbench));
}

#[test]
fn clicking_in_the_hover_popup_keeps_it_open_only_on_links() {
    use crate::kernel::editor::{CodeLine, TypeName};
    use crate::kernel::symbol_card::{SymbolCard, SymbolQuestions};
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.rs", "fn main() {}\n")]);
    let path = dir.path().join("a.rs");
    let show = |workbench: &mut Workbench, session, name: &str| {
        workbench.dispatch_kernel(KernelAction::LspHoverCard {
            session,
            path: path.clone(),
            card: SymbolCard {
                name: name.to_string(),
                path: path.clone(),
                signature: vec![CodeLine {
                    text: format!("{name}: Entry"),
                    type_names: vec![TypeName {
                        range: name.len() + 2..name.len() + 7,
                        at: 0,
                    }],
                    ..Default::default()
                }],
                place: "a.rs:1".to_string(),
                ..Default::default()
            },
            questions: SymbolQuestions::default(),
        });
        workbench.ui.hover_popup.last_anchor = Some((40, 5));
        render_once(workbench, 120, 40);
    };
    let popup = |workbench: &Workbench| {
        let viewport = &workbench.ui.hover_popup.viewport;
        let cells = (0..40).flat_map(|y| (0..120).map(move |x| (x, y)));
        let inside: Vec<_> = cells.filter(|(x, y)| viewport.contains(*x, *y)).collect();
        inside.first().copied().zip(inside.last().copied())
    };
    let send = |workbench: &mut Workbench, kind, (x, y): (u16, u16)| {
        workbench.handle_input(&mouse(kind, x, y));
        render_once(workbench, 120, 40);
    };
    let left = MouseButton::Left;
    let click = |workbench: &mut Workbench, at| {
        send(workbench, MouseEventKind::Down(left), at);
        send(workbench, MouseEventKind::Up(left), at);
    };

    show(&mut workbench, 1, "a_long_field_name");
    let (start, end) = popup(&workbench).expect("a popup");
    let entry = (start.0 + 1 + 19, start.1 + 1);
    click(&mut workbench, entry);
    let hover = &workbench.store.state().ui.hover;
    assert_eq!(hover.following.as_deref(), Some("Entry"));
    assert_eq!(popup(&workbench), Some((start, end)));

    // 里面那层短得多，窗口也不变小，鼠标还在里面。
    show(&mut workbench, 5, "e");
    assert_eq!(workbench.store.state().ui.hover.trail.len(), 1);
    let (now, later) = popup(&workbench).unwrap();
    assert!(now == start && later.0 >= end.0 && later.1 >= end.1);
    // 点偏了不关；点第一行退回去。
    click(&mut workbench, (start.0 + 1, later.1));
    assert_eq!(workbench.store.state().ui.hover.trail.len(), 1);
    click(&mut workbench, (start.0 + 2, start.1 + 1));
    let hover = &workbench.store.state().ui.hover;
    assert!(hover.trail.is_empty() && hover.is_active());

    // 还没点进去时，点空处和以前一样：关掉，点到下面的代码上。
    click(&mut workbench, (start.0 + 1, start.1 + 1));
    assert!(popup(&workbench).is_none());
    assert!(workbench.ui.hover_popup.shown.is_none());
}

#[test]
fn a_long_hover_popup_is_scrolled_with_the_wheel_or_its_scrollbar() {
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.rs", "fn main() {}\n")]);
    let lines: Vec<String> = (0..90).map(|line| format!("line {line}\n\n")).collect();
    workbench.dispatch_kernel(KernelAction::LspHover {
        session: 1,
        section: crate::kernel::state::HoverSection::Description,
        blocks: vec![crate::kernel::services::ports::LspHoverBlock::Markdown(
            lines.concat(),
        )],
    });
    workbench.ui.hover_popup.last_anchor = Some((40, 5));
    render_once(&mut workbench, 120, 40);
    let (x, track, thumb) = workbench.ui.hover_popup.viewport.scrollbar().unwrap();
    let send = |workbench: &mut Workbench, kind, x, y| {
        workbench.handle_input(&mouse(kind, x, y));
        render_once(workbench, 120, 40);
        assert!(workbench.store.state().ui.hover.is_active());
        workbench.ui.hover_popup.viewport.scrollbar().unwrap().2
    };
    let wheeled = send(
        &mut workbench,
        MouseEventKind::ScrollDown,
        x - 2,
        track.start,
    );
    assert!(wheeled.start >= thumb.start);
    // 拖着拖着偏到了窗口外面，也接着拖；松开以后窗口还在。
    let left = MouseButton::Left;
    send(&mut workbench, MouseEventKind::Down(left), x, track.start);
    let end = send(
        &mut workbench,
        MouseEventKind::Drag(left),
        x + 9,
        track.end + 3,
    );
    assert_eq!(end.end, track.end);
    send(
        &mut workbench,
        MouseEventKind::Up(left),
        x + 9,
        track.end + 3,
    );
    let start = send(&mut workbench, MouseEventKind::Moved, x - 3, track.start);
    assert_eq!(start, end);
}

#[test]
fn the_mouse_can_travel_from_a_word_into_its_hover_popup() {
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.rs", "let entries = open();\n\n")]);
    render_once(&mut workbench, 120, 40);
    let layout = workbench.editor_pane_layout().unwrap();
    // `entries` 从第 4 列到第 10 列，停在中间。
    let (left, row) = (layout.content_area.x, layout.content_area.y);
    let word = (left + 7, row);
    let go = |workbench: &mut Workbench, (x, y): (u16, u16)| {
        workbench.handle_input(&mouse(MouseEventKind::Moved, x, y));
        workbench.tick();
        render_once(workbench, 120, 40);
        workbench.store.state().ui.hover.is_active()
    };
    let show = |workbench: &mut Workbench| {
        go(workbench, word);
        workbench.ui.hover_popup.last_anchor = Some(word);
        workbench.dispatch_kernel(KernelAction::LspHover {
            session: 1,
            section: crate::kernel::state::HoverSection::Description,
            blocks: vec![crate::kernel::services::ports::LspHoverBlock::Markdown(
                "docs\n\nand more docs".to_string(),
            )],
        });
        render_once(workbench, 120, 40);
    };
    let wait = |workbench: &mut Workbench| {
        if let Some(approach) = &mut workbench.ui.hover_popup.approach {
            approach.until = approach.until.map(|_| Instant::now());
        }
        workbench.tick();
        workbench.store.state().ui.hover.is_active()
    };

    // 在单词上怎么动、停多久都不关。
    show(&mut workbench);
    for x in [6, 5, 4, 8, 10] {
        assert!(go(&mut workbench, (left + x, row)));
        assert!(wait(&mut workbench), "column {x}");
    }
    // 斜着移到窗口里，经过的格子不关它；进去以后停多久都不关。
    for at in [
        (left + 11, row),
        (left + 12, row),
        (left + 12, row + 1),
        (left + 13, row + 2),
    ] {
        assert!(go(&mut workbench, at), "{at:?}");
    }
    assert!(wait(&mut workbench));
    // 进去过以后，一移出来就关，回到单词上也一样。
    assert!(!go(&mut workbench, (left + 9, row)));

    // 从单词靠左的一头斜着往窗口移，也到得了。
    show(&mut workbench);
    assert!(go(&mut workbench, (left + 4, row)));
    assert!(go(&mut workbench, (left + 5, row + 1)));
    assert!(go(&mut workbench, (left + 7, row + 1)));
    assert!(!go(&mut workbench, (left + 60, row + 1)));

    // 往别处走马上关。
    show(&mut workbench);
    assert!(go(&mut workbench, (left + 11, row)));
    assert!(!go(&mut workbench, (left + 40, row)));
    show(&mut workbench);
    assert!(!go(&mut workbench, (left + 7, row + 20)));

    // 往窗口移，半路停下来，等一会儿也关；一直在旁边晃不算靠近。
    show(&mut workbench);
    assert!(go(&mut workbench, (left + 11, row)));
    let until = workbench.ui.hover_popup.approach.unwrap().until;
    assert!(go(&mut workbench, (left + 12, row)));
    assert_eq!(workbench.ui.hover_popup.approach.unwrap().until, until);
    assert!(until.is_some() && !wait(&mut workbench));

    // 滚轮、按键照样马上关。
    show(&mut workbench);
    workbench.handle_input(&mouse(MouseEventKind::ScrollDown, left + 60, row + 20));
    assert!(!workbench.store.state().ui.hover.is_active());
}

#[test]
fn the_mouse_has_to_rest_on_a_word_before_the_hover_shows() {
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.rs", "let entries = open();\n")]);
    render_once(&mut workbench, 120, 40);
    let layout = workbench.editor_pane_layout().unwrap();
    let word = (layout.content_area.x + 7, layout.content_area.y);
    let asks_after = |workbench: &mut Workbench, rested: Duration| {
        workbench.handle_input(&mouse(MouseEventKind::Moved, word.0, word.1));
        workbench.last_input_at = Instant::now() - rested;
        workbench.tick();
        workbench.ui.hover_popup.last_request.is_some()
    };
    assert!(!asks_after(&mut workbench, Duration::from_millis(900)));
    assert!(asks_after(&mut workbench, Duration::from_millis(1000)));
    // 可以自己调。
    let mut config = workbench.store.state().editor.config.clone();
    config.lsp_hover.delay_ms = 300;
    workbench.dispatch_kernel(KernelAction::EditorConfigUpdated { config });
    assert!(!asks_after(&mut workbench, Duration::from_millis(200)));
    assert!(asks_after(&mut workbench, Duration::from_millis(300)));
}

#[test]
fn a_refresh_that_falls_due_elsewhere_waits_for_the_editor() {
    let dir = tempdir().unwrap();
    let (mut workbench, _rx) = with_files(dir.path(), &[("a.rs", "fn main() {}\n")]);
    workbench.lsp_sync.debounce.inlay_hints = Some(Instant::now());
    workbench.run_command(Command::FocusExplorer);
    workbench.tick();
    assert!(workbench.lsp_sync.debounce.inlay_hints.is_some());
    workbench.run_command(Command::FocusEditor);
    workbench.tick();
    assert!(workbench.lsp_sync.debounce.inlay_hints.is_none());
}
