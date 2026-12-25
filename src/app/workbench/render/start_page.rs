//! 没有打开任何文件时的启动页：最近文件与常用操作；设置了图片时，右边是它的像素画。

use super::super::state::{StartAction, MAX_RECENT};
use super::super::Workbench;
use super::picture::paint_loaded;
use crate::core::text_window::keep_tail;
use crate::core::Command;
use crate::ui::backend::Backend;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use std::path::Path;
use unicode_width::UnicodeWidthStr;

const LOGO: [&str; 3] = [
    "█▄ █ █▀▀ █ ▄▀ █▀█ █▀▄ █▀▀",
    "█ ▀█ █▀▀ █▀▄  █ █ █ █ █▀▀",
    "▀  ▀ ▀▀▀ ▀  ▀ ▀▀▀ ▀▀  ▀▀▀",
];
/// 标志、空行、工作区路径、空行。
const LOGO_ROWS: u16 = LOGO.len() as u16 + 3;

const ACTIONS: [(&str, Command); 6] = [
    ("Open file", Command::OpenFile),
    ("New file", Command::ExplorerNewFile),
    ("Search in files", Command::FocusSearch),
    ("Toggle sidebar", Command::ToggleSidebar),
    ("Settings", Command::OpenSettings),
    ("All commands", Command::OpenCommandLine),
];
const ACTION_ROWS: u16 = ACTIONS.len() as u16 + 1;

const MENU_WIDTH: u16 = 46;
/// 图片和菜单之间至少空这么多。
const GAP: u16 = 4;
/// 图片比这还小就不显示了。
const MIN_PICTURE: (u16, u16) = (32, 16);
/// 图片最多占去多宽，以百分比计。
const PICTURE_SHARE: u16 = 58;

/// 分给图片的地方；放不下就没有。
fn picture_space(area: Rect) -> Option<Rect> {
    let room = area.w.saturating_sub(MENU_WIDTH + GAP * 2);
    let width = room.min((u32::from(area.w) * u32::from(PICTURE_SHARE) / 100) as u16);
    let height = area.h.saturating_sub(1);
    (width >= MIN_PICTURE.0 && height >= MIN_PICTURE.1)
        .then(|| Rect::new(area.right() - width, area.y + 1, width, height))
}

impl Workbench {
    pub(super) fn render_start_page(&mut self, backend: &mut dyn Backend, area: Rect) {
        let picture = self.render_mascot(backend, area);
        let menu = Rect::new(
            area.x,
            area.y,
            area.w - picture.map_or(0, |place| area.right() - place.x),
            area.h,
        );
        let mut painter = Painter::new();
        self.paint_start_menu(&mut painter, menu);
        backend.draw(area, painter.cmds());
    }

    /// 图片贴着右下角。返回它占的地方；还没画好时是给它留的地方，画好后菜单才不会跳。
    fn render_mascot(&mut self, backend: &mut dyn Backend, area: Rect) -> Option<Rect> {
        let space = picture_space(area).filter(|_| self.mascot.is_set())?;
        let size = (space.w, space.h);
        match self.mascot.get(size, backend.cell_pixels()) {
            Some(Ok(picture)) => {
                let place = Rect::new(
                    space.right() - picture.cols,
                    space.bottom() - picture.rows,
                    picture.cols,
                    picture.rows,
                );
                paint_loaded(backend, &self.theme, picture, place, 0);
                Some(space)
            }
            Some(Err(error)) => {
                let message = format!("start_picture: {error}");
                let muted = Style::default().fg(self.theme.core.palette_muted_fg);
                let mut painter = Painter::new();
                painter.text_clipped(Pos::new(space.x, space.bottom() - 1), message, muted, space);
                backend.draw(space, painter.cmds());
                Some(space)
            }
            None => Some(space),
        }
    }

