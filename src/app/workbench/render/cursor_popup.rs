//! 跟着光标的浮窗：悬停说明、参数提示、补全列表和它的说明。

use super::super::state::ShownHover;
use super::super::Workbench;
use super::{paint_popup, popup_style};
use crate::core::color::SyntaxColorGroup;
use crate::core::text_window::wrap;
use crate::kernel::completion::CompletionItem;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::layout::Insets;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::Color;
use crate::ui::core::theme::Theme;
use crate::views::doc::{paint_doc_line, paint_doc_lines, DocSpan, DocSpanKind};
use crate::views::{compute_editor_pane_layout, cursor_position_editor};
use unicode_width::UnicodeWidthStr;

const MAX_TEXT_WIDTH: u16 = 120;
const MAX_SIGNATURE_ROWS: usize = 4;
const MAX_COMPLETION_ROWS: usize = 8;
/// 补全列表最宽多少列，再长的附加信息截掉，好在旁边留出放说明的地方。
const MAX_COMPLETION_WIDTH: usize = 64;
const MAX_DOC_ROWS: u16 = 15;
/// 给还没查到的“用在哪里”留这么多行，好决定窗口放在哪边。
const USAGES_ROWS: u16 = 20;
/// 补全列表右边至少剩这么宽，说明才放在右边。
const MIN_SIDE_DOC_WIDTH: u16 = 30;

impl Workbench {
    pub(super) fn paint_hover_popup(&mut self, painter: &mut Painter, screen: Rect) {
        let cursor = self.ui.hover_popup.last_anchor;
        let cursor = cursor.or_else(|| self.cursor_on_screen());
        let popup = &mut self.ui.hover_popup;
        let Some(cursor) = cursor else {
            return popup.hide();
        };
        let state = self.store.state();
        let hover = &state.ui.hover;

        let max_width = screen.w.saturating_sub(2).min(MAX_TEXT_WIDTH);
        let tab_size = state.editor.config.tab_size;
        let text = popup.text.get(hover, max_width, tab_size);
        // 再长就滚动着看。
        let max_height = (screen.h * 2 / 3).max(5);
        let height = rows(text.lines.len()).saturating_add(2).min(max_height);
        let mut size = (text.width + 2, height);
        let level = (hover.session, hover.trail.len());
        let before = popup.shown.filter(|shown| shown.root == hover.root);
        match before {
            Some(shown) if shown.level == level => {}
            Some(shown) => popup.change_level(shown.level.1, level.1),
            None => popup.change_level(0, 0),
        }
        let settled = before.filter(|shown| shown.is_settled);
        let is_below = match settled {
            // 用在哪里最后才到，窗口变长了也不换边；点进去看别的类型时不变小，
            // 不然鼠标就到窗口外面了。
            Some(shown) => {
                size = (size.0.max(shown.size.0), size.1.max(shown.size.1));
                shown.is_below
            }
            None => {
                let to_come = if hover.awaits_usages { USAGES_ROWS } else { 0 };
                opens_below(screen, cursor.1, (height + to_come).min(max_height), false)
            }
        };
        popup.shown = Some(ShownHover {
            root: hover.root,
            level,
            is_settled: settled.is_some() || hover.card.is_some(),
            is_below,
            size,
        });
        let area = beside(screen, cursor, size, is_below);
        let inner = area.inset(Insets::all(1));
        if inner.is_empty() {
            return;
        }
        let theme = &self.theme.core;
        let base = popup_style(theme);
        paint_popup(painter, theme, area);
        let first = popup.viewport.show(area, inner.h, text.lines.len());
        paint_doc_lines(painter, inner, &text.lines[first..], tab_size, theme, base);

        if let Some((x, _, thumb)) = popup.viewport.scrollbar() {
            let style = base.fg(theme.palette_muted_fg);
            let height = thumb.end - thumb.start;
            painter.vline(Pos::new(x, thumb.start), height, '▐', style);
        }

        let pointed = popup.mouse.and_then(|(x, y)| popup.viewport.text_at(x, y));
        let link = pointed.and_then(|(row, column)| Some((row, text.link_at(row, column)?.1)));
        if let Some((row, range)) = link {
            let mut line = text.lines[row].clone();
            let kind = DocSpanKind::Pointed;
            line.spans.push(DocSpan { range, kind });
            let y = inner.y + (row - first) as u16;
            let row = Rect::new(inner.x, y, inner.w, 1);
            paint_doc_line(painter, row, &line, 0, tab_size, theme, base);
        }
    }

