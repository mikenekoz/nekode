//! 没有打开任何文件时的启动页：最近文件与常用操作。

use super::super::state::StartAction;
use super::super::Workbench;
use crate::core::text_window::keep_tail;
use crate::core::Command;
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style as UiStyle};
use unicode_width::UnicodeWidthStr;

const LOGO: [&str; 3] = [
    "▀▀█ █▀▀ █▀█ █▀▄ █▀▀",
    "▄▀  █   █ █ █ █ █▀▀",
    "▀▀▀ ▀▀▀ ▀▀▀ ▀▀  ▀▀▀",
];

const ACTIONS: [(&str, Command); 5] = [
    ("Commands", Command::OpenCommandLine),
    ("Search in files", Command::FocusSearch),
    ("Toggle sidebar", Command::ToggleSidebar),
    ("Settings", Command::OpenSettings),
    ("New file", Command::ExplorerNewFile),
];

/// 数字键 1–9 直接打开，所以最多列 9 个。
pub(in crate::app::workbench) const MAX_RECENT: usize = 9;

const ACTIONS_WIDTH: u16 = 32;
const RECENT_WIDTH: u16 = 44;
const COLUMN_GAP: u16 = 4;

/// 一行：左边是键，右边是说明。
struct Entry {
    key: String,
    label: String,
    action: StartAction,
}

impl Workbench {
    pub(super) fn paint_start_page(&mut self, painter: &mut Painter, area: UiRect) {
        let recent = self.recent_entries();
        let actions = self.action_entries();

        // 放得下就并排两栏，否则上下叠放。
        let columns: Vec<(&str, Vec<Entry>, u16)> = [
            ("Recent", recent, RECENT_WIDTH),
            ("Start", actions, ACTIONS_WIDTH),
        ]
        .into_iter()
        .filter(|(_, entries, _)| !entries.is_empty())
        .collect();
        let gaps = COLUMN_GAP * (columns.len() as u16 - 1);
        let side_by_side = columns.iter().map(|(_, _, w)| w).sum::<u16>() + gaps;
        let stacked = side_by_side + 2 > area.w;
        let rows = |entries: &[Entry]| entries.len() as u16 + 2;
        let body_h = if stacked {
            columns.iter().map(|(_, e, _)| rows(e) + 1).sum::<u16>()
        } else {
            columns.iter().map(|(_, e, _)| rows(e)).max().unwrap_or(0)
        };
        let width = if stacked {
            RECENT_WIDTH.min(area.w.saturating_sub(2))
        } else {
            side_by_side
        };

        // 高度不够时先舍弃标志。
        let logo_h = LOGO.len() as u16 + 3;
        let with_logo = area.h >= body_h + logo_h;
        let total_h = body_h + if with_logo { logo_h } else { 0 };
        let x = area.x + area.w.saturating_sub(width) / 2;
        let mut y = area.y + area.h.saturating_sub(total_h) / 3;

        if with_logo {
            self.paint_logo(painter, UiRect::new(x, y, width, logo_h));
            y += logo_h;
        }

        let mut hit_areas = Vec::new();
        let mut column_x = x;
        for (title, entries, column_w) in columns {
            let column = if stacked {
                UiRect::new(x, y, width, area.bottom().saturating_sub(y))
            } else {
                UiRect::new(column_x, y, column_w, area.bottom().saturating_sub(y))
            };
            let used = rows(&entries);
            self.paint_start_column(painter, column, title, entries, &mut hit_areas);
            if stacked {
                y += used + 1;
            } else {
                column_x += column_w + COLUMN_GAP;
            }
        }
        self.frame_layout.start_page = hit_areas;
    }

    fn paint_logo(&self, painter: &mut Painter, area: UiRect) {
        let theme = &self.theme.core;
        for (i, line) in LOGO.iter().enumerate() {
            painter.text_clipped(
                Pos::new(area.x, area.y + i as u16),
                *line,
                UiStyle::default().fg(theme.header_fg),
                area,
            );
        }
        let state = self.store.state();
        let mut subtitle = state.workspace_root.display().to_string();
        if state.explorer.rows.is_empty() {
            subtitle.push_str("  (empty folder)");
        }
        painter.text_clipped(
            Pos::new(area.x, area.y + LOGO.len() as u16 + 1),
            subtitle,
            UiStyle::default().fg(theme.palette_muted_fg),
            area,
        );
    }

    fn paint_start_column(
        &self,
        painter: &mut Painter,
        area: UiRect,
        title: &str,
        entries: Vec<Entry>,
        hit_areas: &mut Vec<(UiRect, StartAction)>,
    ) {
        let theme = &self.theme.core;
        painter.text_clipped(
            Pos::new(area.x, area.y),
            title,
            UiStyle::default().fg(theme.header_fg).add_mod(Mod::BOLD),
            area,
        );
        let key_w = entries.iter().map(|e| e.key.width()).max().unwrap_or(0) as u16 + 2;
        for (i, entry) in entries.into_iter().enumerate() {
            let row = UiRect::new(area.x, area.y + 2 + i as u16, area.w, 1);
            if row.y >= area.bottom() {
                break;
            }
            painter.text_clipped(
                Pos::new(row.x, row.y),
                entry.key,
                UiStyle::default().fg(theme.accent_fg),
                row,
            );
            painter.text_clipped(
                Pos::new(row.x + key_w, row.y),
                keep_tail(&entry.label, row.w.saturating_sub(key_w) as usize),
                UiStyle::default().fg(theme.palette_fg),
                row,
            );
            hit_areas.push((row, entry.action));
        }
    }

    fn recent_entries(&self) -> Vec<Entry> {
        self.recent_files
            .existing()
            .take(MAX_RECENT)
            .enumerate()
            .map(|(i, file)| Entry {
                key: (i + 1).to_string(),
                label: file.display().to_string(),
                action: StartAction::OpenFile(self.recent_files.absolute(file)),
            })
            .collect()
    }

    fn action_entries(&self) -> Vec<Entry> {
        ACTIONS
            .iter()
            .map(|(label, command)| Entry {
                key: self.key_label_for(command).unwrap_or_default(),
                label: label.to_string(),
                action: StartAction::Run(command.clone()),
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/start_page.rs"]
mod tests;
