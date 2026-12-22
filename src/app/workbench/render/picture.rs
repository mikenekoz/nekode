use super::super::state::ThemeState;
use super::super::Workbench;
use crate::core::text_window::keep_tail;
use crate::ui::backend::Backend;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::{BorderKind, Painter};
use crate::ui::core::style::{Mod, Style};
use crate::views::{Picture, PictureDrawing};
use std::path::Path;
use unicode_width::UnicodeWidthStr;

impl Workbench {
    /// 图片查看器：居中的浮层，标题栏写文件名和尺寸。
    pub(super) fn render_picture_viewer(&mut self, backend: &mut dyn Backend, screen: Rect) {
        const HINT: &str = "←/→ browse · Esc close ";
        let Some(path) = self.pictures.viewing.clone() else {
            return;
        };
        let popup = Rect::new(
            screen.x + screen.w / 14,
            screen.y + screen.h / 14,
            screen.w - screen.w / 14 * 2,
            screen.h - screen.h / 14 * 2,
        );
        self.frame_layout.picture_viewer = Some(popup);

        let theme = &self.theme.core;
        let mut painter = Painter::new();
        painter.style_rect(screen, Style::default().add_mod(Mod::DIM));
        painter.fill_rect(
            popup,
            Style::default().bg(theme.popup_bg).fg(theme.palette_fg),
        );
        painter.border(
            popup,
            Style::default().fg(theme.focus_border),
            BorderKind::Plain,
        );
        backend.draw(screen, painter.cmds());
        if popup.w < 4 || popup.h < 5 {
            return;
        }
        let space = Rect::new(popup.x + 2, popup.y + 3, popup.w - 4, popup.h - 4);
        let size = self.render_picture(backend, &path, space);

        let theme = &self.theme.core;
        let muted = Style::default().fg(theme.palette_muted_fg);
        let title = Rect::new(space.x, popup.y + 1, space.w, 1);
        let info = size.map_or(String::new(), |(w, h)| format!("  {w} × {h}"));
        let room = title.w as usize;
        let hint = if room > 60 { HINT } else { "" };
        let label = self.store.state().relative_label(&path);
        let label = keep_tail(&label, room.saturating_sub(info.width() + hint.width()));
        let mut painter = Painter::new();
        let info_x = title.x + label.width() as u16;
        let name = Style::default().fg(theme.header_fg).add_mod(Mod::BOLD);
        painter.text_clipped(Pos::new(title.x, title.y), label, name, title);
        painter.text_clipped(Pos::new(info_x, title.y), info, muted, title);
        let hint_x = title.right().saturating_sub(hint.width() as u16);
        painter.text_clipped(Pos::new(hint_x, title.y), hint, muted, title);
        backend.draw(popup, painter.cmds());
    }

    /// 把图片画在 `area` 正中。返回原图尺寸，还没加载好时没有。
    pub(super) fn render_picture(
        &mut self,
        backend: &mut dyn Backend,
        path: &Path,
        area: Rect,
    ) -> Option<(u32, u32)> {
        let space = (area.w, area.h);
        let place = match self.pictures.get(path, space, backend.cell_pixels()) {
            Some(Ok(picture)) => {
                let left = area.x + (area.w - picture.cols) / 2;
                let top = area.y + (area.h - picture.rows) / 2;
                Rect::new(left, top, picture.cols, picture.rows)
            }
            _ => area,
        };
        self.draw_picture(backend, path, space, place, 0)
    }

    /// 缩放到 `space`（列数、行数）以内的图片，从第 `first_row` 行起画进 `place`。
    /// 还没加载好就先写一句说明。返回原图尺寸。
    pub(super) fn draw_picture(
        &mut self,
        backend: &mut dyn Backend,
        path: &Path,
        space: (u16, u16),
        place: Rect,
        first_row: u16,
    ) -> Option<(u32, u32)> {
        let picture = match self.pictures.get(path, space, backend.cell_pixels()) {
            Some(Ok(picture)) => picture,
            pending => {
                let message = match pending {
                    Some(Err(error)) => format!("Cannot show this picture: {error}"),
                    _ => "Loading…".to_string(),
                };
                let muted = Style::default().fg(self.theme.core.palette_muted_fg);
                let mut painter = Painter::new();
                painter.text_clipped(Pos::new(place.x, place.y), message, muted, place);
                backend.draw(place, painter.cmds());
                return None;
            }
        };
        paint_loaded(backend, &self.theme, picture, place, first_row);
        Some(picture.size)
    }
}

/// 把缩放好的图片从第 `first_row` 行起画进 `place`。
pub(super) fn paint_loaded(
    backend: &mut dyn Backend,
    theme: &ThemeState,
    picture: &Picture,
    place: Rect,
    first_row: u16,
) {
    let cells = match &picture.drawing {
        PictureDrawing::Pixels(image) => return backend.draw_image(place, image, first_row),
        PictureDrawing::Blocks(cells) => cells,
    };
    let mut painter = Painter::new();
    let rows = cells.chunks(picture.cols.into()).skip(first_row.into());
    for (y, row) in (place.y..place.bottom()).zip(rows) {
        for (x, halves) in (place.x..).zip(row) {
            let color = |half: usize| halves[half].map(|rgb| theme.show_rgb(rgb));
            let (symbol, style) = match (color(0), color(1)) {
                (Some(top), Some(bottom)) => ("▀", Style::default().fg(top).bg(bottom)),
                (Some(top), None) => ("▀", Style::default().fg(top)),
                (None, Some(bottom)) => ("▄", Style::default().fg(bottom)),
                (None, None) => continue,
            };
            painter.text_clipped(Pos::new(x, y), symbol, style, place);
        }
    }
    backend.draw(place, painter.cmds());
}