    pub(super) fn paint_signature_help_popup(&self, painter: &mut Painter, screen: Rect) {
        let ui = &self.store.state().ui;
        let (Some(text), Some(cursor)) = (&ui.signature_help.text, self.cursor_on_screen()) else {
            return;
        };
        let max_width = screen.w.saturating_sub(2).min(MAX_TEXT_WIDTH);
        let lines = text.lines().flat_map(|line| wrap(line, max_width.into()));
        let lines: Vec<&str> = lines.take(MAX_SIGNATURE_ROWS).collect();
        let width = lines.iter().map(|line| line.width()).max().unwrap_or(0) as u16;
        let size = (width + 2, rows(lines.len()) + 2);
        // 下面留给补全列表。
        let area = beside_cursor(screen, cursor, size, ui.completion.visible);
        let inner = area.inset(Insets::all(1));
        if inner.is_empty() {
            return;
        }
        let base = popup_style(&self.theme.core);
        paint_popup(painter, &self.theme.core, area);
        for (y, line) in (inner.y..inner.bottom()).zip(lines) {
            painter.text_clipped(Pos::new(inner.x, y), line, base, inner);
        }
    }

    pub(super) fn paint_completion_popup(&mut self, painter: &mut Painter, screen: Rect) {
        self.ui.completion_doc.viewport.hide();
        let completion = &self.store.state().ui.completion;
        let len = completion.visible_len();
        let (Some(cursor), 1..) = (self.cursor_on_screen(), len) else {
            return;
        };
        let theme = &self.theme.core;
        let selected = completion.selected.min(len - 1);
        let first = (selected + 1).saturating_sub(MAX_COMPLETION_ROWS);
        let shown = (first..len).take(MAX_COMPLETION_ROWS);
        let shown = shown.filter_map(|index| Some((index, completion.visible_item(index)?)));
        let shown: Vec<_> = shown
            .map(|(index, item)| (index, item, detail(item)))
            .collect();

        // 图标、名字、附加信息各占一列。
        let label_width = shown.iter().map(|(_, item, _)| item.raw.label.width());
        let label_width = label_width.max().unwrap_or(0);
        let detail_width = shown.iter().map(|(.., detail)| detail.width());
        let detail_width = detail_width.max().filter(|width| *width > 0);
        let width = 3 + label_width + 1;
        let width = detail_width.map_or(width, |detail| {
            (width + 1 + detail + 1).min(width.max(MAX_COMPLETION_WIDTH))
        });
        let size = (width.min(screen.w.into()) as u16, rows(shown.len()));
        let area = beside_cursor(screen, cursor, size, false);
        let base = popup_style(theme);
        paint_popup(painter, theme, area);
        for (y, (index, item, detail)) in (area.y..area.bottom()).zip(&shown) {
            let row = Rect::new(area.x, y, area.w, 1);
            let base = match *index == selected {
                true => base.bg(theme.palette_selected_bg),
                false => base,
            };
            painter.fill_rect(row, base);
            let (icon, color) = completion_icon(item.raw.kind, theme);
            painter.text_clipped(Pos::new(row.x + 1, y), icon, base.fg(color), row);
            let label = Rect::new(row.x + 3, y, row.w.saturating_sub(4), 1);
            painter.text_clipped(Pos::new(label.x, y), item.raw.label.as_str(), base, label);
            let detail_x = label.x + label_width as u16 + 2;
            let muted = base.fg(theme.palette_muted_fg);
            painter.text_clipped(Pos::new(detail_x, y), detail.as_str(), muted, label);
        }

        // 没有说明时，列表里放不下的附加信息也在旁边显示完整的。
        let is_cut = |detail: &str| 3 + label_width + 2 + detail.width() + 1 > area.w.into();
        let docs = completion.visible_item(selected).and_then(|item| {
            let docs = item.raw.documentation.as_deref();
            let docs = docs.filter(|docs| !docs.trim().is_empty());
            docs.or(item.raw.detail.as_deref().filter(|detail| is_cut(detail)))
        });
        if let Some(docs) = docs.map(str::to_string) {
            self.paint_completion_doc(painter, screen, area, cursor.1, &docs);
        }
    }

    /// 放在列表右边；右边太窄就放到上面或下面，不盖住列表和光标。太长就滚动着看。
    fn paint_completion_doc(
        &mut self,
        painter: &mut Painter,
        screen: Rect,
        list: Rect,
        cursor_y: u16,
        markdown: &str,
    ) {
        let side = screen.right() - list.right();
        let is_beside = side > MIN_SIDE_DOC_WIDTH;
        let max_width = if is_beside { side } else { screen.w };
        let max_width = max_width.saturating_sub(2).min(MAX_TEXT_WIDTH);
        let tab_size = self.store.state().editor.config.tab_size;
        let popup = &mut self.ui.completion_doc;
        let (text, is_new) = popup.text.get(markdown, max_width, tab_size);
        if is_new {
            popup.viewport.scroll_to_top();
        }
        let size = (text.width + 2, rows(text.lines.len()).min(MAX_DOC_ROWS));
        let area = match is_beside {
            true => doc_beside(screen, list, cursor_y, size),
            false => doc_above_or_below(screen, list, cursor_y, size),
        };
        if area.is_empty() {
            return;
        }
        let theme = &self.theme.core;
        let base = popup_style(theme);
        paint_popup(painter, theme, area);
        if is_beside {
            let separator = base.fg(theme.separator);
            painter.vline(Pos::new(area.x, area.y), area.h, '│', separator);
        }
        let first = popup.viewport.show(area, area.h, text.lines.len());
        let inner = Rect::new(area.x + 1, area.y, area.w - 2, area.h);
        paint_doc_lines(painter, inner, &text.lines[first..], tab_size, theme, base);
    }

