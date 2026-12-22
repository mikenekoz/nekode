use crate::models::Match;
use std::ops::Range;
use std::path::PathBuf;

/// 一处匹配，连同它所在的那一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundLine {
    pub at: Match,
    /// 去掉了缩进，太长的只留匹配附近的一段。
    pub text: String,
    /// 匹配的部分在 `text` 里的位置。
    pub highlight: Range<usize>,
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
