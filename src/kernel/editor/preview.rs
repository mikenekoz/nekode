//! 替换之前先在正文里显示换完的样子。正文不变，只是画的时候多画一点。

use super::state::EditorTabState;
use super::viewport::ScreenRow;
use crate::models::Replacement;

#[derive(Debug, Clone)]
pub struct Preview {
    /// 从前到后。
    edits: Vec<Replacement>,
    /// 原来看的是哪里，不换了就回去。
    top: ScreenRow,
}

/// 一行里要换的一处。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSpan<'a> {
    /// 在行内的字节范围。
    pub start: usize,
    pub end: usize,
    /// 换成什么；和原来一样时没有，只是标出来。
    pub new: Option<&'a str>,
}

impl EditorTabState {
    /// 换一批来显示。一处都看不到时，滚到光标后面的第一处。
    pub(super) fn show_preview(&mut self, edits: Option<Vec<Replacement>>) -> bool {
        let Some(edits) = edits else {
            let Some(preview) = self.preview.take() else {
                return false;
            };
            self.viewport.scroll_to(preview.top);
            return true;
        };
        let top = self.preview.take().map_or(self.viewport.top(), |p| p.top);
        self.viewport.scroll_to(top);
        let rope = self.buffer.rope();
        let row_of = |edit: &Replacement| rope.char_to_line(edit.0.start);
        let shown = self.screen_rows(&self.viewport);
        let is_shown = |edit: &Replacement| {
            let row = row_of(edit);
            shown.iter().any(|shown| shown.line == row)
        };
        if !edits.iter().any(is_shown) {
            let caret = self.buffer.cursor().0;
            let next = edits.iter().find(|edit| row_of(edit) >= caret);
            if let Some(row) = next.or(edits.first()).map(row_of) {
                let above = self.viewport.height / 3;
                self.viewport.follow_cursor = false;
                self.viewport
                    .scroll_to(ScreenRow::text(row.saturating_sub(above)));
            }
        }
        self.preview = Some(Preview { edits, top });
        true
    }

    /// 第 `row` 行里要换的地方。
    pub fn previewed_in(&self, row: usize) -> Vec<PreviewSpan<'_>> {
        let Some(preview) = &self.preview else {
            return Vec::new();
        };
        let rope = self.buffer.rope();
        let start = rope.line_to_char(row);
        let end = start + rope.line(row).len_chars();
        let first = preview.edits.partition_point(|(at, _)| at.start < start);
        let edits = preview.edits[first..].iter();
        let is_last = end == rope.len_chars();
        let edits = edits.take_while(|(at, _)| at.start < end || (is_last && at.start == end));
        let line_start = rope.char_to_byte(start);
        let byte = |at: usize| rope.char_to_byte(at.min(end)) - line_start;
        let spans = edits.map(|(at, new): &Replacement| PreviewSpan {
            start: byte(at.start),
            end: byte(at.end),
            new: (rope.slice(at.clone()) != new.as_str()).then_some(new.as_str()),
        });
        spans.collect()
    }
}
