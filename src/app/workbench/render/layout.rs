use super::super::dnd_rules::{drop_intent, DropIntent};
use super::super::Workbench;
use crate::core::perf;
use crate::kernel::editor::TabId;
use crate::kernel::FocusTarget;
use crate::models::NodeId;
use crate::ui::backend::Backend;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::input::DragPayload;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod as UiMod, Style as UiStyle};
use crate::ui::core::theme::Theme;
use crate::views::{compute_editor_pane_layout, cursor_position_editor};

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
    let main_area = body_area;

    let (_sidebar_area, editor_area) = if workbench.store.state().ui.sidebar_visible
        && main_area.w > 0
    {
        workbench.frame_layout.sidebar_container_area = Some(main_area);

        let available = main_area.w;
        let desired = workbench
            .store
            .state()
            .ui
            .sidebar_width
            .unwrap_or_else(|| super::super::util::sidebar_width(available));
        let sidebar_width = super::super::util::clamp_sidebar_width(available, desired);
        let (sidebar_area, editor_area) = main_area.split_left(sidebar_width);

        workbench.frame_layout.sidebar_area = (!sidebar_area.is_empty()).then_some(sidebar_area);

        if !sidebar_area.is_empty() {
            let _scope = perf::scope("render.sidebar");
            workbench.render_sidebar(backend, sidebar_area);
        }

        (sidebar_area, editor_area)
    } else {
        workbench.frame_layout.sidebar_area = None;
        workbench.frame_layout.sidebar_container_area = None;
        workbench.interaction.sidebar_split_dragging = false;
        (Rect::default(), main_area)
    };

    {
        let _scope = perf::scope("render.editors");
        workbench.render_editor(backend, editor_area);
    }

    if workbench.store.state().ui.overlay.is_visible() {
        let _scope = perf::scope("render.overlay");
        let mut painter = Painter::new();
        workbench.paint_overlay(&mut painter, main_area);
        backend.draw(main_area, painter.cmds());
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
}

impl Workbench {
    /// 补全、悬停这类跟着光标的小窗，在别的东西盖住编辑区时不显示。
    fn shows_cursor_popups(&self) -> bool {
        let ui = &self.store.state().ui;
        let is_covered = ui.command_line.active
            || ui.overlay.is_visible()
            || ui.input_dialog.visible
            || ui.confirm_dialog.is_some()
            || ui.context_menu.visible
            || self.pictures.viewing.is_some();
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

fn paint_drag_chip(painter: &mut Painter, screen: Rect, mouse: Pos, label: &str, theme: &Theme) {
    if screen.is_empty() {
        return;
    }

    let label = label.trim();
    if label.is_empty() {
        return;
    }

    // Minimal floating chip: a single-line badge with a thin accent bar + subtle shadow.
    // This looks more "GUI-like" than a boxed tooltip.
    let label_w = unicode_width::UnicodeWidthStr::width(label).min(u16::MAX as usize) as u16;

    let accent_w = 1u16;
    let pad_left = 1u16;
    let pad_right = 1u16;
    let desired_w = accent_w
        .saturating_add(pad_left)
        .saturating_add(label_w)
        .saturating_add(pad_right);
    let w = desired_w.min(screen.w);
    let h = 1u16;

    if w < 4 || screen.h < h {
        return;
    }

    let mut x = mouse.x.saturating_add(1);
    let mut y = mouse.y.saturating_add(1);
    if x.saturating_add(w) > screen.right() {
        x = screen.right().saturating_sub(w);
    }
    if y.saturating_add(h) > screen.bottom() {
        y = screen.bottom().saturating_sub(h);
    }
    x = x.max(screen.x);
    y = y.max(screen.y);

    let rect = Rect::new(x, y, w, h);

    let chip_bg = theme.palette_selected_bg;
    let chip_fg = theme.palette_selected_fg;

    let fill = UiStyle::default().bg(chip_bg).fg(chip_fg);
    painter.fill_rect(rect, fill);

    let accent_style = UiStyle::default().bg(chip_bg).fg(theme.focus_border);
    painter.vline(Pos::new(rect.x, rect.y), rect.h, '\u{258F}', accent_style);

    let text_style = UiStyle::default()
        .bg(chip_bg)
        .fg(chip_fg)
        .add_mod(UiMod::BOLD);
    let text_x = rect.x.saturating_add(accent_w.saturating_add(pad_left));
    painter.text_clipped(Pos::new(text_x, rect.y), label, text_style, rect);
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
        FocusTarget::Overlay => None,
        FocusTarget::CommandLine => None,
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/layout.rs"]
mod tests;
