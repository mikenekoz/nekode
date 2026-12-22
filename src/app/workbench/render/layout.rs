use super::super::dnd_rules::{drop_intent, DropIntent};
use super::super::Workbench;
use crate::core::perf;
use crate::core::vim::VimMode;
use crate::kernel::editor::TabId;
use crate::kernel::FocusTarget;
use crate::models::NodeId;
use crate::ui::backend::{Backend, CaretShape};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::input::DragPayload;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod as UiMod, Style as UiStyle};
use crate::ui::core::theme::Theme;
use crate::views::{compute_editor_pane_layout, cursor_position_editor};
use unicode_width::UnicodeWidthStr;

pub(super) fn render(workbench: &mut Workbench, backend: &mut dyn Backend, area: Rect) {
    let _scope = perf::scope("render.frame");
    workbench.frame_layout.render_area = Some(area);
    workbench.ui_tree.clear();
    workbench.frame_layout.outline_list_area = None;
    workbench.frame_layout.breadcrumbs.clear();
    workbench.frame_layout.start_page.clear();
    workbench.frame_layout.dialog_buttons.clear();
    workbench.frame_layout.command_matches.clear();

    let (body_area, status_area) = area.split_bottom(super::super::STATUS_HEIGHT);

    if !status_area.is_empty() {
        let _scope = perf::scope("render.status");
        let mut painter = Painter::new();
        workbench.paint_status(&mut painter, status_area);
        backend.draw(status_area, painter.cmds());
    }

    // 侧栏大纲和面包屑都要用，先于两者更新。
    workbench.sync_outline_tab();

    // 两区域形态：左侧常驻 explorer + 右侧编辑区；列表结果走按需弹出的居中浮层。
    let main_area = workbench.render_note_bar(backend, body_area);

    if workbench.review.is_open {
        let _scope = perf::scope("render.review");
        workbench.render_review(backend, main_area);
    } else {
        render_main(workbench, backend, main_area);
    }

    if workbench.store.state().ui.overlay.is_visible() {
        let _scope = perf::scope("render.overlay");
        let mut painter = Painter::new();
        workbench.paint_overlay(&mut painter, body_area);
        backend.draw(body_area, painter.cmds());
        if let Some((path, area)) = workbench.frame_layout.preview_picture.take() {
            workbench.render_picture(backend, &path, area);
        }
    } else {
        workbench.close_overlay_frame();
    }

    render_drag_preview(workbench, backend, area);
    workbench.render_picture_viewer(backend, area);

    if workbench.shows_cursor_popups() {
        if workbench.store.state().ui.signature_help.text.is_some() {
            let mut painter = Painter::new();
            workbench.paint_signature_help_popup(&mut painter, area);
            backend.draw(area, painter.cmds());
        }
        if workbench.store.state().ui.completion.visible {
            let mut painter = Painter::new();
            workbench.paint_completion_popup(&mut painter, area);
            backend.draw(area, painter.cmds());
        } else if workbench.store.state().ui.hover.is_active() {
            let mut painter = Painter::new();
            workbench.paint_hover_popup(&mut painter, area);
            backend.draw(area, painter.cmds());
        }
    } else {
        // 没画出来的小窗不能再接着滚轮。
        workbench.ui.hover_popup.viewport.hide();
        workbench.ui.completion_doc.viewport.hide();
    }

    if workbench.store.state().ui.context_menu.visible {
        let mut painter = Painter::new();
        workbench.paint_context_menu(&mut painter, area);
        backend.draw(area, painter.cmds());
    }

    if workbench.store.state().ui.command_line.active {
        let _scope = perf::scope("render.command_line");
        let mut painter = Painter::new();
        workbench.paint_command_line(&mut painter, status_area);
        // 补全列表浮在状态栏上方，draw 整屏让其覆盖编辑区。
        backend.draw(area, painter.cmds());
    }

    if workbench.store.state().ui.input_dialog.visible {
        let mut painter = Painter::new();
        workbench.paint_input_dialog(&mut painter, area);
        backend.draw(area, painter.cmds());
    }

    if workbench.store.state().ui.confirm_dialog.is_some() {
        let mut painter = Painter::new();
        workbench.paint_confirm_dialog(&mut painter, area);
        backend.draw(area, painter.cmds());
    }

    let cursor = {
        let _scope = perf::scope("render.cursor");
        cursor_position(workbench)
    };
    backend.set_cursor(cursor.map(|(x, y)| Pos::new(x, y)));
    let types_text = workbench
        .vim_mode()
        .is_none_or(|mode| mode == VimMode::Insert);
    if !types_text && !workbench.store.state().ui.input_dialog.visible {
        backend.set_caret_shape(CaretShape::Block);
    }
}

/// 侧栏和编辑区。
fn render_main(workbench: &mut Workbench, backend: &mut dyn Backend, main_area: Rect) {
    let mut editor_area = main_area;
    if workbench.store.state().ui.sidebar_visible && main_area.w > 0 {
        workbench.frame_layout.sidebar_container_area = Some(main_area);
        let desired = workbench.store.state().ui.sidebar_width;
        let desired = desired.unwrap_or_else(|| super::super::util::sidebar_width(main_area.w));
        let width = super::super::util::clamp_sidebar_width(main_area.w, desired);
        let (sidebar_area, rest) = main_area.split_left(width);
        editor_area = rest;

        workbench.frame_layout.sidebar_area = (!sidebar_area.is_empty()).then_some(sidebar_area);
        if !sidebar_area.is_empty() {
            let _scope = perf::scope("render.sidebar");
            workbench.render_sidebar(backend, sidebar_area);
        }
    } else {
        workbench.frame_layout.sidebar_area = None;
        workbench.frame_layout.sidebar_container_area = None;
        workbench.interaction.sidebar_split_dragging = false;
    }

    let _scope = perf::scope("render.editors");
    workbench.render_editor(backend, editor_area);
}

