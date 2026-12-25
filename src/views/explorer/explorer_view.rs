//! 文件浏览器视图（纯渲染 + 命中测试）

use crate::kernel::ProblemSeverity;
use crate::models::{FileTreeRow, NodeId};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::severity_color;
use unicode_width::UnicodeWidthStr;

pub struct ExplorerView {
    area: Option<Rect>,
}

/// 一行（文件或目录）下的问题：最严重的级别与该级别的数量。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowProblems {
    pub severity: ProblemSeverity,
    pub count: usize,
}

pub struct ExplorerPaintCtx<'a> {
    pub area: Rect,
    pub rows: &'a [FileTreeRow],
    /// 一行都没有时写什么。
    pub if_empty: &'a str,
    pub selected_id: Option<NodeId>,
    pub active_open_file_id: Option<NodeId>,
    pub scroll_offset: usize,
    /// 取某一行的问题数，只对屏幕上的行调用。
    pub problems: &'a dyn Fn(NodeId) -> Option<RowProblems>,
    pub theme: &'a Theme,
}

impl ExplorerView {
    pub fn new() -> Self {
        Self { area: None }
    }

    pub fn contains(&self, x: u16, y: u16) -> bool {
        self.area.is_some_and(|a| a.contains(Pos::new(x, y)))
    }

    pub fn paint(&mut self, painter: &mut Painter, ctx: ExplorerPaintCtx<'_>) {
        let ExplorerPaintCtx {
            area,
            rows,
            if_empty,
            selected_id,
            active_open_file_id,
            scroll_offset,
            problems,
            theme,
        } = ctx;
        self.area = Some(area);

        if area.is_empty() {
            return;
        }

        let bg_style = Style::default().bg(theme.sidebar_bg);
        painter.fill_rect(area, bg_style);

        if rows.is_empty() {
            let style = Style::default()
                .bg(theme.sidebar_bg)
                .fg(theme.palette_muted_fg);
            painter.text_clipped(Pos::new(area.x, area.y), if_empty, style, area);
            return;
        }

        let visible_height = area.h as usize;
        let visible_end = (scroll_offset + visible_height).min(rows.len());
        for (idx, row) in rows[scroll_offset..visible_end].iter().enumerate() {
            let y = area.y.saturating_add((idx.min(u16::MAX as usize)) as u16);
            if y >= area.bottom() {
                break;
            }

            let is_selected = selected_id == Some(row.id);
            let is_active_open_file = active_open_file_id == Some(row.id);
            let row_style = row_style(row, is_selected, is_active_open_file, theme);
            let muted = Style::default().fg(theme.palette_muted_fg);

            let row_clip = Rect::new(area.x, y, area.w, 1);
            if is_selected {
                painter.fill_rect(row_clip, row_style);
            }
            // 每深一层缩进两格；箭头和文件名各让出一格的边距。
            let x = area.x.saturating_add(1 + row.depth.saturating_mul(2));
            if row.is_dir {
                let arrow = if row.is_expanded { "▾" } else { "▸" };
                let style = if is_selected { row_style } else { muted };
                painter.text_clipped(Pos::new(x, y), arrow, style, row_clip);
            }
            let name = row.name.to_string_lossy();
            painter.text_clipped(Pos::new(x + 2, y), name, row_style, row_clip);

            if let Some(RowProblems { severity, count }) = problems(row.id) {
                // 目录只提示里面有问题，数量写在文件上。
                let badge = if row.is_dir {
                    " ● ".to_string()
                } else {
                    format!(" {count} ")
                };
                let x = area.right().saturating_sub(badge.width() as u16);
                let style = row_style.fg(severity_color(theme, severity));
                painter.text_clipped(Pos::new(x, y), badge, style, row_clip);
            }
        }
    }
}

/// 一行文字的样式。文件树是用来找路的，不该比代码显眼：只有选中的和正在编辑的突出，
/// 点开头的（`.git`、`.venv` 之类）很少去点，压暗。
fn row_style(row: &FileTreeRow, is_selected: bool, is_open: bool, theme: &Theme) -> Style {
    let style = Style::default();
    if is_selected {
        style
            .bg(theme.palette_selected_bg)
            .fg(theme.palette_selected_fg)
    } else if is_open {
        style.fg(theme.header_fg).add_mod(Mod::BOLD)
    } else if row.name.as_encoded_bytes().starts_with(b".") {
        style.fg(theme.palette_muted_fg)
    } else {
        style.fg(theme.palette_fg)
    }
}

impl Default for ExplorerView {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/views/explorer/explorer_view.rs"]
mod tests;