    fn paint_start_menu(&mut self, painter: &mut Painter, area: Rect) {
        let recent: Vec<_> = self.recent_files.existing().take(MAX_RECENT).collect();
        // 高度不够时先舍弃标志，再少列几个文件。
        let with_logo = area.h >= LOGO_ROWS + ACTION_ROWS + 5;
        let logo_rows = if with_logo { LOGO_ROWS } else { 0 };
        let room = area.h.saturating_sub(logo_rows + ACTION_ROWS + 2);
        let shown = recent.len().min(room.into());
        let recent_rows = if shown > 0 { shown as u16 + 2 } else { 0 };

        let width = MENU_WIDTH.min(area.w.saturating_sub(2));
        let height = logo_rows + recent_rows + ACTION_ROWS;
        let x = area.x + area.w.saturating_sub(width) / 2;
        let y = area.y + area.h.saturating_sub(height) / 2;
        let mut rows = (y..area.bottom()).map(|y| Rect::new(x, y, width, 1));

        if with_logo {
            self.paint_logo(painter, rows.by_ref().take(LOGO_ROWS.into()));
        }
        let mut hit_areas = Vec::new();
        if shown > 0 {
            self.paint_start_title(painter, rows.next(), "Recent");
            for (index, (file, row)) in recent.into_iter().take(shown).zip(&mut rows).enumerate() {
                self.paint_recent_file(painter, row, index + 1, file.as_ref());
                let path = self.recent_files.absolute(file);
                hit_areas.push((row, StartAction::OpenFile(path)));
            }
            rows.next();
        }
        self.paint_start_title(painter, rows.next(), "Start");
        for ((label, command), row) in ACTIONS.into_iter().zip(rows) {
            self.paint_action(painter, row, label, &command);
            hit_areas.push((row, StartAction::Run(command)));
        }
        self.frame_layout.start_page = hit_areas;
    }

    fn paint_logo(&self, painter: &mut Painter, mut rows: impl Iterator<Item = Rect>) {
        let theme = &self.theme.core;
        for (line, row) in LOGO.iter().zip(&mut rows) {
            let style = Style::default().fg(theme.header_fg);
            painter.text_clipped(Pos::new(row.x, row.y), *line, style, row);
        }
        let Some(row) = rows.nth(1) else {
            return;
        };
        let state = self.store.state();
        let mut path = match &state.viewing {
            Some(viewing) => {
                let workspace = with_tilde(&viewing.workspace);
                format!("{workspace} @{}", viewing.commit.short)
            }
            None => with_tilde(&state.workspace_root),
        };
        if state.explorer.rows.is_empty() && self.commit.has_code() {
            path.push_str("  (empty folder)");
        }
        let style = Style::default().fg(theme.palette_muted_fg);
        painter.text_clipped(
            Pos::new(row.x, row.y),
            keep_tail(&path, row.w.into()),
            style,
            row,
        );
        rows.for_each(drop);
    }

    /// 标题后面跟一条细线，拉到整列的宽度。
    fn paint_start_title(&self, painter: &mut Painter, row: Option<Rect>, title: &str) {
        let Some(row) = row else {
            return;
        };
        let theme = &self.theme.core;
        let style = Style::default().fg(theme.header_fg).add_mod(Mod::BOLD);
        painter.text_clipped(Pos::new(row.x, row.y), title, style, row);
        let start = title.width() as u16 + 1;
        painter.text_clipped(
            Pos::new(row.x + start, row.y),
            "─".repeat(row.w.saturating_sub(start).into()),
            Style::default().fg(theme.separator),
            row,
        );
    }

    /// 文件名在前，所在的目录暗一些跟在后面。
    fn paint_recent_file(&self, painter: &mut Painter, row: Rect, number: usize, file: &Path) {
        let theme = &self.theme.core;
        let accent = Style::default().fg(theme.accent_fg);
        painter.text_clipped(Pos::new(row.x, row.y), number.to_string(), accent, row);
        let text = |path: &Path| path.display().to_string();
        let name = file
            .file_name()
            .map_or_else(|| text(file), |name| text(name.as_ref()));
        let room = row.w.saturating_sub(3);
        let name = keep_tail(&name, room.into());
        let used = name.width() as u16 + 2;
        let normal = Style::default().fg(theme.palette_fg);
        painter.text_clipped(Pos::new(row.x + 3, row.y), name, normal, row);
        let folder = file.parent().map(text).unwrap_or_default();
        if !folder.is_empty() && room > used + 4 {
            painter.text_clipped(
                Pos::new(row.x + 3 + used, row.y),
                keep_tail(&folder, (room - used).into()),
                Style::default().fg(theme.palette_muted_fg),
                row,
            );
        }
    }

    /// 说明靠左，快捷键靠右。
    fn paint_action(&self, painter: &mut Painter, row: Rect, label: &str, command: &Command) {
        let theme = &self.theme.core;
        let normal = Style::default().fg(theme.palette_fg);
        painter.text_clipped(Pos::new(row.x, row.y), label, normal, row);
        let key = self.key_label_for(command).unwrap_or_default();
        let key_width = key.width() as u16;
        if row.w > label.width() as u16 + key_width {
            let accent = Style::default().fg(theme.accent_fg);
            painter.text_clipped(Pos::new(row.right() - key_width, row.y), key, accent, row);
        }
    }
}

/// 主目录写成 `~`。
fn with_tilde(path: &Path) -> String {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/start_page.rs"]
mod tests;
