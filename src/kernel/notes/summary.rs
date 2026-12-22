//! 把所有批注拼成一段文字，贴给 Claude。话都是用户自己写的，这里不添别的。

use super::{Note, Place, Side};
use crate::kernel::code_block::{fenced, location};
use crate::kernel::language::LanguageId;
use std::path::Path;

/// 一段代码超过这么多行就只留开头和结尾。
const MAX_LINES: usize = 24;
const HEAD_LINES: usize = 10;
const TAIL_LINES: usize = 5;

/// 会写进汇总里的有几条，没写完的不算。
pub fn summary_count(notes: &[Note]) -> usize {
    notes.iter().filter(|note| !note.is_draft).count()
}

/// 意见在前，代码在后。`file` 给出路径该怎么写。
pub fn summary(notes: &[Note], file: impl Fn(&Path) -> String) -> String {
    let mut text = String::new();
    let notes = notes.iter().filter(|note| !note.is_draft);
    for (index, note) in notes.enumerate() {
        let gap = if index == 0 { "" } else { "\n" };
        text.push_str(&format!("{gap}{}. {}\n\n", index + 1, note.text));
        let is_numbered = note.places.len() > 1 || note.text.contains("[1]");
        for (index, place) in note.places.iter().enumerate() {
            if is_numbered {
                text.push_str(&format!("[{}] ", index + 1));
            }
            text.push_str(&location(&file(&place.path), &place.rows));
            text.push_str(remark(place));
            text.push('\n');
            text.push_str(&fenced(
                LanguageId::from_path(&place.path),
                &code(&place.lines),
            ));
        }
    }
    text
}

fn remark(place: &Place) -> &'static str {
    match place.side {
        Side::Before => "（改动前）",
        Side::Now if place.is_changed => "（已改动，下面是原来的代码）",
        Side::Now => "",
    }
}

fn code(lines: &[String]) -> String {
    if lines.len() <= MAX_LINES {
        return lines.join("\n");
    }
    let (head, rest) = lines.split_at(HEAD_LINES);
    let (left_out, tail) = rest.split_at(rest.len() - TAIL_LINES);
    let left_out = format!("……（省略 {} 行）……", left_out.len());
    [head, &[left_out], tail].concat().join("\n")
}
