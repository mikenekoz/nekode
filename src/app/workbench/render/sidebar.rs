use super::super::Workbench;
use crate::kernel::{ProblemItem, ProblemSeverity};
use crate::models::{FileTreeRow, NodeId};
use crate::ui::backend::Backend;
use crate::ui::core::geom::Pos;
use crate::ui::core::geom::Rect as UiRect;
use crate::ui::core::id::IdPath;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::Style as UiStyle;
use crate::ui::core::tree::{Axis, Node, NodeKind, Sense, UiTree};
use crate::views::RowProblems;

impl Workbench {
    /// 常驻文件列表：sidebar 只画 explorer，没有 activity bar / 标签栏。
    pub(super) fn render_sidebar(&mut self, backend: &mut dyn Backend, area: UiRect) {
        if area.is_empty() {
            return;
        }

        let mut painter = Painter::new();
        let ui_full = area;

        let inner = UiRect::new(area.x, area.y, area.w.saturating_sub(1), area.h);
        let sep = UiRect::new(
            area.x.saturating_add(area.w.saturating_sub(1)),
            area.y,
            1.min(area.w),
            area.h,
        );
        if !sep.is_empty() {
            let splitter_id = IdPath::root("workbench")
                .push_str("sidebar_splitter")
                .finish();
            self.ui_tree.push(Node {
                id: splitter_id,
                rect: sep,
                layer: 0,
                z: 0,
                sense: Sense::HOVER | Sense::DRAG_SOURCE,
                kind: NodeKind::Splitter {
                    axis: Axis::Vertical,
                },
            });

            let hovered = self.ui_runtime.hovered() == Some(splitter_id)
                || self.interaction.sidebar_split_dragging;
            // 两侧底色不同就足以分界，竖线只在能拖动时出现。
            let fg = if hovered {
                self.theme.core.focus_border
            } else if self.theme.core.is_layered() {
                self.theme.core.sidebar_bg
            } else {
                self.theme.core.separator
            };
            let style = UiStyle::default().bg(self.theme.core.sidebar_bg).fg(fg);
            for dx in 0..sep.w {
                painter.vline(Pos::new(sep.x.saturating_add(dx), sep.y), sep.h, '│', style);
            }
        }

        if inner.is_empty() {
            backend.draw(ui_full, painter.cmds());
            return;
        }

        // Clear the sidebar background so old content doesn't leak through on partial redraws.
        painter.fill_rect(inner, UiStyle::default().bg(self.theme.core.sidebar_bg));

        // 头部：工作区名，焦点在文件列表时点亮，下方留一空行。
        let header_h = 2u16.min(inner.h);
        if header_h >= 1 {
            let state = self.store.state();
            let name = state.workspace_root.file_name();
            let header = format!(
                " {}",
                name.unwrap_or(state.workspace_root.as_os_str())
                    .to_string_lossy()
            );
            let fg = if state.ui.focus == crate::kernel::FocusTarget::Explorer {
                self.theme.core.header_fg
            } else {
                self.theme.core.palette_fg
            };
            let header_style = UiStyle::default()
                .bg(self.theme.core.sidebar_bg)
                .fg(fg)
                .add_mod(crate::ui::core::style::Mod::BOLD);
            let header_clip = UiRect::new(inner.x, inner.y, inner.w, 1);
            painter.text_clipped(
                Pos::new(inner.x, inner.y),
                header,
                header_style,
                header_clip,
            );
        }

        let below_header = UiRect::new(
            inner.x,
            inner.y.saturating_add(header_h),
            inner.w,
            inner.h.saturating_sub(header_h),
        );
        let outline_h = if self.outline_shown() {
            super::outline::outline_height(
                below_header.h,
                self.store.state().explorer.rows.len(),
                self.outline.items().len(),
            )
        } else {
            0
        };
        let (tree_area, outline_area) = below_header.split_bottom(outline_h);
        if !outline_area.is_empty() {
            self.paint_outline(&mut painter, outline_area);
        }

        self.sync_explorer_view_height(tree_area.h);
        let active_open_file_id = {
            let state = self.store.state();
            let active_pane = state.ui.editor_layout.active_pane;
            state
                .editor
                .pane(active_pane)
                .and_then(|pane| pane.active_tab())
                .and_then(|tab| tab.path.as_deref())
                .and_then(|path| state.explorer.node_id_for_path(path))
        };
        let state = self.store.state();
        let explorer_state = &state.explorer;
        let problems = |id| {
            if state.problems.items().is_empty() {
                return None;
            }
            let (path, is_dir) = explorer_state.path_and_kind_for(id)?;
            row_problems(if is_dir {
                state.problems.under_dir(&path)
            } else {
                state.problems.for_path(&path)
            })
        };
        self.explorer.paint(
            &mut painter,
            crate::views::ExplorerPaintCtx {
                area: tree_area,
                rows: &explorer_state.rows,
                selected_id: explorer_state.selected(),
                active_open_file_id,
                scroll_offset: explorer_state.scroll_offset,
                problems: &problems,
                theme: &self.theme.core,
            },
        );
        push_explorer_nodes(
            &mut self.ui_tree,
            tree_area,
            explorer_state.root_id(),
            &explorer_state.rows,
            explorer_state.scroll_offset,
        );

        backend.draw(ui_full, painter.cmds());
    }
}

