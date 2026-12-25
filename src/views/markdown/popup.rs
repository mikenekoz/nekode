//! 悬停说明和补全文档：把一整段 Markdown 排进一个浮窗。

use super::{Block, MarkdownDocument};
use crate::core::text_window::{column_of, wrap_ranges};
use crate::views::doc::DocLine;
use ropey::Rope;
use std::sync::Arc;

const MAX_LINES: usize = 2000;

/// 排好的各行，以及最宽的一行占多少列。
#[derive(Debug, Default)]
pub struct MarkdownText {
    pub lines: Vec<DocLine>,
    pub width: u16,
}

/// 内容和宽度没变就不用重新排。
#[derive(Debug, Default)]
pub struct MarkdownTextCache {
    key: Option<(String, u16, u8)>,
    text: Arc<MarkdownText>,
}

impl MarkdownTextCache {
    /// 每行不超过 `max_width` 列。还返回这次是不是重新排的。
    pub fn get(
        &mut self,
        markdown: &str,
        max_width: u16,
        tab_size: u8,
    ) -> (Arc<MarkdownText>, bool) {
        let key = self.key.as_ref();
        let is_new = !key.is_some_and(|(text, width, tab)| {
            (text.as_str(), *width, *tab) == (markdown, max_width, tab_size)
        });
        if is_new {
            self.key = Some((markdown.to_string(), max_width, tab_size));
            self.text = Arc::new(lay_out(markdown, max_width, tab_size));
        }
        (Arc::clone(&self.text), is_new)
    }
}

/// 每行不超过 `max_width` 列。
pub fn lay_out(markdown: &str, max_width: u16, tab_size: u8) -> MarkdownText {
    let rope = Rope::from_str(markdown.trim_end());
    let doc = MarkdownDocument::new(&rope, 0, None);
    let mut lines = Vec::new();
    let mut rules = Vec::new();
    for row in 0..rope.len_lines() {
        match doc.block(row) {
            Block::Fence(_) => {}
            Block::Code(_) => lines.push(doc.render_line(row, &rope, 0)),
            Block::Rule => {
                rules.push((lines.len(), row));
                lines.push(DocLine::default());
            }
            _ => {
                let line = doc.render_line(row, &rope, 0);
                let parts = wrap_ranges(&line.text, max_width.into());
                match parts.len() {
                    0 | 1 => lines.push(line),
                    _ => lines.extend(parts.into_iter().map(|part| line.slice(part))),
                }
            }
        }
        if lines.len() >= MAX_LINES {
            break;
        }
    }
    let widths = lines.iter();
    let widths = widths.map(|line| column_of(&line.text, usize::MAX, tab_size));
    let width = widths.max().unwrap_or(0).clamp(1, max_width.max(1).into()) as u16;
    // 分隔线和最宽的一行一样长。
    for (index, row) in rules {
        lines[index] = doc.render_line(row, &rope, width.into());
    }
    MarkdownText { lines, width }
}
