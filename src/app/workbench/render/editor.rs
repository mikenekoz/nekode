use super::super::Workbench;
use crate::kernel::editor::{EditorPaneState, OutlineItem};
use crate::kernel::FocusTarget;
use crate::ui::backend::Backend;
use crate::ui::core::geom::Rect as UiRect;
use crate::ui::core::id::IdPath;
use crate::ui::core::painter::Painter;
use crate::ui::core::tree::{Node, NodeKind, Sense};
use crate::views::{
    paint_editor_pane, EditorPaneLayout, EditorPaneRenderOptions, TabRow, TransientRowHighlight,
};

impl Workbench {
    fn show_editor_vertical_scrollbar(&self, layout: &EditorPaneLayout) -> bool {
        let is_hovered = self.interaction.editor_scrollbar_hover
            && self.store.state().ui.focus == FocusTarget::Editor;
        layout.v_scrollbar_area.is_some()
            && (is_hovered || self.interaction.editor_scrollbar_drag.is_some())
    }

    fn definition_jump_row(&self) -> Option<TransientRowHighlight> {
        let highlight = self.definition_jump_highlight?;
        let tab = self.active_editor_tab()?;
        let is_visible = tab.id == highlight.tab_id
            && highlight.started_at.elapsed() < super::super::DEFINITION_JUMP_HIGHLIGHT_DURATION;
        is_visible.then_some(TransientRowHighlight { row: highlight.row })
    }

    /// 从哪些声明里挑固定在顶部的函数头；关掉了就是空的。
    pub(in super::super) fn sticky_outline(&self) -> &[OutlineItem] {
        match self.store.state().editor.config.sticky_header {
            true => self.outline.items(),
            false => &[],
        }
    }

    /// 编辑区：标签栏、面包屑、正文、滚动条。
    pub(super) fn render_editor(&mut self, backend: &mut dyn Backend, area: UiRect) {
        self.frame_layout.editor_area = Some(area);
        self.refresh_active_markdown();
        let Some(layout) = self.editor_pane_layout() else {
            return;
        };
        let size = (layout.content_area.w, layout.editor_area.h);
        if size.0 > 0 && size.1 > 0 {
            self.render_cache.editor_size.set(size);
        }
        self.make_room_for_pictures(&layout, backend.cell_pixels());

        let pane = self.active_editor_pane();
        let editor = &self.store.state().editor;
        let Some(pane_state) = editor.pane(pane) else {
            return;
        };
        push_editor_area_node(&mut self.ui_tree, pane, &layout);
        self.tab_row.layout(layout.tab_area, pane_state);
        push_editor_tab_nodes(&mut self.ui_tree, pane, &layout, pane_state, &self.tab_row);

        let mut painter = Painter::new();
        let hovered_tab = self.interaction.hovered_tab;
        self.tab_row
            .paint(&mut painter, pane_state, &self.theme.core, hovered_tab);
        paint_editor_pane(
            &mut painter,
            &layout,
            pane_state,
            &editor.config,
            &self.theme.core,
            EditorPaneRenderOptions {
                show_vertical_scrollbar: self.show_editor_vertical_scrollbar(&layout),
                transient_row_highlight: self.definition_jump_row(),
                outline: self.sticky_outline(),
            },
            self.active_markdown(),
        );
        let no_tabs = pane_state.tabs.is_empty();
        if let Some(row) = layout.breadcrumb_area {
            self.paint_breadcrumbs(&mut painter, row);
        }
        if no_tabs {
            self.paint_start_page(&mut painter, layout.editor_area);
        }
        backend.draw(layout.area, painter.cmds());
        self.render_embedded_pictures(backend, &layout);
        self.render_minimap(backend, &layout);
    }
}

fn push_editor_area_node(
    ui_tree: &mut crate::ui::core::tree::UiTree,
    pane: usize,
    layout: &EditorPaneLayout,
) {
    let area = layout.area;
    if area.is_empty() {
        return;
    }

    let id = IdPath::root("workbench")
        .push_str("editor_area")
        .push_u64(pane as u64)
        .finish();
    ui_tree.push(Node {
        id,
        rect: area,
        layer: 0,
        z: 0,
        sense: Sense::DROP_TARGET | Sense::CONTEXT_MENU,
        kind: NodeKind::EditorArea { pane },
    });
}

fn push_editor_tab_nodes(
    ui_tree: &mut crate::ui::core::tree::UiTree,
    pane: usize,
    layout: &EditorPaneLayout,
    pane_state: &EditorPaneState,
    tab_row: &TabRow,
) {
    let area = layout.tab_area;
    if area.is_empty() {
        return;
    }

    // Tab bar drop target (needed for cross-pane tab moves).
    let tabbar_id = IdPath::root("workbench")
        .push_str("tabbar")
        .push_u64(pane as u64)
        .finish();
    ui_tree.push(Node {
        id: tabbar_id,
        rect: area,
        layer: 0,
        z: 0,
        sense: Sense::DROP_TARGET | Sense::CONTEXT_MENU,
        kind: NodeKind::TabBar { pane },
    });

    for slot in tab_row.slots() {
        let Some(tab) = pane_state.tabs.get(slot.index) else {
            continue;
        };
        let node_id = IdPath::root("workbench")
            .push_str("tab")
            .push_u64(pane as u64)
            .push_u64(tab.id.raw())
            .finish();
        ui_tree.push(Node {
            id: node_id,
            rect: slot.title_area(),
            layer: 0,
            z: 0,
            sense: Sense::CLICK | Sense::DRAG_SOURCE | Sense::CONTEXT_MENU,
            kind: NodeKind::Tab {
                pane,
                tab_id: tab.id.raw(),
            },
        });
    }
}
