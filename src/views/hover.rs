//! 悬浮窗的排版：写法、注释、用到的类型、用在哪里，各段之间隔一条线。

use super::doc::{DocLine, DocSpan, DocSpanKind};
use super::markdown::{lay_out_markdown, MarkdownText};
use crate::core::text_window::{truncate_to_width, wrap_ranges};
use crate::kernel::editor::{CodeLine, HighlightKind};
use crate::kernel::state::HoverPopupState;
use crate::kernel::symbol_card::{SymbolCard, TypeNote, UsageRow, Usages};
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;

const MAX_TYPES: usize = 3;
/// 一种类型的注释最多占几行，想细看可以跳过去。
const MAX_NOTE_LINES: usize = 2;
const INDENT: &str = "    ";

/// 内容和宽度没变就不用重新排。
#[derive(Debug, Default)]
pub struct HoverTextCache {
    key: Option<(HoverPopupState, u16, u8)>,
    text: Arc<MarkdownText>,
}

impl HoverTextCache {
    /// 每行不超过 `max_width` 列。
    pub fn get(
        &mut self,
        hover: &HoverPopupState,
        max_width: u16,
        tab_size: u8,
    ) -> Arc<MarkdownText> {
        let is_same = |(old, width, tab): &(HoverPopupState, u16, u8)| {
            old == hover && (*width, *tab) == (max_width, tab_size)
        };
        if !self.key.as_ref().is_some_and(is_same) {
            self.key = Some((hover.clone(), max_width, tab_size));
            self.text = Arc::new(lay_out(hover, max_width, tab_size));
        }
        Arc::clone(&self.text)
    }
}

fn lay_out(hover: &HoverPopupState, max_width: u16, tab_size: u8) -> MarkdownText {
    let Some(card) = &hover.card else {
        let text = hover.display_text().unwrap_or_default();
        return lay_out_markdown(&text, max_width, tab_size);
    };
    let layout = Layout {
        max_width: max_width.max(1).into(),
        tab_size,
    };
    let markdown = |text: &Option<String>| layout.markdown(text.as_deref().unwrap_or_default());
    let mut sections = vec![
        layout.head(card, hover),
        layout.types(hover.types.values().flatten()),
        markdown(&hover.implementation),
        hover
            .usages
            .as_ref()
            .map_or(Vec::new(), |usages| layout.usages(usages)),
    ];
    // 定义在哪里写在第一行的最右边；放不下就另起一行。
    let head = &mut sections[0];
    let width = head.first().map_or(0, |line| layout.width(line));
    let mut place = DocLine::default();
    decorate(&mut place, &card.place, DocSpanKind::Marker);
    let is_beside = width > 0 && width + 2 + layout.width(&place) <= layout.max_width;
    if !is_beside {
        let after = card.signature.len().min(head.len());
        head.insert(after, place.clone());
    }
    sections.insert(0, markdown(&hover.problems));
    sections.retain(|section| !section.is_empty());

    let widths = sections.iter().flatten().map(|line| layout.width(line));
    let beside = if is_beside {
        width + 2 + layout.width(&place)
    } else {
        0
    };
    let widest = widths
        .max()
        .unwrap_or(0)
        .max(beside)
        .clamp(1, layout.max_width);
    if is_beside {
        let first = usize::from(hover.problems.is_some());
        let line = &mut sections[first][0];
        let gap = widest - width - layout.width(&place);
        line.decorate(&" ".repeat(gap), 0);
        decorate(line, &card.place, DocSpanKind::Marker);
    }
    let mut rule = DocLine::default();
    decorate(&mut rule, &"─".repeat(widest), DocSpanKind::Rule);
    MarkdownText {
        lines: sections.join(&rule),
        width: widest as u16,
    }
}

struct Layout {
    max_width: usize,
    tab_size: u8,
}

impl Layout {
    /// 写法和注释。源码里的写法说明不了什么时，用服务器的说明。
    fn head(&self, card: &SymbolCard, hover: &HoverPopupState) -> Vec<DocLine> {
        let comment = Some(&card.comment).filter(|comment| !comment.is_empty());
        let docs = hover.docs.as_ref().or(comment);
        let docs = docs.map_or(Vec::new(), |docs| self.markdown(docs));
        if !card.signature.is_empty() {
            let code = card.signature.iter().map(|line| self.code(line));
            return code.chain(docs).collect();
        }
        let mut lines = self.markdown(hover.description.as_deref().unwrap_or_default());
        if hover.docs.is_none() {
            lines.extend(docs);
        }
        lines
    }

