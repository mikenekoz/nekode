use super::super::dnd_rules::{drop_intent, DropIntent};
use super::super::Workbench;
use crate::app::EventResult;
use crate::core::event::{MouseButton, MouseEvent, MouseEventKind};
use crate::core::perf;
use crate::core::Command;
use crate::kernel::state::ContextMenuRequest;
use crate::kernel::Action as KernelAction;
use crate::models::NodeId;
use crate::ui::core::id::Id;
use crate::ui::core::input::{DragPayload, UiEvent};
use crate::ui::core::runtime::UiRuntimeOutput;
use crate::ui::core::tree::NodeKind;
use std::path::{Path, PathBuf};
use std::time::Instant;

const SCROLL_STEP: isize = 3;

impl Workbench {
    pub(in super::super) fn handle_explorer_mouse(
        &mut self,
        event: &MouseEvent,
        ui_out: &UiRuntimeOutput,
    ) -> EventResult {
        let _scope = perf::scope("input.mouse.explorer");
        let is_dragging = self.ui_runtime.is_pressed() || self.ui_runtime.capture().is_some();
        if !is_dragging && !self.explorer.contains(event.column, event.row) {
            return EventResult::Ignored;
        }

        let handled = match event.kind {
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right) => true,
            MouseEventKind::Drag(MouseButton::Left) => is_dragging,
            MouseEventKind::Up(MouseButton::Left) => self.finish_explorer_click(ui_out),
            MouseEventKind::Up(MouseButton::Right) => self.open_explorer_menu(ui_out),
            MouseEventKind::ScrollUp => self.dispatch_kernel(KernelAction::ExplorerScroll {
                delta: -SCROLL_STEP,
            }),
            MouseEventKind::ScrollDown => {
                self.dispatch_kernel(KernelAction::ExplorerScroll { delta: SCROLL_STEP })
            }
            _ => false,
        };
        if handled {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        }
    }

    /// 界面节点 `id` 对应文件树的第几行。
    fn explorer_row(&self, id: Id) -> Option<usize> {
        let NodeKind::ExplorerRow { node_id } = self.ui_tree.node(id)?.kind else {
            return None;
        };
        let node_id = NodeId::from_raw(node_id);
        let mut rows = self.store.state().explorer.rows.iter();
        rows.position(|row| row.id == node_id)
    }

    fn finish_explorer_click(&mut self, ui_out: &UiRuntimeOutput) -> bool {
        let mut handled = false;
        for event in &ui_out.events {
            match *event {
                UiEvent::Click { id, .. } => {
                    if let Some(row) = self.explorer_row(id) {
                        let now = Instant::now();
                        self.dispatch_kernel(KernelAction::ExplorerClickRow { row, now });
                        handled = true;
                    }
                }
                UiEvent::Drop {
                    payload, target, ..
                } => self.drop_explorer_node(payload, target),
                UiEvent::DragEnd { .. } => handled = true,
                _ => {}
            }
        }
        handled
    }

    fn drop_explorer_node(&mut self, payload: DragPayload, target: Id) {
        let explorer = &self.store.state().explorer;
        let path_of = |node_id| explorer.path_and_kind_for(NodeId::from_raw(node_id));
        let DragPayload::ExplorerNode { node_id } = payload else {
            return;
        };
        let Some((from, from_is_dir)) = path_of(node_id) else {
            return;
        };
        let target = self.ui_tree.node(target);
        match target.and_then(|node| drop_intent(payload, node.kind)) {
            Some(DropIntent::OpenFile { .. }) if !from_is_dir => {
                self.run_command(Command::FocusEditor);
                self.dispatch_kernel(KernelAction::OpenPath(from));
            }
            Some(DropIntent::MoveFile { node_id }) => {
                let Some((onto, onto_is_dir)) = path_of(node_id) else {
                    return;
                };
                let to_dir = if onto_is_dir {
                    Some(onto.as_path())
                } else {
                    onto.parent()
                };
                if let Some(to) = to_dir.and_then(|dir| move_target(&from, from_is_dir, dir)) {
                    self.dispatch_kernel(KernelAction::ExplorerMovePath { from, to });
                }
            }
            _ => {}
        }
    }

    fn open_explorer_menu(&mut self, ui_out: &UiRuntimeOutput) -> bool {
        let clicked = ui_out.events.iter().find_map(|event| match *event {
            UiEvent::ContextMenu { id, pos } => Some((id, pos)),
            _ => None,
        });
        let Some((id, pos)) = clicked else {
            return false;
        };
        let tree_row = self.explorer_row(id);
        self.dispatch_kernel(KernelAction::ContextMenuOpen {
            request: ContextMenuRequest::Explorer { tree_row },
            x: pos.x,
            y: pos.y,
        })
    }
}

/// 把 `from` 移进 `to_dir` 之后的路径；原地不动，或者要把目录移进它自己里面时没有。
fn move_target(from: &Path, from_is_dir: bool, to_dir: &Path) -> Option<PathBuf> {
    if from_is_dir && to_dir.starts_with(from) {
        return None;
    }
    let to = to_dir.join(from.file_name()?);
    (to != from).then_some(to)
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/explorer_dnd.rs"]
mod tests;
