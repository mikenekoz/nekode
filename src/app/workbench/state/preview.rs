//! 浮层里的代码预览：选中位置附近的几十行，以及搜索结果各行的原文。
//!
//! 只在选中项变化时读一次文件；已打开的文件直接取编辑器里的内容，未保存的修改也看得到。

use crate::kernel::editor::{highlight_snippet, EditorTabState, LanguageId};
use crate::kernel::services::ports::Match;
use crate::views::doc::{DocLine, DocSpan, DocSpanKind};
use rustc_hash::FxHashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// 目标行之前最多跳过多少字节；超过就放弃预览，不为看一眼去读整个大文件。
const MAX_SKIP_BYTES: usize = 8 * 1024 * 1024;
/// 单行最多取多少字节，防住压缩过的单行文件。
const MAX_LINE_BYTES: usize = 2 * 1024;
/// 搜索结果行里，匹配处之前最多保留多少字节。
const MATCH_LEAD_BYTES: usize = 48;
const MATCH_TEXT_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreviewKey {
    path: PathBuf,
    line: usize,
    height: usize,
    /// 已打开文件的编辑版本；从磁盘读的为 `None`。
    version: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app::workbench) struct MatchText {
    pub(in crate::app::workbench) text: String,
    /// 匹配部分在 `text` 里的字节范围。
    pub(in crate::app::workbench) start: usize,
    pub(in crate::app::workbench) end: usize,
}

#[derive(Default)]
pub(in crate::app::workbench) struct PreviewState {
    key: Option<PreviewKey>,
    first_line: usize,
    lines: Vec<DocLine>,
    match_texts: FxHashMap<(PathBuf, usize), MatchText>,
    match_search_id: Option<u64>,
}

impl PreviewState {
    pub(in crate::app::workbench) fn clear(&mut self) {
        *self = Self::default();
    }

    /// 第一行的行号（从 0 起）与各行内容，`line` 大约落在上方三分之一处。
    pub(in crate::app::workbench) fn lines_around(
        &mut self,
        path: &Path,
        line: usize,
        height: usize,
        open_tab: Option<&EditorTabState>,
    ) -> (usize, &[DocLine]) {
        let key = PreviewKey {
            path: path.to_path_buf(),
            line,
            height,
            version: open_tab.map(|tab| tab.edit_version),
        };
        if self.key.as_ref() != Some(&key) {
            self.first_line = line.saturating_sub(height / 3);
            let text = match open_tab {
                Some(tab) => lines_from_tab(tab, self.first_line, height),
                None => lines_from_disk(path, self.first_line, height).unwrap_or_default(),
            };
            self.lines = highlight(path, text);
            self.key = Some(key);
        }
        (self.first_line, &self.lines)
    }

    /// 匹配所在行的原文，去掉行首空白。文件读不到时返回 `None`。
    pub(in crate::app::workbench) fn match_text(
        &mut self,
        search_id: Option<u64>,
        path: &Path,
        mat: &Match,
    ) -> Option<&MatchText> {
        if self.match_search_id != search_id {
            self.match_texts.clear();
            self.match_search_id = search_id;
        }
        let key = (path.to_path_buf(), mat.start);
        if !self.match_texts.contains_key(&key) {
            let text = read_match_text(path, mat)?;
            self.match_texts.insert(key.clone(), text);
        }
        self.match_texts.get(&key)
    }
}

fn lines_from_tab(tab: &EditorTabState, first: usize, count: usize) -> Vec<String> {
    let rope = tab.buffer.rope();
    if first >= rope.len_lines() {
        return Vec::new();
    }
    rope.lines_at(first)
        .take(count)
        .map(|line| {
            let line = line.to_string();
            clip_line(line.trim_end_matches(['\n', '\r'])).to_string()
        })
        .collect()
}

fn lines_from_disk(path: &Path, first: usize, count: usize) -> std::io::Result<Vec<String>> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut budget = MAX_SKIP_BYTES;
    let mut buf = Vec::new();
    for _ in 0..first {
        buf.clear();
        // 单行可能极长，读的时候就要限制，不能读完再检查。
        budget -= reader
            .by_ref()
            .take(budget as u64)
            .read_until(b'\n', &mut buf)?;
        if budget == 0 {
            return Ok(Vec::new());
        }
    }
    let mut lines = Vec::with_capacity(count);
    while lines.len() < count {
        buf.clear();
        if reader
            .by_ref()
            .take(MAX_SKIP_BYTES as u64)
            .read_until(b'\n', &mut buf)?
            == 0
        {
            break;
        }
        let line = String::from_utf8_lossy(&buf);
        lines.push(clip_line(line.trim_end_matches(['\n', '\r'])).to_string());
    }
    Ok(lines)
}

fn clip_line(line: &str) -> &str {
    let mut end = line.len().min(MAX_LINE_BYTES);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

fn highlight(path: &Path, lines: Vec<String>) -> Vec<DocLine> {
    let mut spans = LanguageId::from_path(path)
        .map(|language| highlight_snippet(language, &lines.join("\n")))
        .unwrap_or_default()
        .into_iter();
    lines
        .into_iter()
        .map(|text| DocLine {
            text,
            spans: spans
                .next()
                .unwrap_or_default()
                .into_iter()
                .map(|span| DocSpan {
                    start: span.start,
                    end: span.end,
                    kind: DocSpanKind::Syntax(span.kind),
                })
                .collect(),
            offset_map: None,
        })
        .collect()
}

fn read_match_text(path: &Path, mat: &Match) -> Option<MatchText> {
    let lead = mat.col.min(MATCH_LEAD_BYTES);
    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(mat.start.checked_sub(lead)? as u64))
        .ok()?;
    let mut buf = Vec::with_capacity(MATCH_TEXT_BYTES);
    file.take(MATCH_TEXT_BYTES as u64)
        .read_to_end(&mut buf)
        .ok()?;
    // 截取点可能落在多字节字符中间，或者文件在搜索之后变过，都按字节边界重新对齐。
    let line_end = buf.iter().position(|b| *b == b'\n').unwrap_or(buf.len());
    let match_start = lead.min(line_end);
    let match_end = (match_start + mat.end.saturating_sub(mat.start)).min(line_end);
    let before = String::from_utf8_lossy(&buf[..match_start]);
    let before = before.trim_start_matches(['\u{fffd}', ' ', '\t']);
    let matched = String::from_utf8_lossy(&buf[match_start..match_end]);
    let after = String::from_utf8_lossy(&buf[match_end..line_end]);
    let after = after.trim_end_matches(['\u{fffd}', '\r']);
    Some(MatchText {
        start: before.len(),
        end: before.len() + matched.len(),
        text: format!("{before}{matched}{after}"),
    })
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/preview.rs"]
mod tests;