    fn types<'a>(&self, notes: impl Iterator<Item = &'a TypeNote>) -> Vec<DocLine> {
        let mut seen: Vec<&str> = Vec::new();
        let mut lines = Vec::new();
        for note in notes {
            if seen.len() == MAX_TYPES || seen.contains(&note.name.as_str()) {
                continue;
            }
            seen.push(&note.name);
            let name = note.summary.find(&note.name);
            let name = name.map_or(0..0, |start| start..start + note.name.len());
            let mut summary = DocLine::code(&note.summary, &[]);
            summary.spans.push(DocSpan {
                range: name,
                kind: DocSpanKind::Syntax(HighlightKind::Type),
            });
            lines.push(self.clipped(summary));
            lines.extend(self.note(&note.comment));
        }
        lines
    }

    /// 注释的第一段，缩进着写，太长就截断。
    fn note(&self, comment: &str) -> Vec<DocLine> {
        let paragraph = comment.lines().take_while(|line| !line.trim().is_empty());
        let paragraph = paragraph.collect::<Vec<_>>().join(" ");
        if paragraph.is_empty() {
            return Vec::new();
        }
        let width = self.max_width.saturating_sub(INDENT.len()).clamp(1, 76);
        let mut parts = wrap_ranges(&paragraph, width);
        let is_cut = parts.len() > MAX_NOTE_LINES;
        parts.truncate(MAX_NOTE_LINES);
        let count = parts.len();
        let lines = parts.into_iter().enumerate().map(|(index, part)| {
            let mut text = paragraph[part].trim_end().to_string();
            if is_cut && index + 1 == count {
                text.truncate(truncate_to_width(&text, width - 1));
                text.push('…');
            }
            let mut line = DocLine::default();
            line.decorate(&format!("{INDENT}{text}"), 0);
            line
        });
        lines.collect()
    }

    fn usages(&self, usages: &Usages) -> Vec<DocLine> {
        if usages.total == 0 {
            return Vec::new();
        }
        let mut title = DocLine::default();
        let places = if usages.total == 1 { "place" } else { "places" };
        let used = format!("Used in {} {places}", usages.total);
        decorate(&mut title, &used, DocSpanKind::Bold);
        if usages.is_partial {
            decorate(&mut title, " so far, still indexing", DocSpanKind::Marker);
        }
        let rows = &usages.rows;
        let widest = |text: fn(&UsageRow) -> usize| rows.iter().map(text).max().unwrap_or(0);
        let place_width = widest(|row| row.place.width());
        let function_width = widest(|row| row.function.width());
        let count_width = widest(|row| times(row.count).width());

        let mut lines = vec![title];
        for row in rows {
            let mut line = DocLine::default();
            let pad = |text: &str, width: usize| " ".repeat(width - text.width());
            let count = times(row.count);
            line.decorate("  ", 0);
            // 行号靠右对齐，文件名靠左。
            if row.place.contains(':') {
                decorate(&mut line, &row.place, DocSpanKind::Marker);
                line.decorate(&pad(&row.place, place_width), 0);
            } else {
                line.decorate(&pad(&row.place, place_width), 0);
                decorate(&mut line, &row.place, DocSpanKind::Marker);
            }
            line.decorate("  ", 0);
            decorate(
                &mut line,
                &row.function,
                DocSpanKind::Syntax(HighlightKind::Function),
            );
            line.decorate(&pad(&row.function, function_width), 0);
            if count_width > 0 {
                line.decorate("  ", 0);
                decorate(&mut line, &count, DocSpanKind::Marker);
                line.decorate(&pad(&count, count_width), 0);
            }
            line.decorate("  ", 0);
            append_code(&mut line, &row.code);
            lines.push(self.clipped(line));
        }
        let mut rest = Vec::new();
        if usages.more > 0 {
            rest.push(format!("+{} more", usages.more));
        }
        if usages.in_tests > 0 {
            rest.push(format!("+{} in tests", usages.in_tests));
        }
        if !rest.is_empty() {
            let mut line = DocLine::default();
            line.decorate("  ", 0);
            decorate(&mut line, &rest.join(", "), DocSpanKind::Marker);
            lines.push(line);
        }
        lines
    }

    fn markdown(&self, text: &str) -> Vec<DocLine> {
        match text.trim().is_empty() {
            true => Vec::new(),
            false => lay_out_markdown(text, self.max_width as u16, self.tab_size).lines,
        }
    }

    fn code(&self, code: &CodeLine) -> DocLine {
        self.clipped(DocLine::code(&code.text, &code.highlights))
    }

    /// 太长的截掉，末尾加省略号。
    fn clipped(&self, line: DocLine) -> DocLine {
        if self.width(&line) <= self.max_width {
            return line;
        }
        let end = truncate_to_width(&line.text, self.max_width - 1);
        let mut line = line.slice(0..end);
        line.decorate("…", 0);
        line
    }

    fn width(&self, line: &DocLine) -> usize {
        crate::core::text_window::column_of(&line.text, usize::MAX, self.tab_size) as usize
    }
}

/// 只用到一次的不用写。
fn times(count: usize) -> String {
    match count {
        0 | 1 => String::new(),
        _ => format!("×{count}"),
    }
}

fn decorate(line: &mut DocLine, text: &str, kind: DocSpanKind) {
    let start = line.text.len();
    line.decorate(text, 0);
    line.mark(start, kind);
}

fn append_code(line: &mut DocLine, code: &CodeLine) {
    let start = line.text.len();
    line.decorate(&code.text, 0);
    let spans = code.highlights.iter().map(|span| DocSpan {
        range: start + span.start..start + span.end,
        kind: DocSpanKind::Syntax(span.kind),
    });
    line.spans.extend(spans);
}

#[cfg(test)]
#[path = "../../tests/unit/views/hover.rs"]
mod tests;
