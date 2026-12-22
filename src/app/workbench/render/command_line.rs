use super::super::Workbench;
use super::{highlight_matches, paint_popup};
use crate::core::text_window::window;
use crate::kernel::command_line::{Choice, CommandLineState, CommandMatch};
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::Style as UiStyle;
use unicode_width::UnicodeWidthStr;

const MAX_COMPLETIONS: usize = 10;
/// 候选列表再宽，右边的快捷键就离名称太远了。
const MAX_WIDTH: u16 = 64;
const PROMPT: &str = ":";
const HINT: &str = "Type a command or a line number";
const VIM_HINT: &str = "Type a command, Tab completes it";

/// 输入框放得下的那一段，从第几个字节到第几个字节。
fn shown_input(line: &CommandLineState, area: UiRect) -> (usize, usize) {
    let width = area.w.saturating_sub(2) as usize;
    window(&line.input, line.cursor, width)
}

impl Workbench {
    /// vim 风格 `:` 命令行，占据状态栏那一行；上方浮出候选。
    /// 由 F1 / Ctrl+Shift+P 唤起，vim 模式里也可以按 `:`。
    pub(super) fn paint_command_line(&mut self, painter: &mut Painter, area: UiRect) {
        if area.is_empty() {
            return;
        }
        // 候选先画，它的阴影不会落在命令行上。
        self.paint_command_matches(painter, area);
        let theme = &self.theme.core;
        let line = &self.store.state().ui.command_line;
        let base = UiStyle::default().bg(theme.statusbar_bg);
        painter.fill_rect(area, base.fg(theme.palette_fg));
        let start = Pos::new(area.x, area.y);
        painter.text_clipped(start, PROMPT, base.fg(theme.accent_fg), area);

        let text = Pos::new(area.x + 1, area.y);
        if line.input.is_empty() {
            let hint = if line.is_vim { VIM_HINT } else { HINT };
            painter.text_clipped(text, hint, base.fg(theme.palette_muted_fg), area);
        } else {
            let (start, end) = shown_input(line, area);
            let input = &line.input[start..end];
            painter.text_clipped(text, input, base.fg(theme.palette_fg), area);
        }
    }

    fn paint_command_matches(&mut self, painter: &mut Painter, below: UiRect) {
        let line = &self.store.state().ui.command_line;
        let count = line.matches.len().min(MAX_COMPLETIONS);
        let count = count.min(below.y as usize);
        // 选中的超出窗口时把窗口下移。
        let selected = line.selected.unwrap_or(0);
        let first = (selected + 1).saturating_sub(count);
        let width = below.w.min(MAX_WIDTH);
        let top = below.y - count as u16;

        if count > 0 {
            let area = UiRect::new(below.x, top, width, count as u16);
            paint_popup(painter, &self.theme.core, area);
        }
        let mut areas = Vec::with_capacity(count);
        let matches = line.matches.iter().enumerate().skip(first).take(count);
        for (y, (index, item)) in (top..).zip(matches) {
            let row = UiRect::new(below.x, y, width, 1);
            self.paint_command_match(painter, row, item, line.selected == Some(index));
            areas.push((row, index));
        }
        self.frame_layout.command_matches = areas;
    }

    fn paint_command_match(
        &self,
        painter: &mut Painter,
        row: UiRect,
        item: &CommandMatch,
        selected: bool,
    ) {
        let theme = &self.theme.core;
        let (base, muted) = if selected {
            let base = UiStyle::default().bg(theme.palette_selected_bg);
            let base = base.fg(theme.palette_selected_fg);
            (base, base)
        } else {
            let base = UiStyle::default().bg(theme.popup_bg);
            (base.fg(theme.palette_fg), base.fg(theme.palette_muted_fg))
        };
        painter.fill_rect(row, base);
        if selected {
            let marker = base.fg(theme.focus_border);
            painter.text_clipped(Pos::new(row.x, row.y), "\u{258E}", marker, row);
        }

        let key = match &item.choice {
            Choice::Run(command) => self.key_label_for(command).unwrap_or_default(),
            _ => String::new(),
        };
        let alias = match item.alias {
            "" => String::new(),
            alias => format!(":{alias}  "),
        };
        let shortcut = format!("{alias}{key} ");
        let right = row.right().saturating_sub(shortcut.width() as u16);
        painter.text_clipped(Pos::new(right, row.y), shortcut, muted, row);

        let clip = UiRect::new(row.x, row.y, right.saturating_sub(row.x), 1);
        let mut x = row.x + 1;
        let matched = base.fg(theme.accent_fg);
        for (text, style) in highlight_matches(&item.label, 0, &item.positions, base, matched) {
            painter.text_clipped(Pos::new(x, row.y), text, style, clip);
            x += text.width() as u16;
        }
    }

    pub(super) fn command_line_cursor(&self) -> Option<(u16, u16)> {
        let line = &self.store.state().ui.command_line;
        let area = self.frame_layout.render_area?;
        if !line.active || area.is_empty() {
            return None;
        }
        let (start, _) = shown_input(line, area);
        let before = line.input[start..line.cursor].width();
        let x = area.x as usize + PROMPT.width() + before;
        let x = x.min(area.right() as usize - 1) as u16;
        Some((x, area.bottom() - super::super::STATUS_HEIGHT))
    }
}
