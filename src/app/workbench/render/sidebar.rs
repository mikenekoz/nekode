use super::super::Workbench;
use crate::kernel::{FocusTarget, ProblemItem, ProblemSeverity};
use crate::models::{FileTreeRow, NodeId};
use crate::ui::backend::Backend;
use crate::ui::core::geom::Pos;
use crate::ui::core::geom::Rect as UiRect;
use crate::ui::core::id::IdPath;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style as UiStyle};
use crate::ui::core::tree::{Node, NodeKind, Sense, UiTree};
use crate::views::RowProblems;

impl Workbench {
    /// 侧栏：上面是文件列表，下面是当前文件的大纲。
    pub(super) fn render_sidebar(&mut self, backend: &mut dyn Backend, area: UiRect) {
        if area.is_empty() {
            return;
        }

        let theme = &self.theme.core;
        let base = UiStyle::default().bg(theme.sidebar_bg);
        let mut painter = Painter::new();
        painter.fill_rect(area, base);

        // 最右一列是可以拖动的分隔线。
        let (inner, splitter) = area.split_left(area.w - 1);
        let splitter_id = IdPath::root("workbench")
            .push_str("sidebar_splitter")
            .finish();
        self.ui_tree.push(Node {
            id: splitter_id,
            rect: splitter,
            layer: 0,
            z: 0,
            sense: Sense::HOVER | Sense::DRAG_SOURCE,
            kind: NodeKind::Splitter,
        });
        let is_grabbed = self.interaction.sidebar_split_dragging
            || self.ui_runtime.hovered() == Some(splitter_id);
        // 两侧底色不同就足以分界，竖线只在能拖动时出现。
        let line = if is_grabbed {
            Some(theme.focus_border)
        } else {
            (!theme.is_layered()).then_some(theme.separator)
        };
        if let Some(fg) = line {
            let pos = Pos::new(splitter.x, splitter.y);
            painter.vline(pos, splitter.h, '│', base.fg(fg));
        }

        // 头部：工作区名，焦点在文件列表时点亮，下方留一空行。
        let (header, below_header) = inner.split_top(2);
        let state = self.store.state();
        let root = &state.workspace_root;
        let name = root.file_name().unwrap_or(root.as_os_str());
        let fg = if state.ui.focus == FocusTarget::Explorer {
            theme.header_fg
        } else {
            theme.palette_fg
        };
        painter.text_clipped(
            Pos::new(header.x, header.y),
            format!(" {}", name.to_string_lossy()),
            base.fg(fg).add_mod(Mod::BOLD),
            header,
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

        if tree_area.h > 0 {
            self.render_cache.explorer_height.set(tree_area.h);
        }
        let state = self.store.state();
        let explorer_state = &state.explorer;
        let open_file = state.active_tab().and_then(|tab| tab.path.as_deref());
        let active_open_file_id = open_file.and_then(|path| explorer_state.node_id_for_path(path));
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
                if_empty: match self.commit.has_code() {
                    true => "Empty folder",
                    // 等什么写在状态栏上。
                    false => "Not here yet",
                },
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

        backend.draw(area, painter.cmds());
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

    let mut y = area.y;
    for row in rows.iter().skip(scroll_offset).take(area.h as usize) {
        let node_id = row.id.to_raw();
        ui_tree.push(Node {
            id: IdPath::root("workbench")
                .push_str("explorer_row")
                .push_u64(node_id)
                .finish(),
            rect: UiRect::new(area.x, y, area.w, 1),
            layer: 0,
            z: 0,
            sense: Sense::CLICK | Sense::DRAG_SOURCE | Sense::CONTEXT_MENU | Sense::DROP_TARGET,
            kind: NodeKind::ExplorerRow { node_id },
        });
        y += 1;
    }

    // 拖到最后一行下面的空白处，就是移到工作区根目录。
    let below = UiRect::new(area.x, y, area.w, area.bottom().saturating_sub(y));
    if !below.is_empty() {
        ui_tree.push(Node {
            id: IdPath::root("workbench")
                .push_str("explorer_root_drop")
                .finish(),
            rect: below,
            layer: 0,
            z: 0,
            sense: Sense::DROP_TARGET,
            kind: NodeKind::ExplorerFolderDrop {
                node_id: root_id.to_raw(),
            },
        });
    }
}
