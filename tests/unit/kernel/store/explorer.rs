use super::super::Store;
use crate::core::Command;
use crate::kernel::services::ports::{DirEntryInfo, EditorConfig};
use crate::kernel::{Action, AppState, EditorAction, Effect};
use crate::models::{FileTree, NodeKind};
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

/// `names` 都是工作区里的文件，已经列在文件树里。
fn listed(names: &[&str]) -> Store {
    let root = PathBuf::from("/ws");
    let mut tree = FileTree::new(root.clone());
    for name in names {
        tree.insert_child(tree.root(), name.into(), NodeKind::File);
    }
    Store::new(AppState::new(root, tree, EditorConfig::default()))
}

fn open(store: &mut Store, name: &str) {
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: Path::new("/ws").join(name),
        content: String::new(),
    }));
}

#[test]
fn the_tree_follows_the_file_being_edited_however_it_was_reached() {
    let mut store = listed(&["a.rs", "b.rs"]);
    open(&mut store, "a.rs");
    open(&mut store, "b.rs");
    let is_selected = |store: &Store, name: &str| {
        let explorer = &store.state().explorer;
        explorer.selected() == explorer.node_id_for_path(&Path::new("/ws").join(name))
    };
    assert!(is_selected(&store, "b.rs"));
    let _ = store.dispatch(Action::RunCommand(Command::NextTab));
    assert!(is_selected(&store, "a.rs"));
    let path = PathBuf::from("/ws/b.rs");
    let _ = store.dispatch(Action::OpenAt { path, line: 0 });
    assert!(is_selected(&store, "b.rs"));

    // 只是改了名，编辑的还是同一个，选中的不动。
    let a = store
        .state()
        .explorer
        .node_id_for_path(Path::new("/ws/a.rs"));
    let row = store
        .state()
        .explorer
        .rows
        .iter()
        .position(|row| Some(row.id) == a);
    store.state.explorer.select_row(row.unwrap());
    rename(&mut store, "b.rs", "c.rs");
    assert!(is_selected(&store, "a.rs"));
}

#[test]
fn a_folder_that_changes_while_being_read_is_read_again() {
    let mut store = listed(&["old.rs"]);
    let root = PathBuf::from("/ws");
    let changed = || Action::ExplorerDirChanged { path: root.clone() };
    let loaded = |names: &[&str]| Action::DirLoaded {
        path: root.clone(),
        entries: names
            .iter()
            .map(|name| DirEntryInfo {
                name: name.to_string(),
                is_dir: false,
            })
            .collect(),
    };
    let reads = |store: &mut Store, action: Action| {
        let effects = store.dispatch(action).effects;
        let is_read = |effect: &Effect| matches!(effect, Effect::LoadDir(path) if *path == root);
        effects.iter().filter(|effect| is_read(effect)).count()
    };
    assert_eq!(reads(&mut store, changed()), 1);
    assert_eq!(reads(&mut store, changed()), 0, "already being read");
    assert_eq!(reads(&mut store, loaded(&["old.rs"])), 1);
    assert_eq!(reads(&mut store, loaded(&["old.rs", "new.rs"])), 0);

    // 文件一个个出现、消失也一样。
    assert_eq!(reads(&mut store, changed()), 1);
    let path = root.join("late.rs");
    reads(
        &mut store,
        Action::ExplorerPathCreated {
            path,
            is_dir: false,
        },
    );
    assert_eq!(reads(&mut store, loaded(&["old.rs"])), 1);
    reads(
        &mut store,
        Action::ExplorerPathDeleted {
            path: root.join("old.rs"),
        },
    );
    assert_eq!(reads(&mut store, loaded(&["old.rs", "late.rs"])), 1);

    // 根目录没读出来，下次变了再读。
    let _ = store.dispatch(Action::DirLoadError { path: root.clone() });
    assert_eq!(reads(&mut store, changed()), 1);
}

#[test]
fn a_copied_file_can_be_pasted_after_a_rename() {
    let mut store = listed(&["a.rs"]);
    open(&mut store, "a.rs");
    let pasted = |store: &mut Store, command: Command| {
        let _ = store.dispatch(Action::RunCommand(command));
        rename(store, "a.rs", "b.rs");
        let effects = store
            .dispatch(Action::RunCommand(Command::ExplorerPaste))
            .effects;
        rename(store, "b.rs", "a.rs");
        format!("{effects:?}")
    };
    let copied = pasted(&mut store, Command::ExplorerCopy);
    assert!(
        copied.contains("b.rs") && !copied.contains("a.rs"),
        "{copied}"
    );
    assert_eq!(pasted(&mut store, Command::ExplorerCut), "[]");
}
