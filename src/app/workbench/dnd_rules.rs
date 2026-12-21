use crate::ui::core::input::DragPayload;
use crate::ui::core::runtime::DragDropRules;
use crate::ui::core::tree::{Node, NodeKind};

/// 松手之后会发生什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DropIntent {
    /// 把标签页挪到指针所在的位置。
    MoveTab { to_pane: usize },
    /// 在编辑区打开文件。
    OpenFile { pane: usize },
    /// 把文件移到 `node_id` 里面；`node_id` 是文件时，移到它所在的目录。
    MoveFile { node_id: u64 },
}

pub(super) struct WorkbenchDragDropRules;

pub(super) fn drop_intent(payload: DragPayload, target: NodeKind) -> Option<DropIntent> {
    match (payload, target) {
        (DragPayload::Tab { .. }, NodeKind::TabBar { pane }) => {
            Some(DropIntent::MoveTab { to_pane: pane })
        }
        (DragPayload::ExplorerNode { .. }, NodeKind::EditorArea { pane }) => {
            Some(DropIntent::OpenFile { pane })
        }
        (
            DragPayload::ExplorerNode { .. },
            NodeKind::ExplorerRow { node_id } | NodeKind::ExplorerFolderDrop { node_id },
        ) => Some(DropIntent::MoveFile { node_id }),
        _ => None,
    }
}

impl DragDropRules for WorkbenchDragDropRules {
    fn payload_for_source(&self, source: &Node) -> Option<DragPayload> {
        match source.kind {
            NodeKind::Tab { tab_id, .. } => Some(DragPayload::Tab { tab_id }),
            NodeKind::ExplorerRow { node_id } => Some(DragPayload::ExplorerNode { node_id }),
            _ => None,
        }
    }

    fn can_drop(&self, payload: &DragPayload, target: &Node) -> bool {
        drop_intent(*payload, target.kind).is_some()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/workbench/dnd_rules.rs"]
mod tests;
