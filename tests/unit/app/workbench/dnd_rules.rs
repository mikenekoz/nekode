use super::*;

#[test]
fn payload_for_source_maps_tab_and_explorer_row() {
    assert_eq!(
        drag_payload_for_source(crate::ui::core::tree::NodeKind::Tab {
            pane: 2,
            tab_id: 99,
        }),
        Some(crate::ui::core::input::DragPayload::Tab { tab_id: 99 })
    );

    assert_eq!(
        drag_payload_for_source(crate::ui::core::tree::NodeKind::ExplorerRow { node_id: 42 }),
        Some(crate::ui::core::input::DragPayload::ExplorerNode { node_id: 42 })
    );

    assert_eq!(
        drag_payload_for_source(crate::ui::core::tree::NodeKind::EditorArea { pane: 0 }),
        None
    );
}

#[test]
fn drop_intent_maps_supported_pairs() {
    let tab = crate::ui::core::input::DragPayload::Tab { tab_id: 7 };
    let explorer = crate::ui::core::input::DragPayload::ExplorerNode { node_id: 3 };

    assert_eq!(
        drop_intent(&tab, crate::ui::core::tree::NodeKind::TabBar { pane: 1 }),
        Some(DropIntent::TabToTabBar { to_pane: 1 })
    );

    assert_eq!(
        drop_intent(
            &explorer,
            crate::ui::core::tree::NodeKind::EditorArea { pane: 4 }
        ),
        Some(DropIntent::ExplorerToEditorArea { pane: 4 })
    );
    assert_eq!(
        drop_intent(
            &explorer,
            crate::ui::core::tree::NodeKind::ExplorerFolderDrop { node_id: 11 },
        ),
        Some(DropIntent::ExplorerToExplorerFolder { to_dir_id: 11 })
    );
    assert_eq!(
        drop_intent(
            &explorer,
            crate::ui::core::tree::NodeKind::ExplorerRow { node_id: 12 },
        ),
        Some(DropIntent::ExplorerToExplorerRow { to_row_id: 12 })
    );
}

#[test]
fn drop_intent_rejects_incompatible_pairs() {
    let tab = crate::ui::core::input::DragPayload::Tab { tab_id: 7 };
    let explorer = crate::ui::core::input::DragPayload::ExplorerNode { node_id: 3 };

    assert_eq!(
        drop_intent(
            &tab,
            crate::ui::core::tree::NodeKind::ExplorerFolderDrop { node_id: 11 },
        ),
        None
    );
    assert_eq!(
        drop_intent(
            &explorer,
            crate::ui::core::tree::NodeKind::TabBar { pane: 1 }
        ),
        None
    );
}
