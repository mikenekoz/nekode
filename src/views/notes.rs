//! 底部的批注栏：指着哪几处代码，意见写了什么。

use crate::core::grapheme::graphemes;
use crate::core::text_window::keep_tail;
use crate::kernel::code_block::location;
use crate::kernel::notes::{Note, NoteMark, Place, Side, Writing};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use crate::ui::core::theme::Theme;
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

/// 位置和意见各自最多占几行，再多就滚动。
const MAX_PLACE_ROWS: u16 = 4;
const MAX_TEXT_ROWS: u16 = 6;
/// 上下边框。
const FRAME_ROWS: u16 = 2;
const REMOVE: &str = "×";
const PLACEHOLDER: &str = "Your question or comment";

/// 批注栏里各样东西在哪。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteBarLayout {
    pub area: Rect,
    /// 每个看得见的位置：所在的行、第几个、去掉它的按钮。
    pub places: Vec<(Rect, usize, Rect)>,
    pub text: Rect,
    /// 意见折成的每一行，字节范围。
    lines: Vec<Range<usize>>,
    first_line: usize,
}

/// 里面放字的地方有多宽。
fn inner(area: Rect) -> Rect {
    let (_, inner) = area.split_left(2);
    let (_, inner) = inner.split_top(1);
    let (inner, _) = inner.split_bottom(1);
    inner.split_left(inner.w.saturating_sub(1)).0
}

impl NoteBarLayout {
    /// 想要几行高；`width` 是整个栏的宽度。
    pub fn height(note: &Note, width: u16) -> u16 {
        let lines = wrap(&note.text, inner(Rect::new(0, 0, width, 3)).w);
        let places = (note.places.len() as u16).min(MAX_PLACE_ROWS);
        FRAME_ROWS + places + (lines.len() as u16).min(MAX_TEXT_ROWS)
    }

    pub fn new(area: Rect, note: &Note, writing: Writing) -> Self {
        let inner = inner(area);
        let lines = wrap(&note.text, inner.w);
        // 地方不够时先保证看得见正在写的字。
        let text_rows = (lines.len() as u16).min(MAX_TEXT_ROWS).min(inner.h);
        let (places, text) = inner.split_bottom(text_rows);

        let shown = usize::from(places.h);
        let count = note.places.len();
        // 新加的在末尾，平时看得见末尾那几个；选中的总看得见。
        let first = count.saturating_sub(shown);
        let first = writing.place.map_or(first, |place| first.min(place));
        let rows = (places.y..places.bottom()).zip(first..count);
        let places = rows.map(|(y, index)| {
            let row = Rect::new(places.x, y, places.w, 1);
            let width = row.w.saturating_sub(REMOVE.width() as u16 + 1);
            (row, index, row.split_left(width).1)
        });

        let line = line_of(&lines, writing.cursor);
        Self {
            area,
            places: places.collect(),
            text,
            first_line: (line + 1).saturating_sub(text_rows.into()),
            lines,
        }
    }

    /// 光标画在哪。
    pub fn caret(&self, note: &Note, cursor: usize) -> Option<Pos> {
        let line = line_of(&self.lines, cursor);
        let row = line.checked_sub(self.first_line)?;
        let column = note.text[self.lines[line].start..cursor].width();
        let at = Pos::new(self.text.x + column as u16, self.text.y + row as u16);
        self.text.contains(at).then_some(at)
    }

    /// 点在 `at` 时，光标该放到意见的第几个字节。
    pub fn cursor_at(&self, note: &Note, at: Pos) -> Option<usize> {
        if !self.text.contains(at) {
            return None;
        }
        let line = self.first_line + usize::from(at.y - self.text.y);
        let line = self.lines.get(line).or(self.lines.last())?;
        Some(at_column(&note.text, line, usize::from(at.x - self.text.x)))
    }

    /// 往上或往下一行，光标该放到哪；已经在头一行或末一行时没有。
    pub fn step_line(&self, note: &Note, cursor: usize, down: bool) -> Option<usize> {
        let line = line_of(&self.lines, cursor);
        let column = note.text[self.lines[line].start..cursor].width();
        let next = match down {
            true => line + 1,
            false => line.checked_sub(1)?,
        };
        Some(at_column(&note.text, self.lines.get(next)?, column))
    }
}

/// 折成每行不超过 `width` 格，尽量不把单词拆开。和显示说明文字不同，一个空格也不能少，
/// 光标才对得上；每行留一格给光标。至少有一行。
fn wrap(text: &str, width: u16) -> Vec<Range<usize>> {
    let width = usize::from(width).saturating_sub(1).max(1);
    let mut lines = Vec::new();
    let (mut start, mut at, mut used) = (0, 0, 0);
    // 这一行里最后一个空格的后面。
    let mut word = 0;
    for grapheme in graphemes(text) {
        let grapheme_width = grapheme.width();
        if used + grapheme_width > width && at > start {
            let end = if word > start { word } else { at };
            lines.push(start..end);
            start = end;
            used = text[start..at].width();
        }
        at += grapheme.len();
        used += grapheme_width;
        // 中文字之间哪里都能断开。
        if grapheme == " " || grapheme_width > 1 {
            word = at;
        }
    }
    lines.push(start..text.len());
    lines
}

/// 光标在第几行；正好在两行中间时算后一行。
fn line_of(lines: &[Range<usize>], cursor: usize) -> usize {
    let after = lines.partition_point(|line| line.start <= cursor);
    after.saturating_sub(1)
}

