use super::dnd_rules::WorkbenchDragDropRules;
use super::Workbench;
use crate::app::EventResult;
use crate::core::event::{InputEvent, KeyEventKind, MouseEvent, MouseEventKind};
use crate::ui::core::tree::NodeKind;

pub(super) fn handle_input(workbench: &mut Workbench, event: &InputEvent) -> EventResult {
    // 所有按键处理都只关心按下；放行松开事件会让每个键生效两次。
    if matches!(event, InputEvent::Key(key) if key.kind == KeyEventKind::Release) {
        return EventResult::Ignored;
    }

    // 在悬浮窗里移动或滚动不算新的输入，否则悬浮窗会被关掉。
    if let InputEvent::Mouse(me) = event {
        let state = workbench.store.state();
        let viewport = &mut workbench.ui.hover_popup.viewport;
        if state.ui.hover.is_active() && viewport.contains(me.column, me.row) {
            let step = state.editor.config.scroll_step().max(1) as isize;
            match me.kind {
                MouseEventKind::ScrollUp => viewport.scroll_by(-step),
                MouseEventKind::ScrollDown => viewport.scroll_by(step),
                MouseEventKind::Moved
                | MouseEventKind::ScrollLeft
                | MouseEventKind::ScrollRight => {}
                _ => return dispatch_input(workbench, event),
            }
            return EventResult::Consumed;
        }
    }
    dispatch_input(workbench, event)
}

fn dispatch_input(workbench: &mut Workbench, event: &InputEvent) -> EventResult {
    let popup_closed = match event {
        InputEvent::Key(_) | InputEvent::Mouse(_) | InputEvent::Paste(_) => {
            let is_scrolling_on = matches!(
                event,
                InputEvent::Mouse(mouse) if !matches!(mouse.kind, MouseEventKind::Down(_))
            );
            if !is_scrolling_on {
                workbench.smooth_scroll.stop();
            }
            workbench.record_user_input()
        }
        InputEvent::Resize => return EventResult::Consumed,
        _ => return EventResult::Ignored,
    };

    let result = match event {
        InputEvent::Key(key_event) => workbench.handle_key_event(key_event),
        InputEvent::Paste(text) => workbench.handle_paste(text),
        InputEvent::Mouse(mouse_event) => handle_mouse(workbench, event, mouse_event),
        _ => EventResult::Ignored,
    };
    match result {
        EventResult::Ignored if popup_closed => EventResult::Consumed,
        result => result,
    }
}

fn handle_mouse(
    workbench: &mut Workbench,
    event: &InputEvent,
    mouse_event: &MouseEvent,
) -> EventResult {
    let target = workbench.mouse_target(mouse_event);
    if !workbench.store.state().ui.sidebar_visible {
        // 拖到一半侧栏被隐藏了，拖拽的来源已经不在。
        workbench.interaction.sidebar_split_dragging = false;
        let source = workbench.ui_runtime.capture();
        let source = source.map(|id| workbench.ui_tree.node(id).map(|node| node.kind));
        // 拖着的标签页不在侧栏里，接着拖。
        if source.is_some_and(|kind| !matches!(kind, Some(NodeKind::Tab { .. }))) {
            workbench.ui_runtime.reset_pointer_state();
        }
    }

    let ui_out = workbench
        .ui_runtime
        .on_input(event, &workbench.ui_tree, &WorkbenchDragDropRules);
    let hover_changed = workbench.track_hovered_tab(target, mouse_event);
    match workbench.dispatch_mouse(target, mouse_event, &ui_out) {
        EventResult::Ignored if ui_out.needs_redraw || hover_changed => EventResult::Consumed,
        result => result,
    }
}
