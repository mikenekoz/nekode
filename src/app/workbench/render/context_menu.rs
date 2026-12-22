//! 右键菜单。

use super::super::Workbench;
use super::{paint_popup, popup_style};
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::id::IdPath;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::Style as UiStyle;
use crate::ui::core::tree::{Node, NodeKind, Sense};
use unicode_width::UnicodeWidthStr;

/// 盖在其他部件上面，菜单开着时只有它能点。
const LAYER: u8 = 10;

impl Workbench {
    pub(super) fn paint_context_menu(&mut self, painter: &mut Painter, screen: UiRect) {
        let menu = &self.store.state().ui.context_menu;
        if !menu.visible || menu.items.is_empty() {
            return;
        }
        let label_w = menu.items.iter().map(|item| item.label.width()).max();
        let w = (label_w.unwrap_or(0) as u16 + 4).min(screen.w);
        let h = (menu.items.len() as u16).min(screen.h);
        // 靠近右边或下边时往回收，保证整个菜单在屏幕里。
        let x = menu.anchor.0.min(screen.right() - w).max(screen.x);
        let y = menu.anchor.1.min(screen.bottom() - h).max(screen.y);
        let popup = UiRect::new(x, y, w, h);

        let id = IdPath::root("workbench").push_str("context_menu");
        let clickable = Sense::CLICK | Sense::CONTEXT_MENU;
        for (name, rect) in [("overlay", screen), ("container", popup)] {
            self.ui_tree.push(Node {
                id: id.push_str(name).finish(),
                rect,
                layer: LAYER,
                z: 0,
                sense: clickable,
                kind: NodeKind::Unknown,
            });
        }

        let theme = &self.theme.core;
        let base = popup_style(theme);
        let selected = UiStyle::default()
            .bg(theme.palette_selected_bg)
            .fg(theme.palette_selected_fg);
        paint_popup(painter, theme, popup);
        for (index, item) in menu.items.iter().enumerate().take(h as usize) {
            let row = UiRect::new(popup.x, popup.y + index as u16, popup.w, 1);
            let pos = Pos::new(row.x, row.y);
            if item.is_separator() {
                let line = "─".repeat(row.w as usize);
                painter.text_clipped(pos, line, base.fg(theme.separator), row);
                continue;
            }
            if !item.is_selectable() {
                let text = format!("  {}", item.label);
                painter.text_clipped(pos, text, base.fg(theme.palette_muted_fg), row);
                continue;
            }
            let (marker, style) = if index == menu.selected {
                ("▸", selected)
            } else {
                (" ", base)
            };
            painter.fill_rect(row, style);
            painter.text_clipped(pos, format!("{marker} {}", item.label), style, row);
            self.ui_tree.push(Node {
                id: id.push_str("item").push_u64(index as u64).finish(),
                rect: row,
                layer: LAYER,
                z: 0,
                sense: Sense::HOVER | Sense::CLICK,
                kind: NodeKind::MenuItem { index },
            });
        }
    }
}
