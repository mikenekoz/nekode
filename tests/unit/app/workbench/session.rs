use super::super::tests::{create_test_runtime, drive_until};
use super::*;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tempfile::{tempdir, TempDir};

use crate::kernel::services::adapters::AppMessage;

struct Project {
    dir: TempDir,
    storage: PathBuf,
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempdir().unwrap();
        for (name, content) in files {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        let storage = dir.path().join("cache/sessions.json");
        Self { dir, storage }
    }

    fn start(&self) -> (Workbench, Receiver<AppMessage>) {
        let (runtime, messages) = create_test_runtime();
        let workbench = Workbench::new(self.dir.path(), runtime).unwrap();
        (workbench, messages)
    }

    /// 重新打开这个文件夹，等上次的标签页都回来。
    fn reopen(&self) -> Workbench {
        let (mut workbench, messages) = self.start();
        workbench.restore_session_from(self.storage.clone());
        drive_until(&mut workbench, &messages, Duration::from_secs(5), |w| {
            w.remembers_session()
        });
        workbench
    }
}

fn open(workbench: &mut Workbench, name: &str, cursor: (usize, usize), top: usize) {
    let path = workbench.store.state().workspace_root.join(name);
    let content = std::fs::read_to_string(&path).unwrap();
    let pane = 0;
    workbench.dispatch_editor(EditorAction::OpenFile {
        pane,
        path,
        content,
    });
    workbench.dispatch_editor(EditorAction::RestoreView { pane, cursor, top });
}

/// 文件名、光标、最上面一行。
type Tab = (String, (usize, usize), usize);

/// 所有标签页，以及正看着第几个。
fn shown(workbench: &Workbench) -> (Vec<Tab>, usize) {
    let pane = &workbench.store.state().editor.panes[0];
    let tabs = pane.tabs.iter().map(|tab| {
        let top = tab.viewport.line_offset;
        (tab.title.clone(), tab.buffer.cursor(), top)
    });
    (tabs.collect(), pane.active)
}

#[test]
fn tabs_come_back_where_they_were() {
    let long = "line\n".repeat(200);
    let project = Project::new(&[("a.txt", &long), ("b.txt", &long), ("c.txt", "c")]);
    let mut workbench = project.reopen();
    assert_eq!(shown(&workbench).0, []);
    open(&mut workbench, "a.txt", (120, 3), 110);
    open(&mut workbench, "b.txt", (5, 1), 0);
    open(&mut workbench, "c.txt", (0, 1), 0);
    workbench.dispatch_editor(EditorAction::SetActiveTab { pane: 0, index: 1 });
    let before = shown(&workbench);
    workbench.save_for_next_time();

    let mut workbench = project.reopen();
    assert_eq!(shown(&workbench), before);
    // 画过一次之后，滚动位置还在原处。
    super::super::tests::render_once(&mut workbench, 100, 30);
    assert_eq!(shown(&workbench), before);
}

#[test]
fn deleted_and_shortened_files_do_not_get_in_the_way() {
    let long = "line\n".repeat(50);
    let project = Project::new(&[("a.txt", &long), ("b.txt", &long), ("c.txt", "c")]);
    let mut workbench = project.reopen();
    open(&mut workbench, "c.txt", (0, 0), 0);
    open(&mut workbench, "a.txt", (40, 4), 30);
    open(&mut workbench, "b.txt", (40, 4), 30);
    workbench.save_for_next_time();

    std::fs::remove_file(project.dir.path().join("b.txt")).unwrap();
    std::fs::write(project.dir.path().join("a.txt"), "x\nyz").unwrap();
    let (tabs, _) = shown(&project.reopen());
    let expected = [("c.txt", (0, 0), 0), ("a.txt", (1, 2), 1)];
    assert_eq!(tabs, expected.map(|(name, at, top)| (name.into(), at, top)));
}

#[test]
fn the_record_survives_runs_that_did_not_restore_it() {
    let project = Project::new(&[("a.txt", "a"), ("b.txt", "b")]);
    let mut workbench = project.reopen();
    open(&mut workbench, "a.txt", (0, 1), 0);
    workbench.save_for_next_time();
    let before = shown(&workbench);

    // 直接打开一个文件。
    let (mut workbench, _messages) = project.start();
    open(&mut workbench, "b.txt", (0, 0), 0);
    workbench.save_for_next_time();
    // 标签页还没读完就退出了。
    let (mut workbench, _messages) = project.start();
    workbench.restore_session_from(project.storage.clone());
    workbench.save_for_next_time();

    assert_eq!(shown(&project.reopen()), before);
    let other = SavedSession::load(&project.storage, Path::new("/elsewhere"));
    assert_eq!(other, SavedSession::default());
}