/// 一行里第 `column` 格处的字节偏移。
fn at_column(text: &str, line: &Range<usize>, column: usize) -> usize {
    let mut used = 0;
    let mut at = line.start;
    for grapheme in graphemes(&text[line.clone()]) {
        used += grapheme.width();
        if used > column {
            break;
        }
        at += grapheme.len();
    }
    // 折行处的末尾就是下一行的开头，停在最后一个字前面才还在这一行。
    let is_last = line.end == text.len();
    match at == line.end && !is_last {
        true => at - graphemes(&text[line.clone()]).last().map_or(0, str::len),
        false => at,
    }
}

pub fn count_cites(count: usize) -> String {
    match count {
        1 => "1 cite".to_string(),
        _ => format!("{count} cites"),
    }
}

/// 位置写成一行字：`src/main.rs:80-95 (before)`，历史提交里的是 `src/main.rs:80 @8ed45dd`。
pub fn place_label(place: &Place, file: &str) -> String {
    let commit = place.commit.as_ref();
    let commit = commit.map_or(String::new(), |commit| format!(" @{}", commit.short));
    let remark = match place.side {
        Side::Before => " (before)",
        Side::Now if place.is_changed => " (changed)",
        Side::Now => "",
    };
    format!("{}{commit}{remark}", location(file, &place.rows))
}

/// 行号旁的批注标记：菱形在第一行，虚线连到最后一行；代码已经改过的是空心的。
/// 改动标记是贴边的实线，诊断是行号的颜色，都不会看混。
pub(super) fn paint_note_mark(
    painter: &mut Painter,
    at: Pos,
    mark: &NoteMark,
    row: usize,
    theme: &Theme,
) {
    let (symbol, color) = match (mark.is_changed, row == mark.rows.start) {
        (false, true) => ("◆", theme.accent_fg),
        (true, true) => ("◇", theme.warning_fg),
        (false, false) => ("╎", theme.accent_fg),
        (true, false) => ("╎", theme.warning_fg),
    };
    let style = Style::default().fg(color);
    painter.text_clipped(at, symbol, style, Rect::new(at.x, at.y, 1, 1));
}

pub struct NoteBarPainter<'a> {
    pub note: &'a Note,
    pub writing: Writing,
    /// 正在往里打字。
    pub is_focused: bool,
    /// 每个位置的文件名。
    pub files: Vec<String>,
    /// 底边上写的按键说明。
    pub hint: String,
    pub theme: &'a Theme,
}

impl NoteBarPainter<'_> {
    pub fn paint(&self, painter: &mut Painter, layout: &NoteBarLayout) {
        let theme = self.theme;
        let area = layout.area;
        let base = Style::default().bg(theme.popup_bg).fg(theme.palette_fg);
        let muted = base.fg(theme.palette_muted_fg);
        let border = base.fg(match self.is_focused {
            true => theme.focus_border,
            false => theme.separator,
        });
        painter.fill_rect(area, base);
        if area.h < FRAME_ROWS {
            return;
        }
        let title = if self.note.is_draft {
            "Note"
        } else {
            "Edit Note"
        };
        // 写明这条引用了几处，免得以为又开了一条新的。
        let title = format!("{title} · {}", count_cites(self.note.places.len()));
        let title_style = base.fg(theme.header_fg).add_mod(Mod::BOLD);
        paint_edge(
            painter,
            area.split_top(1).0,
            "┌",
            border,
            &title,
            title_style,
        );
        let sides = area.h - FRAME_ROWS;
        painter.vline(Pos::new(area.x, area.y + 1), sides, '│', border);
        paint_edge(
            painter,
            area.split_bottom(1).1,
            "└",
            border,
            &self.hint,
            muted,
        );

        for (row, index, remove) in &layout.places {
            let is_selected = self.writing.place == Some(*index) && self.is_focused;
            let style = match is_selected {
                true => base
                    .bg(theme.palette_selected_bg)
                    .fg(theme.palette_selected_fg),
                false => base,
            };
            painter.fill_rect(*row, style);
            let number = format!("[{}] ", index + 1);
            let at = Pos::new(row.x, row.y);
            let accent = if is_selected {
                style
            } else {
                base.fg(theme.accent_fg)
            };
            painter.text_clipped(at, number.as_str(), accent, *row);
            let place = &self.note.places[*index];
            let x = row.x + number.width() as u16;
            let clip = Rect::new(x, row.y, remove.x.saturating_sub(x), 1).intersect(*row);
            let label = keep_tail(&place_label(place, &self.files[*index]), clip.w.into());
            let label_style = match place.is_changed && !is_selected {
                true => base.fg(theme.warning_fg),
                false => style,
            };
            painter.text_clipped(Pos::new(x, row.y), label, label_style, clip);
            let remove_style = if is_selected { style } else { muted };
            painter.text_clipped(Pos::new(remove.x, remove.y), REMOVE, remove_style, *remove);
        }

        let text = layout.text;
        if self.note.text.is_empty() {
            painter.text_clipped(Pos::new(text.x, text.y), PLACEHOLDER, muted, text);
        }
        let lines = layout.lines.iter().skip(layout.first_line);
        for (y, line) in (text.y..text.bottom()).zip(lines) {
            let line = &self.note.text[line.clone()];
            painter.text_clipped(Pos::new(text.x, y), line, base, text);
        }
    }
}

/// 上边或下边：角、一段字、一条线。
fn paint_edge(
    painter: &mut Painter,
    row: Rect,
    corner: &str,
    border: Style,
    label: &str,
    style: Style,
) {
    painter.text_clipped(Pos::new(row.x, row.y), corner, border, row);
    let label = format!(" {label} ");
    let x = row.x + 1;
    painter.text_clipped(Pos::new(x, row.y), label.as_str(), style, row);
    let x = x.saturating_add(label.width() as u16);
    let line = "─".repeat(row.right().saturating_sub(x).into());
    painter.text_clipped(Pos::new(x, row.y), line, border, row);
}

#[cfg(test)]
#[path = "../../tests/unit/views/notes.rs"]
mod tests;
