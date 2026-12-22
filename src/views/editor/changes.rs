//! 和上次提交相比的改动：行号旁边的标记，以及摊开之后显示的旧内容。

use crate::kernel::editor::{EditorTabState, LineChange, OldRow, ScreenRow};
use crate::models::Hunk;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::doc::{paint_doc_line, DocLine, DocSpanKind};
use unicode_width::UnicodeWidthStr;

use super::layout::EditorPaneLayout;

/// 摊开的旧内容最上面一行里能点的按钮。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeButton {
    Revert,
    Close,
}

const BUTTONS: [(ChangeButton, &str); 2] = [
    (ChangeButton::Revert, " Revert "),
    (ChangeButton::Close, " ✕ "),
];

/// 各个按钮在 `row` 这一行里的位置，靠右排。
pub fn right_aligned<T: Copy>(
    row: Rect,
    buttons: &'static [(T, &'static str)],
) -> impl Iterator<Item = (T, &'static str, Rect)> {
    let width = |label: &str| label.width() as u16;
    let total: u16 = buttons.iter().map(|(_, label)| width(label)).sum();
    let mut x = row.right().saturating_sub(total).max(row.x);
    buttons.iter().map(move |&(button, label)| {
        let area = Rect::new(x, row.y, width(label), 1);
        x += width(label);
        (button, label, area)
    })
}

/// 点在 `row` 这一行的第 `x` 列，点到了哪个按钮。
pub fn change_button_at(row: Rect, x: u16) -> Option<ChangeButton> {
    let mut buttons = right_aligned(row, &BUTTONS);
    let hit = buttons.find(|(_, _, area)| area.contains(Pos::new(x, row.y)));
    hit.map(|(button, ..)| button)
}

pub fn change_color(theme: &Theme, change: LineChange) -> Color {
    match change {
        LineChange::Added => theme.added_fg,
        LineChange::Modified => theme.modified_fg,
        LineChange::DeletedAbove | LineChange::DeletedBelow => theme.deleted_fg,
    }
}

/// 行号右边的一格：改过的行画一条竖线，删掉内容的地方在上沿或下沿画一道。
pub(super) fn paint_change_mark(
    painter: &mut Painter,
    at: Rect,
    change: LineChange,
    theme: &Theme,
) {
    let symbol = match change {
        LineChange::Added | LineChange::Modified => "▎",
        LineChange::DeletedAbove => "▔",
        LineChange::DeletedBelow => "▁",
    };
    let style = Style::default()
        .bg(theme.editor_bg)
        .fg(change_color(theme, change));
    painter.text_clipped(Pos::new(at.x, at.y), symbol, style, at);
}

/// 画出屏幕上所有摊开的旧内容。
pub(super) fn paint_old_rows(
    painter: &mut Painter,
    layout: &EditorPaneLayout,
    tab: &EditorTabState,
    rows: &[ScreenRow],
    (skip, tab_size): (u32, u8),
    theme: &Theme,
) {
    let area = layout.content_area;
    let Some(changes) = tab.changes().filter(|changes| changes.has_open()) else {
        return;
    };
    for (y, row) in (area.y..area.bottom()).zip(rows) {
        let line = Rect::new(area.x, y, area.w, 1);
        match tab.old_row(*row) {
            Some(OldRow::Header(hunk)) => paint_header(painter, line, hunk, theme),
            Some(OldRow::Line(old)) => {
                let base = Style::default().bg(theme.deleted_bg).fg(theme.palette_fg);
                painter.fill_rect(line, base);
                let columns = skip..skip + u32::from(area.w);
                let (text, highlights) = changes.old_line(old, &columns, tab_size);
                let mut doc = DocLine::code(&text, &highlights);
                for removed in changes.replaced_words(old, tab.buffer.rope()).0 {
                    doc.mark_source(removed, DocSpanKind::Removed);
                }
                paint_doc_line(painter, line, &doc, skip, tab_size, theme, base);

                let gutter = Rect::new(layout.gutter_area.x, y, layout.gutter_area.w, 1);
                let sign = Pos::new(gutter.right().saturating_sub(2).max(gutter.x), y);
                painter.text_clipped(sign, "-", Style::default().fg(theme.deleted_fg), gutter);
            }
            None => {}
        }
    }
}

fn paint_header(painter: &mut Painter, row: Rect, hunk: &Hunk, theme: &Theme) {
    let base = Style::default()
        .bg(theme.tab_bar_bg)
        .fg(theme.palette_muted_fg);
    painter.fill_rect(row, base);
    let lines = |count: usize| match count {
        1 => "1 line".to_string(),
        count => format!("{count} lines"),
    };
    let (old, new) = (hunk.old.len(), hunk.new.len());
    let text = match (old, new) {
        (0, _) => format!("{} added", lines(new)),
        (_, 0) => format!("{} removed", lines(old)),
        _ if old == new => format!("{} changed", lines(new)),
        _ => format!("{} changed, was {}", lines(new), lines(old)),
    };
    painter.text_clipped(Pos::new(row.x, row.y), text, base, row);
    for (button, label, area) in right_aligned(row, &BUTTONS) {
        let style = match button {
            ChangeButton::Revert => base.fg(theme.deleted_fg).add_mod(Mod::BOLD),
            ChangeButton::Close => base,
        };
        painter.text_clipped(Pos::new(area.x, area.y), label, style, row);
    }
}
