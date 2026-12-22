use super::*;

#[test]
fn files_can_move_within_the_tree_or_open_in_the_editor() {
    let file = DragPayload::ExplorerNode { node_id: 3 };
    let onto = |target| drop_intent(file, target);

    assert_eq!(onto(NodeKind::EditorArea), Some(DropIntent::OpenFile));
    let moved = Some(DropIntent::MoveFile { node_id: 11 });
    assert_eq!(onto(NodeKind::ExplorerRow { node_id: 11 }), moved);
    assert_eq!(onto(NodeKind::ExplorerFolderDrop { node_id: 11 }), moved);
    assert_eq!(onto(NodeKind::TabBar), None);
}

#[test]
fn tabs_can_only_be_dropped_on_the_tab_bar() {
    let tab = DragPayload::Tab { tab_id: 7 };
    assert_eq!(
        drop_intent(tab, NodeKind::TabBar),
        Some(DropIntent::MoveTab)
    );
    assert_eq!(drop_intent(tab, NodeKind::ExplorerRow { node_id: 1 }), None);
}
