//! 编辑区里的诊断：波浪线的位置、行尾消息和行号颜色。

use crate::core::text_window;
use crate::kernel::editor::{EditorTabState, TabDiagnostic};
use crate::kernel::ProblemSeverity;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::{severity_color, severity_icon, single_line};
use unicode_width::UnicodeWidthStr;

/// 当前屏幕上的诊断，按行取用。
pub(super) struct LineDiagnostics<'a> {
    items: Vec<&'a TabDiagnostic>,
}

/// 一行里要画波浪线的一段，单位是行内字节。
pub(super) struct Underline {
    pub start: usize,
    pub end: usize,
    pub severity: ProblemSeverity,
}

impl<'a> LineDiagnostics<'a> {
    pub(super) fn collect(tab: &'a EditorTabState, visible_lines: &[usize]) -> Self {
        let (Some(first), Some(last)) = (visible_lines.first(), visible_lines.last()) else {
            return Self { items: Vec::new() };
        };
        let (start, _) = line_chars(tab, *first);
        let (_, end) = line_chars(tab, *last);
        Self {
            items: tab.diagnostics().in_range(start, end).collect(),
        }
    }

    /// 从这一行开始的诊断里最严重的一条，以及另外还有几条。提示类的只画波浪线。
    pub(super) fn shown_at(
        &self,
        tab: &EditorTabState,
        row: usize,
    ) -> Option<(&'a TabDiagnostic, usize)> {
        if self.items.is_empty() {
            return None;
        }
        let (start, end) = line_chars(tab, row);
        let mut found: Vec<&TabDiagnostic> = self
            .items
            .iter()
            .copied()
            .filter(|item| (start..end).contains(&item.start))
            .filter(|item| item.severity != ProblemSeverity::Hint)
            .collect();
        found.sort_by_key(|item| item.severity);
        let worst = *found.first()?;
        // 同一处常有内容相同的几条（来自不同的检查），不重复计数。
        found.dedup_by_key(|item| (item.severity, item.start, item.message.as_str()));
        Some((worst, found.len() - 1))
    }

    pub(super) fn underlines(&self, tab: &EditorTabState, row: usize) -> Vec<Underline> {
        if self.items.is_empty() {
            return Vec::new();
        }
        let rope = tab.buffer.rope();
        let (line_start, line_end) = line_chars(tab, row);
        let line_end = line_end.min(rope.len_chars());
        // 跨行的诊断不画在缩进空白上。
        let indent = rope
            .slice(line_start..line_end)
            .chars()
            .take_while(|ch| ch.is_whitespace())
            .count();
        let line_byte = rope.char_to_byte(line_start);
        self.items
            .iter()
            .filter(|item| item.start < line_end && item.end > line_start)
            .map(|item| {
                let start = if item.start < line_start {
                    line_start + indent
                } else {
                    item.start
                };
                Underline {
                    start: rope.char_to_byte(start) - line_byte,
                    end: rope.char_to_byte(item.end.min(line_end)) - line_byte,
                    severity: item.severity,
                }
            })
            .collect()
    }
}

/// 一行的字符范围，含行尾换行符。
fn line_chars(tab: &EditorTabState, row: usize) -> (usize, usize) {
    let rope = tab.buffer.rope();
    let last = rope.len_lines();
    let start = rope.line_to_char(row.min(last));
    let end = rope.line_to_char((row + 1).min(last));
    // 文件最后一行可能是空的，仍要能放下标在文件末尾的诊断。
    (start, end.max(start + 1))
}

/// 行尾的诊断消息；剩余宽度太窄就不画，免得只露出半个词。
pub(super) fn paint_diagnostic_message(
    painter: &mut Painter,
    area: Rect,
    diagnostic: &TabDiagnostic,
    more: usize,
    base_style: Style,
    theme: &Theme,
) {
    const GAP: u16 = 3;
    const MIN_WIDTH: u16 = 10;
    if area.w < GAP + MIN_WIDTH {
        return;
    }
    let mut text = format!(
        "{} {}",
        severity_icon(diagnostic.severity),
        single_line(&diagnostic.message)
    );
    let width = (area.w - GAP) as usize;
    let suffix = if more > 0 {
        format!(" (+{more})")
    } else {
        String::new()
    };
    let room = width.saturating_sub(suffix.width());
    if text.width() > room {
        text.truncate(text_window::truncate_to_width(
            &text,
            room.saturating_sub(1),
        ));
        text.push('…');
    }
    text.push_str(&suffix);
    let style = base_style
        .fg(severity_color(theme, diagnostic.severity))
        .add_mod(Mod::ITALIC);
    painter.text_clipped(Pos::new(area.x + GAP, area.y), text, style, area);
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/diagnostics.rs"]
mod tests;
