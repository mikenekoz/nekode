use super::super::Store;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::{Action, AppState, EditorAction};
use crate::models::FileTree;
use std::path::{Path, PathBuf};

fn store_with(files: &[(&str, &str)]) -> Store {
    let root = PathBuf::from("/ws");
    let tree = FileTree::new(root.clone());
    let mut store = Store::new(AppState::new(root, tree, EditorConfig::default()));
    for (name, content) in files {
        let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
            pane: 0,
            path: Path::new("/ws").join(name),
            content: content.to_string(),
        }));
    }
    store
}

fn rename(store: &mut Store, from: &str, to: &str) -> Vec<(String, String)> {
    let _ = store.dispatch(Action::ExplorerPathRenamed {
        from: Path::new("/ws").join(from),
        to: Path::new("/ws").join(to),
    });
    let tabs = store.state().editor.panes[0].tabs.iter();
    let tabs = tabs.map(|tab| (tab.title.clone(), tab.buffer.text()));
    tabs.collect()
}

fn pair(name: &str, text: &str) -> (String, String) {
    (name.to_string(), text.to_string())
}

#[test]
fn a_file_renamed_over_an_open_one_takes_its_place() {
    let mut store = store_with(&[("b.rs", "old"), ("a.rs", "new")]);
    assert_eq!(rename(&mut store, "a.rs", "b.rs"), [pair("b.rs", "new")]);

    let mut store = store_with(&[("y/m.rs", "old"), ("y/n.rs", "n"), ("x/m.rs", "new")]);
    let left = [pair("n.rs", "n"), pair("m.rs", "new")];
    assert_eq!(rename(&mut store, "x", "y"), left);

    // 别的程序先写临时文件再改名：打开着的还是那个文件，不能关。
    let mut store = store_with(&[("b.rs", "old")]);
    assert_eq!(rename(&mut store, "b.tmp", "b.rs"), [pair("b.rs", "old")]);
}

#[test]
fn an_unsaved_file_is_in_the_way_of_a_rename() {
    let mut store = store_with(&[("a.rs", "new"), ("b.rs", "old")]);
    let [a, b] = ["/ws/a.rs", "/ws/b.rs"].map(Path::new);
    assert_eq!(store.state().unsaved_in_the_way(a, b), None);
    let _ = store.dispatch(Action::RunCommand(crate::core::Command::InsertChar('x')));
    assert_eq!(store.state().unsaved_in_the_way(a, b), Some(b));
    assert_eq!(store.state().unsaved_in_the_way(b, a), None);
    // 没保存的留着，不会悄悄丢掉。
    let left = [pair("b.rs", "new"), pair("b.rs", "xold")];
    assert_eq!(rename(&mut store, "a.rs", "b.rs"), left);
}
