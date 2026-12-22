use crate::models::Match;
use std::ops::Range;
use std::path::PathBuf;

/// 匹配之前最多留多少字节，以及一行总共留多少。列表很窄，留多了就看不到匹配本身。
const LEAD_BYTES: usize = 24;
const LINE_BYTES: usize = 256;

/// 一处匹配，连同它所在的那一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundLine {
    pub at: Match,
    /// 去掉了缩进，太长的只留匹配附近的一段。
    pub text: String,
    /// 匹配的部分在 `text` 里的位置。
    pub highlight: Range<usize>,
}

impl FoundLine {
    pub fn new(text: &str, at: Match) -> Self {
        let before = &text[at.start - at.col..at.start];
        let text_start = at.start - before.trim_start().len();
        let first_shown = text.ceil_char_boundary(at.start.saturating_sub(LEAD_BYTES));
        let (cut_mark, start) = match first_shown > text_start {
            true => ("…", first_shown),
            false => ("", text_start),
        };
        let end = text.floor_char_boundary(text.len().min(start + LINE_BYTES));
        let line_end = text[at.start..end].find('\n');
        let end = line_end.map_or(end, |length| at.start + length);
        let shown = text[start..end].trim_end_matches('\r');
        let highlight_end = (at.end - start).min(shown.len());
        let highlight_start = (at.start - start).min(highlight_end);
        Self {
            at,
            highlight: cut_mark.len() + highlight_start..cut_mark.len() + highlight_end,
            text: format!("{cut_mark}{shown}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileMatches {
    pub path: PathBuf,
    pub matches: Vec<FoundLine>,
}

#[derive(Debug, Clone)]
pub enum GlobalSearchMessage {
    /// 又搜完了一批文件，结果按路径排列。
    Found {
        files: Vec<FileMatches>,
        files_searched: usize,
    },
    Finished {
        /// 匹配太多，没有搜完。
        is_truncated: bool,
    },
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/ports/search.rs"]
mod tests;