/// 文件列表只标错误和警告；信息和提示太多，标了等于没标。
fn row_problems(items: &[ProblemItem]) -> Option<RowProblems> {
    let severity = items.iter().map(|item| item.severity).min()?;
    (severity <= ProblemSeverity::Warning).then(|| RowProblems {
        severity,
        count: items.iter().filter(|p| p.severity == severity).count(),
    })
}

fn push_explorer_nodes(
    ui_tree: &mut UiTree,
    area: UiRect,
    root_id: NodeId,
    rows: &[FileTreeRow],
    scroll_offset: usize,
) {
    if area.is_empty() {
        return;
    }

    // Allow right-click on empty space in the explorer tree.
    let id = IdPath::root("workbench").push_str("explorer_area").finish();
    ui_tree.push(Node {
        id,
        rect: area,
        layer: 0,
        z: 0,
        sense: Sense::CONTEXT_MENU,
        kind: NodeKind::Unknown,
    });

    // Allow dropping into the workspace root by dropping onto empty space in the explorer tree.
    // Row-level drop targets (folder/file rows) win due to higher z-order.
    if !rows.is_empty() {
        let visible_height = area.h as usize;
        let visible_end = (scroll_offset + visible_height).min(rows.len());
        let used_h = visible_end
            .saturating_sub(scroll_offset)
            .min(u16::MAX as usize) as u16;
        let y = area.y.saturating_add(used_h);
        let h = area.bottom().saturating_sub(y);
        if h > 0 {
            let id = IdPath::root("workbench")
                .push_str("explorer_root_drop")
                .finish();
            ui_tree.push(Node {
                id,
                rect: UiRect::new(area.x, y, area.w, h),
                layer: 0,
                z: 0,
                sense: Sense::DROP_TARGET,
                kind: NodeKind::ExplorerFolderDrop {
                    node_id: root_id.to_raw(),
                },
            });
        }
    } else {
        let id = IdPath::root("workbench")
            .push_str("explorer_root_drop")
            .finish();
        ui_tree.push(Node {
            id,
            rect: area,
            layer: 0,
            z: 0,
            sense: Sense::DROP_TARGET,
            kind: NodeKind::ExplorerFolderDrop {
                node_id: root_id.to_raw(),
            },
        });
        return;
    }

    let visible_height = area.h as usize;
    let visible_end = (scroll_offset + visible_height).min(rows.len());
    for (i, row) in rows
        .iter()
        .enumerate()
        .take(visible_end)
        .skip(scroll_offset)
    {
        let y = area
            .y
            .saturating_add((i - scroll_offset).min(u16::MAX as usize) as u16);
        if y >= area.bottom() {
            break;
        }

        let row_id = row.id.to_raw();
        let rect = UiRect::new(area.x, y, area.w, 1);

        let id = IdPath::root("workbench")
            .push_str("explorer_row")
            .push_u64(row_id)
            .finish();
        ui_tree.push(Node {
            id,
            rect,
            layer: 0,
            z: 0,
            sense: Sense::CLICK | Sense::DRAG_SOURCE | Sense::CONTEXT_MENU | Sense::DROP_TARGET,
            kind: NodeKind::ExplorerRow {
                node_id: row.id.to_raw(),
            },
        });

        if row.is_dir {
            let id = IdPath::root("workbench")
                .push_str("explorer_folder_drop")
                .push_u64(row_id)
                .finish();
            ui_tree.push(Node {
                id,
                rect,
                layer: 0,
                z: 0,
                sense: Sense::DROP_TARGET,
                kind: NodeKind::ExplorerFolderDrop {
                    node_id: row.id.to_raw(),
                },
            });
        }
    }
}