impl Workbench {
    /// 补全、悬停这类跟着光标的小窗，在别的东西盖住编辑区时不显示。
    pub(in super::super) fn shows_cursor_popups(&self) -> bool {
        let ui = &self.store.state().ui;
        let is_covered = ui.command_line.active
            || ui.overlay.is_visible()
            || ui.input_dialog.visible
            || ui.confirm_dialog.is_some()
            || ui.context_menu.visible
            || self.pictures.viewing.is_some()
            || self.review.is_open
            || self.is_writing_note();
        !is_covered
    }
}

/// 拖动时：指针旁边显示拖的是什么，松手会落在哪里也标出来。
fn render_drag_preview(workbench: &Workbench, backend: &mut dyn Backend, area: Rect) {
    let Some(&payload) = workbench.ui_runtime.drag_payload() else {
        return;
    };
    let Some(pointer) = workbench.ui_runtime.last_pos() else {
        return;
    };
    let theme = &workbench.theme.core;
    let mut painter = Painter::new();
    if let Some(label) = drag_label(workbench, payload) {
        paint_drag_chip(&mut painter, area, pointer, &label, theme);
    }

    let over = workbench.ui_runtime.drag_over();
    let target = over.and_then(|id| workbench.ui_tree.node(id));
    let intent = target.and_then(|node| drop_intent(payload, node.kind));
    let highlight = UiStyle::default()
        .bg(theme.palette_selected_bg)
        .fg(theme.palette_selected_fg);
    match (intent, target, workbench.editor_pane_layout()) {
        (Some(DropIntent::MoveFile { .. }), Some(target), _) => {
            painter.style_rect(target.rect, highlight);
        }
        // 只染标签栏，不盖住正文。
        (Some(DropIntent::OpenFile { .. }), _, Some(layout)) => {
            painter.style_rect(layout.tab_area, highlight);
        }
        (Some(DropIntent::MoveTab { .. }), _, Some(layout)) => {
            if let Some((_, x)) = workbench.tab_row.insertion(pointer) {
                let marker = UiStyle::default()
                    .bg(theme.focus_border)
                    .fg(theme.palette_fg);
                painter.style_rect(Rect::new(x, layout.tab_area.y, 1, 1), marker);
            }
        }
        _ => {}
    }
    backend.draw(area, painter.cmds());
}

fn drag_label(workbench: &Workbench, payload: DragPayload) -> Option<String> {
    let state = workbench.store.state();
    match payload {
        DragPayload::Tab { tab_id } => {
            let mut tabs = state.editor.panes.iter().flat_map(|pane| &pane.tabs);
            let tab = tabs.find(|tab| tab.id == TabId::new(tab_id))?;
            Some(tab.title.clone())
        }
        DragPayload::ExplorerNode { node_id } => {
            let node_id = NodeId::from_raw(node_id);
            let (path, is_dir) = state.explorer.path_and_kind_for(node_id)?;
            let name = path.file_name().unwrap_or(path.as_os_str());
            let suffix = if is_dir { "/" } else { "" };
            Some(format!("{}{suffix}", name.to_string_lossy()))
        }
    }
}

/// 跟着鼠标的小标签，写着正在拖什么；靠近屏幕边缘时往回收。
fn paint_drag_chip(painter: &mut Painter, screen: Rect, mouse: Pos, label: &str, theme: &Theme) {
    let width = label.width() as u16 + 3;
    let width = width.min(screen.w);
    let x = (mouse.x + 1).min(screen.right() - width).max(screen.x);
    let y = (mouse.y + 1)
        .min(screen.bottom().saturating_sub(1))
        .max(screen.y);
    let chip = Rect::new(x, y, width, 1);

    let style = UiStyle::default()
        .bg(theme.palette_selected_bg)
        .fg(theme.palette_selected_fg);
    painter.fill_rect(chip, style);
    painter.vline(Pos::new(x, y), 1, '\u{258F}', style.fg(theme.focus_border));
    painter.text_clipped(Pos::new(x + 2, y), label, style.add_mod(UiMod::BOLD), chip);
}

pub(super) fn cursor_position(workbench: &Workbench) -> Option<(u16, u16)> {
    if workbench.store.state().ui.input_dialog.visible {
        return workbench.input_dialog_cursor();
    }

    if workbench.store.state().ui.context_menu.visible || workbench.pictures.viewing.is_some() {
        return None;
    }

    if workbench.store.state().ui.command_line.active {
        return workbench.command_line_cursor();
    }

    if workbench.is_writing_note() {
        return workbench.note_bar_cursor();
    }

    if workbench.review.is_open {
        return None;
    }

    match workbench.store.state().ui.focus {
        FocusTarget::Explorer => None,
        FocusTarget::Editor => {
            let pane = workbench.store.state().ui.editor_layout.active_pane;
            let area = workbench.frame_layout.editor_area?;
            let pane_state = workbench.store.state().editor.pane(pane)?;
            let config = &workbench.store.state().editor.config;
            let layout = compute_editor_pane_layout(area, pane_state, config);
            cursor_position_editor(&layout, pane_state, config)
        }
        FocusTarget::Overlay | FocusTarget::CommandLine | FocusTarget::NoteBar => None,
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/layout.rs"]
mod tests;
