//! 文件浏览器视图（纯渲染 + 命中测试）

use crate::core::text_window;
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

    pub fn view_height(&self) -> Option<usize> {
        let area = self.area?;
        Some(area.h as usize)
    }

    fn render_row_parts(
        &self,
        row: &FileTreeRow,
        is_selected: bool,
        is_active_open_file: bool,
        width: u16,
        theme: &Theme,
    ) -> (String, Style) {
        let indent = "  ".repeat(row.depth as usize);
        let icon = if row.is_dir {
            if row.is_expanded {
                "▾ "
            } else {
                "▸ "
            }
        } else {
            "  "
        };

        let name = row.name.to_string_lossy().to_string();

        let row_style = if is_selected {
            Style::default()
                .bg(theme.palette_selected_bg)
                .fg(theme.palette_selected_fg)
        } else if is_active_open_file {
            Style::default().fg(theme.header_fg).add_mod(Mod::BOLD)
        } else if row.is_dir {
            // demo 里目录用青色强调（与侧栏头部一致）。
            Style::default().fg(theme.header_fg)
        } else {
            Style::default().fg(theme.palette_fg)
        };

        let width = width as usize;
        if width == 0 {
            return (String::new(), row_style);
        }

        // 前导空格，与 demo 的 " {indent}{icon}{name}" 对齐。
        let mut left = format!(" {indent}{icon}{name}");
        let end = text_window::truncate_to_width(&left, width);
        left.truncate(end);
        let left_width = left.width();
        let pad = " ".repeat(width.saturating_sub(left_width));

        (format!("{left}{pad}"), row_style)
    }

    pub fn paint(&mut self, painter: &mut Painter, ctx: ExplorerPaintCtx<'_>) {
        let ExplorerPaintCtx {
            area,
            rows,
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
            painter.text_clipped(Pos::new(area.x, area.y), "Empty folder", style, area);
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
            let (left_pad, row_style) =
                self.render_row_parts(row, is_selected, is_active_open_file, area.w, theme);

            let row_clip = Rect::new(area.x, y, area.w, 1);
            painter.text_clipped(Pos::new(area.x, y), left_pad, row_style, row_clip);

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

impl Default for ExplorerView {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/views/explorer/explorer_view.rs"]
mod tests;
