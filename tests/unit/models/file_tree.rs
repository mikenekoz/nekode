use super::*;

/// `/root` 下面有 `dir/a` 和 `b`。
fn tree() -> (FileTree, NodeId, NodeId, NodeId) {
    let mut tree = FileTree::new(PathBuf::from("/root"));
    let root = tree.root();
    let b = tree.insert_child(root, "b".into(), NodeKind::File).unwrap();
    let dir = tree
        .insert_child(root, "dir".into(), NodeKind::Dir)
        .unwrap();
    let a = tree.insert_child(dir, "a".into(), NodeKind::File).unwrap();
    tree.expand(dir);
    (tree, dir, a, b)
}

fn rows(tree: &FileTree) -> Vec<(String, u16)> {
    let row = |row: FileTreeRow| (row.name.to_string_lossy().into_owned(), row.depth);
    tree.flatten_for_view().into_iter().map(row).collect()
}

#[test]
fn rows_show_expanded_directories_before_files() {
    let (mut tree, dir, ..) = tree();
    let row = |name: &str, depth| (name.to_string(), depth);
    assert_eq!(rows(&tree), [row("dir", 0), row("a", 1), row("b", 0)]);
    tree.collapse(dir);
    assert_eq!(rows(&tree), [row("dir", 0), row("b", 0)]);
}

#[test]
fn paths_and_nodes_convert_both_ways() {
    let (mut tree, dir, a, _) = tree();
    for (id, path) in [
        (tree.root(), "/root"),
        (dir, "/root/dir"),
        (a, "/root/dir/a"),
    ] {
        assert_eq!(tree.full_path(id), Some(PathBuf::from(path)));
        assert_eq!(tree.find_node_by_path(Path::new(path)), Some(id));
    }
    for unknown in ["/root/missing", "/root/b/a", "/elsewhere"] {
        assert_eq!(tree.find_node_by_path(Path::new(unknown)), None);
    }
    tree.delete(a);
    assert_eq!(tree.full_path(a), None);
}

#[test]
fn moving_renames_and_changes_the_parent() {
    let (mut tree, dir, _, b) = tree();
    assert!(tree.move_to(b, tree.root(), "c".into()));
    assert_eq!(tree.full_path(b), Some(PathBuf::from("/root/c")));
    assert!(tree.move_to(b, dir, "d".into()));
    assert_eq!(tree.full_path(b), Some(PathBuf::from("/root/dir/d")));
}

#[test]
fn a_failed_move_leaves_the_tree_alone() {
    let (mut tree, dir, a, b) = tree();
    let before = rows(&tree);
    assert!(!tree.move_to(b, dir, "a".into()), "name taken");
    assert!(!tree.move_to(dir, dir, "dir".into()), "into itself");
    assert!(!tree.move_to(b, a, "b".into()), "into a file");
    assert_eq!(rows(&tree), before);
}

#[test]
fn deleting_a_directory_selects_what_contained_it() {
    let (mut tree, dir, a, _) = tree();
    tree.set_selected(Some(a));
    assert!(tree.delete(dir));
    assert_eq!(tree.selected(), Some(tree.root()));
    assert_eq!(rows(&tree), [("b".to_string(), 0)]);
    assert!(!tree.delete(tree.root()));
}
