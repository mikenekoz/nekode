use super::layer::Layer;
use super::util::clamp_sidebar_width;
use super::Workbench;
use crate::app::EventResult;
use crate::core::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use crate::core::perf;
use crate::core::Command;
use crate::kernel::{Action as KernelAction, FocusTarget};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::id::{Id, IdPath};
use crate::ui::core::input::UiEvent;
use crate::ui::core::runtime::UiRuntimeOutput;
use crate::ui::core::tree::{NodeKind, Sense};

/// 一次鼠标事件归哪个部件处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MouseTarget {
    Dialog,
    ContextMenu,
    CommandLine,
    Picture,
    Review,
    Overlay,
    NoteBar,
    SidebarSplitter,
    Outline,
    Breadcrumbs,
    StartPage,
    /// 侧栏和编辑区，交给有焦点的一方。
    Focused,
}

impl Workbench {
    pub(super) fn mouse_target(&self, event: &MouseEvent) -> MouseTarget {
        match self.top_layer() {
            Some(Layer::ConfirmDialog | Layer::InputDialog) => return MouseTarget::Dialog,
            Some(Layer::CommandLine) => return MouseTarget::CommandLine,
            Some(Layer::ContextMenu) => return MouseTarget::ContextMenu,
            Some(Layer::Picture) => return MouseTarget::Picture,
            Some(Layer::Overlay) => return MouseTarget::Overlay,
            // 这两个只占一部分，还要看点在哪里。
            Some(Layer::Note | Layer::Review) | None => {}
        }
        // 在编辑区里开始的拖动，经过哪里都归编辑区，松手也要让它知道。
        let is_held = matches!(event.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_));
        if is_held && !self.review.is_open && self.interaction.is_dragging_in_editor() {
            return MouseTarget::Focused;
        }
        // 从代码里拖出来的选区经过批注栏时，仍归代码那边管。
        let is_dragging = self.ui_runtime.capture().is_some() || self.review.is_dragging();
        let note_bar = self.frame_layout.note_bar.as_ref();
        if !is_dragging && note_bar.is_some_and(|bar| bar.area.contains(Pos::from(event))) {
            return MouseTarget::NoteBar;
        }
        if self.review.is_open {
            return MouseTarget::Review;
        }
        if self.interaction.sidebar_split_dragging || self.on_sidebar_splitter(event) {
            return MouseTarget::SidebarSplitter;
        }

