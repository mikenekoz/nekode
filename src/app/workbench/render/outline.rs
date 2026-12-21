use super::super::Workbench;
use crate::core::color::SyntaxColorGroup;
use crate::kernel::editor::{OutlineItem, OutlineKind};
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Mod, Style as UiStyle};
use crate::ui::core::theme::Theme;
use unicode_width::UnicodeWidthStr;

/// 标题一行，上方空一行与文件列表隔开。
const HEADER_ROWS: u16 = 2;
/// 比这更矮就不显示：放不下几项，反而挤占文件列表。
const MIN_ROWS: u16 = 4;

/// 大纲在侧栏里占多高。优先用文件列表下方的空白；列表很长时最多占五分之二。
pub(super) fn outline_height(available: u16, tree_rows: usize, items: usize) -> u16 {
    if items == 0 {
        return 0;
    }
    let wanted = (items.min(u16::MAX as usize) as u16).saturating_add(HEADER_ROWS);
    let tree_rows = tree_rows.min(u16::MAX as usize) as u16;
    // 列表下方留一行空白：那里可以右键，也是拖放到根目录的位置。
    let unused = available.saturating_sub(tree_rows.saturating_add(1));
    let height = wanted.min(unused.max(available * 2 / 5));
    if height < HEADER_ROWS + MIN_ROWS.min(wanted - HEADER_ROWS) {
        return 0;
    }
    height
}

impl Workbench {
    pub(super) fn paint_outline(&mut self, painter: &mut Painter, area: UiRect) {
        let list = UiRect::new(
            area.x,
            area.y + HEADER_ROWS,
            area.w,
            area.h.saturating_sub(HEADER_ROWS),
        );
        self.frame_layout.outline_list_area = Some(list);

        let cursor_line = self
            .active_editor_tab()
            .map_or(0, |tab| tab.buffer.cursor().0);
        let current = self.outline.follow(cursor_line, list.h as usize);

        let theme = &self.theme.core;
        painter.text_clipped(
            Pos::new(area.x, area.y + 1),
            " OUTLINE",
            UiStyle::default()
                .fg(theme.palette_muted_fg)
                .add_mod(Mod::BOLD),
            area,
        );

        let start = self.outline.scroll();
        let visible = self.outline.items().iter().enumerate().skip(start);
        for (y, (index, item)) in (list.y..list.bottom()).zip(visible) {
            paint_item(
                painter,
                UiRect::new(list.x, y, list.w, 1),
                item,
                current == Some(index),
                theme,
            );
        }
    }
}

fn paint_item(
    painter: &mut Painter,
    row: UiRect,
    item: &OutlineItem,
    current: bool,
    theme: &Theme,
) {
    let (icon, icon_color) = item_icon(item.kind, theme);
    if current {
        painter.text_clipped(
            Pos::new(row.x, row.y),
            "\u{258E}",
            UiStyle::default().fg(theme.focus_border),
            row,
        );
    }
    let mut x = row.x + 1 + (item.level.min(8) as u16) * 2;
    painter.text_clipped(
        Pos::new(x, row.y),
        icon,
        UiStyle::default().fg(icon_color),
        row,
    );
    x += icon.width() as u16 + 1;

    let style = if current {
        UiStyle::default().fg(theme.header_fg).add_mod(Mod::BOLD)
    } else {
        UiStyle::default().fg(theme.palette_fg)
    };
    painter.text_clipped(Pos::new(x, row.y), item.name.as_str(), style, row);
}

pub(super) fn item_icon(kind: OutlineKind, theme: &Theme) -> (&'static str, Color) {
    match kind {
        OutlineKind::Function => ("ƒ", theme.syntax_fg(SyntaxColorGroup::Function)),
        OutlineKind::Type => ("◆", theme.syntax_fg(SyntaxColorGroup::Type)),
        OutlineKind::Group => ("◇", theme.syntax_fg(SyntaxColorGroup::Namespace)),
        OutlineKind::Heading => ("#", theme.md_heading1_fg),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/outline.rs"]
mod tests;