    pub(in crate::app::workbench) fn cursor_on_screen(&self) -> Option<(u16, u16)> {
        let editor = &self.store.state().editor;
        let pane = &editor.pane;
        let area = self.frame_layout.editor_area?;
        let layout = compute_editor_pane_layout(area, pane, &editor.config);
        cursor_position_editor(&layout, pane, &editor.config)
    }
}

fn rows(len: usize) -> u16 {
    len.min(1000) as u16
}

/// 放在光标下面，放不下就放上面；`prefers_above` 反过来。都放不下时选宽敞的一边，变矮一些。
fn beside_cursor(screen: Rect, cursor: (u16, u16), size: (u16, u16), prefers_above: bool) -> Rect {
    let is_below = opens_below(screen, cursor.1, size.1, prefers_above);
    beside(screen, cursor, size, is_below)
}

fn opens_below(screen: Rect, y: u16, height: u16, prefers_above: bool) -> bool {
    let above = y.saturating_sub(screen.y);
    let below = screen.bottom().saturating_sub(y + 1);
    match (height <= above, height <= below) {
        (true, true) => !prefers_above,
        (false, false) => below >= above,
        (_, fits_below) => fits_below,
    }
}

fn beside(screen: Rect, (x, y): (u16, u16), (width, height): (u16, u16), is_below: bool) -> Rect {
    let above = y.saturating_sub(screen.y);
    let below = screen.bottom().saturating_sub(y + 1);
    let width = width.min(screen.w);
    let height = height.min(if is_below { below } else { above });
    let top = if is_below { y + 1 } else { y - height };
    let left = x.min(screen.right() - width).max(screen.x);
    Rect::new(left, top, width, height)
}

/// 和列表靠光标的那一头对齐。
fn doc_beside(screen: Rect, list: Rect, cursor_y: u16, (width, height): (u16, u16)) -> Rect {
    if list.y > cursor_y {
        let height = height.min(screen.bottom() - list.y);
        return Rect::new(list.right(), list.y, width, height);
    }
    let height = height.min(list.bottom() - screen.y);
    Rect::new(list.right(), list.bottom() - height, width, height)
}

/// 和列表左对齐，与光标、列表之间空一行。
fn doc_above_or_below(
    screen: Rect,
    list: Rect,
    cursor_y: u16,
    (width, height): (u16, u16),
) -> Rect {
    let above = cursor_y.min(list.y).saturating_sub(screen.y + 1);
    let below_y = (cursor_y + 1).max(list.bottom()) + 1;
    let below = screen.bottom().saturating_sub(below_y);
    let height = height.min(above.max(below));
    let y = if below >= above {
        below_y
    } else {
        screen.y + above - height
    };
    let x = list.x.min(screen.right() - width.min(screen.w));
    Rect::new(x, y, width, height)
}

/// 没有附加信息时显示会插入什么，好分清名字相同的几项（例如 Java 的两个 `class`）。
fn detail(item: &CompletionItem) -> String {
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let detail = item.raw.detail.as_deref().map(one_line).unwrap_or_default();
    if !detail.is_empty() {
        return detail;
    }
    let inserted = one_line(&item.insertion.text);
    match inserted == item.raw.label {
        true => String::new(),
        false => inserted,
    }
}

/// 类别的编号来自 LSP 的 `CompletionItemKind`；图标和大纲里的一致。
fn completion_icon(kind: Option<u32>, theme: &Theme) -> (&'static str, Color) {
    let (icon, group) = match kind {
        Some(2..=4) => ("ƒ", SyntaxColorGroup::Function),
        Some(5 | 10 | 20 | 23) => ("▪", SyntaxColorGroup::Variable),
        Some(6 | 12 | 18) => ("•", SyntaxColorGroup::Variable),
        Some(7 | 8 | 13 | 22 | 25) => ("◆", SyntaxColorGroup::Type),
        Some(9 | 17 | 19) => ("◇", SyntaxColorGroup::Namespace),
        Some(11 | 16 | 21) => ("▪", SyntaxColorGroup::Constant),
        Some(14 | 24) => ("›", SyntaxColorGroup::Keyword),
        Some(15) => ("≡", SyntaxColorGroup::Macro),
        _ => return ("·", theme.palette_muted_fg),
    };
    (icon, theme.syntax_fg(group))
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/cursor_popup.rs"]
mod tests;