        // 拖拽途中经过大纲或启动页时，事件仍归拖拽的来源处理。
        if self.ui_runtime.capture().is_none() {
            let under_mouse = |area: Rect| area.contains(Pos::from(event));
            if self.frame_layout.outline_list_area.is_some_and(under_mouse) {
                return MouseTarget::Outline;
            }
            if self.breadcrumb_at(event.column, event.row).is_some() {
                return MouseTarget::Breadcrumbs;
            }
            let mut entries = self.frame_layout.start_page.iter();
            if entries.any(|(area, _)| under_mouse(*area)) {
                return MouseTarget::StartPage;
            }
        }
        MouseTarget::Focused
    }

    /// 记下指针在哪个标签上；移开或被别的东西挡住就没有。返回有没有变化。
    pub(super) fn track_hovered_tab(&mut self, target: MouseTarget, event: &MouseEvent) -> bool {
        let at = Pos::from(event);
        let is_free = target == MouseTarget::Focused && self.ui_runtime.capture().is_none();
        let hovered = self.tab_row.tab_at(at).filter(|_| is_free);
        std::mem::replace(&mut self.interaction.hovered_tab, hovered) != hovered
    }

    pub(super) fn dispatch_mouse(
        &mut self,
        target: MouseTarget,
        event: &MouseEvent,
        ui_out: &UiRuntimeOutput,
    ) -> EventResult {
        let focus_changed = match target {
            MouseTarget::Focused
            | MouseTarget::Outline
            | MouseTarget::Breadcrumbs
            | MouseTarget::StartPage => self.focus_under_pointer(event),
            _ => false,
        };
        let result = match target {
            MouseTarget::Dialog => self.handle_dialog_mouse(event),
            MouseTarget::ContextMenu => self.handle_context_menu_mouse(ui_out),
            MouseTarget::CommandLine => self.handle_command_line_mouse(event),
            MouseTarget::Picture => self.handle_picture_mouse(event),
            MouseTarget::Review => self.handle_review_mouse(event),
            MouseTarget::NoteBar => self.handle_note_bar_mouse(event),
            MouseTarget::Overlay => self.handle_overlay_mouse(event),
            MouseTarget::SidebarSplitter => self.handle_sidebar_split_mouse(event),
            MouseTarget::Outline => self.handle_outline_mouse(event),
            MouseTarget::Breadcrumbs => self.handle_breadcrumb_mouse(event),
            MouseTarget::StartPage => self.handle_start_page_mouse(event),
            MouseTarget::Focused => match self.store.state().ui.focus {
                // 正在写意见时，滚轮和悬停归指针下面的那块。
                FocusTarget::NoteBar if self.is_over_sidebar() => {
                    self.handle_explorer_mouse(event, ui_out)
                }
                FocusTarget::Explorer => self.handle_explorer_mouse(event, ui_out),
                FocusTarget::Editor | FocusTarget::NoteBar => {
                    self.handle_editor_mouse(event, ui_out)
                }
                FocusTarget::Overlay | FocusTarget::CommandLine => EventResult::Ignored,
            },
        };
        match result {
            EventResult::Ignored if focus_changed => EventResult::Consumed,
            result => result,
        }
    }

    /// 焦点跟着指针：进了侧栏或编辑区，或者在那里滚动、点击，焦点就到哪里。返回有没有变化。
    /// 键盘换过焦点之后，指针留在原处不动就不会抢回来。
    fn focus_under_pointer(&mut self, event: &MouseEvent) -> bool {
        // 拖动途中经过别处，焦点仍留在开始拖的地方。
        if matches!(event.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            return false;
        }
        let under = |area: Option<Rect>| area.is_some_and(|area| area.contains(Pos::from(event)));
        let area = if under(self.frame_layout.sidebar_area) {
            Some(FocusTarget::Explorer)
        } else if under(self.frame_layout.editor_area) {
            Some(FocusTarget::Editor)
        } else {
            None
        };
        let entered = std::mem::replace(&mut self.interaction.pointer_area, area) != area;
        let Some(area) = area else {
            return false;
        };
        let is_click = matches!(event.kind, MouseEventKind::Down(_));
        // 正在写意见，点了别处才算离开。
        if self.is_writing_note() && !is_click {
            return false;
        }
        let is_there = self.store.state().ui.focus == area;
        let is_idle_move = !entered && event.kind == MouseEventKind::Moved;
        if !is_click && (is_there || is_idle_move) {
            return false;
        }
        self.interaction.tree_is_hovered = !is_click;
        self.run_command(match area {
            FocusTarget::Explorer => Command::FocusExplorer,
            _ => Command::FocusEditor,
        })
    }

    fn is_over_sidebar(&self) -> bool {
        self.interaction.pointer_area == Some(FocusTarget::Explorer)
    }

    /// 对话框开着时，除了它的按钮，别处都点不了。
    fn handle_dialog_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let at = Pos::from(event);
        let mut buttons = self.frame_layout.dialog_buttons.iter();
        match buttons.find(|(area, _)| area.contains(at)) {
            Some(&(_, key)) if event.kind == MouseEventKind::Down(MouseButton::Left) => {
                self.handle_key_event(&KeyEvent::press(key))
            }
            _ => EventResult::Ignored,
        }
    }

    /// 点候选就执行它，点别处收起命令行，滚轮上下选。
    fn handle_command_line_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let at = Pos::from(event);
        let mut matches = self.frame_layout.command_matches.iter();
        let clicked = matches.find(|(area, _)| area.contains(at));
        match (event.kind, clicked) {
            (MouseEventKind::Down(MouseButton::Left), Some(&(_, index))) => {
                self.dispatch_kernel(KernelAction::CommandLineChoose(index));
            }
            (MouseEventKind::Down(_), None) => {
                self.run_command(Command::CommandLineClose);
            }
            (MouseEventKind::ScrollUp, _) => {
                self.run_command(Command::CommandLineMoveUp);
            }
            (MouseEventKind::ScrollDown, _) => {
                self.run_command(Command::CommandLineMoveDown);
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Consumed
    }

    fn handle_context_menu_mouse(&mut self, ui_out: &UiRuntimeOutput) -> EventResult {
        let backdrop = IdPath::root("workbench")
            .push_str("context_menu")
            .push_str("overlay")
            .finish();
        let mut changed = false;
        for event in &ui_out.events {
            match *event {
                UiEvent::HoverChanged { to: Some(id), .. } => {
                    if let Some(index) = self.menu_item(id) {
                        changed |=
                            self.dispatch_kernel(KernelAction::ContextMenuSetSelected { index });
                    }
                }
                UiEvent::Click { id, .. } => {
                    if let Some(index) = self.menu_item(id) {
                        changed |=
                            self.dispatch_kernel(KernelAction::ContextMenuSetSelected { index });
                        changed |= self.dispatch_kernel(KernelAction::ContextMenuConfirm);
                    } else if id == backdrop {
                        changed |= self.dispatch_kernel(KernelAction::ContextMenuClose);
                    }
                }
                UiEvent::ContextMenu { .. } => {
                    changed |= self.dispatch_kernel(KernelAction::ContextMenuClose);
                }
                _ => {}
            }
        }
        if changed {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        }
    }

    fn menu_item(&self, id: Id) -> Option<usize> {
        match self.ui_tree.node(id)?.kind {
            NodeKind::MenuItem { index } => Some(index),
            _ => None,
        }
    }

    fn on_sidebar_splitter(&self, event: &MouseEvent) -> bool {
        let splitter = IdPath::root("workbench")
            .push_str("sidebar_splitter")
            .finish();
        self.ui_tree
            .hit_test_with_sense(Pos::from(event), Sense::DRAG_SOURCE)
            .is_some_and(|node| node.id == splitter)
    }

    fn handle_sidebar_split_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let _scope = perf::scope("input.mouse.sidebar_split");
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.interaction.sidebar_split_dragging = true;
                self.update_sidebar_width(event.column);
            }
            MouseEventKind::Drag(MouseButton::Left) if self.interaction.sidebar_split_dragging => {
                self.update_sidebar_width(event.column);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.interaction.sidebar_split_dragging = false;
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Consumed
    }

    fn update_sidebar_width(&mut self, column: u16) {
        let Some(area) = self.frame_layout.sidebar_container_area else {
            return;
        };
        if area.w == 0 {
            return;
        }
        // 分隔线是侧栏的最后一列。
        let desired = column.saturating_sub(area.x).saturating_add(1);
        let width = clamp_sidebar_width(area.w, desired);
        self.dispatch_kernel(KernelAction::SidebarSetWidth { width });
    }
}
