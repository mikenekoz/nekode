use super::util;
use super::Workbench;
use crate::core::event::{MouseButton, MouseEvent, MouseEventKind};
use crate::kernel::FocusTarget;
use crate::ui::core::geom::Pos;
use crate::ui::core::id::IdPath;
use crate::ui::core::tree::Sense;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MouseTarget {
    ContextMenu,
    CommandLine,
    Overlay,
    SidebarSplitter,
    Outline,
    Breadcrumbs,
    StartPage,
    ByFocus,
    Explorer,
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FocusPlan {
    SidebarArea,
    EditorPane { pane: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MouseDispatchPlan {
    pub(super) target: MouseTarget,
    pub(super) focus_plan: Option<FocusPlan>,
}

pub(super) fn mouse_target_from_focus(focus: FocusTarget) -> MouseTarget {
    match focus {
        FocusTarget::Explorer => MouseTarget::Explorer,
        FocusTarget::Editor => MouseTarget::Editor,
        FocusTarget::Overlay => MouseTarget::Overlay,
        FocusTarget::CommandLine => MouseTarget::CommandLine,
    }
}

impl MouseDispatchPlan {
    pub(super) fn modal(target: MouseTarget) -> Self {
        Self {
            target,
            focus_plan: None,
        }
    }

    pub(super) fn with_focus(target: MouseTarget, focus_plan: Option<FocusPlan>) -> Self {
        Self { target, focus_plan }
    }
}

fn focus_plan_for_area(workbench: &Workbench, event: &MouseEvent) -> Option<FocusPlan> {
    match event.kind {
        MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Down(MouseButton::Right) => {
            if workbench
                .frame_layout
                .sidebar_area
                .is_some_and(|a| util::rect_contains(a, event.column, event.row))
            {
                Some(FocusPlan::SidebarArea)
            } else {
                workbench
                    .editor_pane_at(event.column, event.row)
                    .map(|pane| FocusPlan::EditorPane { pane })
            }
        }
        _ => None,
    }
}

fn split_target(workbench: &Workbench, event: &MouseEvent) -> Option<MouseTarget> {
    let pos = Pos::new(event.column, event.row);
    let hit = workbench
        .ui_tree
        .hit_test_with_sense(pos, Sense::DRAG_SOURCE);

    let sidebar_splitter = IdPath::root("workbench")
        .push_str("sidebar_splitter")
        .finish();
    if hit.is_some_and(|node| node.id == sidebar_splitter)
        || workbench.interaction.sidebar_split_dragging
            && workbench.store.state().ui.sidebar_visible
            && workbench.frame_layout.sidebar_container_area.is_some()
    {
        return Some(MouseTarget::SidebarSplitter);
    }

    None
}

pub(super) fn plan_mouse_dispatch(workbench: &Workbench, event: &MouseEvent) -> MouseDispatchPlan {
    if workbench.store.state().ui.context_menu.visible {
        return MouseDispatchPlan::modal(MouseTarget::ContextMenu);
    }

    if workbench.store.state().ui.command_line.active {
        return MouseDispatchPlan::modal(MouseTarget::CommandLine);
    }

    if workbench.store.state().ui.overlay.is_visible() {
        return MouseDispatchPlan::modal(MouseTarget::Overlay);
    }

    if let Some(target) = split_target(workbench, event) {
        return MouseDispatchPlan::modal(target);
    }

    // 拖拽途中经过大纲或启动页时，事件仍归拖拽的来源处理。
    if workbench.ui_runtime.capture().is_none() {
        let contains = |area| util::rect_contains(area, event.column, event.row);
        if workbench
            .frame_layout
            .outline_list_area
            .is_some_and(contains)
        {
            return MouseDispatchPlan::modal(MouseTarget::Outline);
        }
        if workbench.breadcrumb_at(event.column, event.row).is_some() {
            return MouseDispatchPlan::modal(MouseTarget::Breadcrumbs);
        }
        let on_entry = |(area, _): &(_, _)| contains(*area);
        if workbench.frame_layout.start_page.iter().any(on_entry) {
            return MouseDispatchPlan::modal(MouseTarget::StartPage);
        }
    }

    let focus_plan = focus_plan_for_area(workbench, event);
    if focus_plan.is_some() {
        MouseDispatchPlan::with_focus(MouseTarget::ByFocus, focus_plan)
    } else {
        MouseDispatchPlan::with_focus(MouseTarget::ByFocus, None)
    }
}
