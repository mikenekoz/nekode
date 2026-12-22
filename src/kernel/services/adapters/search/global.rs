//! 在工作区的所有文件里搜索。

use super::walk::list_files;
use crate::kernel::services::adapters::runtime::Reporter;
use crate::kernel::services::ports::{FileMatches, FoundLine, GlobalSearchMessage};
use crate::models::{Match, Matcher};
use std::path::Path;
use std::thread;

/// 找到这么多处就停：再多也看不过来，只会拖慢界面。
const MAX_MATCHES: usize = 5_000;
/// 每个文件最多列这么多处，不让一个大文件占满整个列表。
const MAX_FILE_MATCHES: usize = 500;
/// 比这更大的多半是数据或日志，不读。
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
/// 每搜完这么多文件送一次结果。
const BATCH_FILES: usize = 256;
/// 匹配之前最多留多少字节，以及一行总共留多少。列表很窄，留多了就看不到匹配本身。
const LEAD_BYTES: usize = 24;
const LINE_BYTES: usize = 256;

pub fn search_workspace(root: &Path, matcher: &Matcher, report: &Reporter<GlobalSearchMessage>) {
    let mut remaining = MAX_MATCHES;
    let mut is_truncated = false;
    let mut files_searched = 0;
    let files = list_files(root, || report.is_cancelled());
    for batch in files.chunks(BATCH_FILES) {
        if report.is_cancelled() {
            return;
        }
        let results = parallel_map(batch, |file| search_file(&root.join(file), matcher));
        let mut files: Vec<FileMatches> = results.into_iter().flatten().collect();
        files.retain_mut(|file| {
            let limit = remaining.min(MAX_FILE_MATCHES);
            is_truncated |= file.matches.len() > limit;
            file.matches.truncate(limit);
            remaining -= file.matches.len();
            !file.matches.is_empty()
        });
        files_searched += batch.len();
        report.send(GlobalSearchMessage::Found {
            files,
            files_searched,
        });
        if remaining == 0 {
            is_truncated = true;
            break;
        }
    }
    report.send(GlobalSearchMessage::Finished { is_truncated });
}

/// 结果的顺序和 `items` 一致。
fn parallel_map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = thread::available_parallelism()
        .map_or(4, usize::from)
        .min(8);
    let share = items.len().div_ceil(workers).max(1);
    thread::scope(|scope| {
        let work = &work;
        let shares = items.chunks(share);
        let running: Vec<_> = shares
            .map(|share| scope.spawn(move || share.iter().map(work).collect::<Vec<R>>()))
            .collect();
        let done = running.into_iter().flat_map(|worker| worker.join());
        done.flatten().collect()
    })
}

/// 二进制文件和不是 UTF-8 的文件编辑器也打不开，跳过。最多比要列出的多找一处，好知道后面还有没有。
fn search_file(path: &Path, matcher: &Matcher) -> Option<FileMatches> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let content = std::fs::read(path).ok()?;
    if content.iter().take(8192).any(|byte| *byte == 0) {
        return None;
    }
    let text = String::from_utf8(content).ok()?;
    let matches = matcher.find(&text).take(MAX_FILE_MATCHES + 1);
    let matches: Vec<FoundLine> = matches.map(|at| found_line(&text, at)).collect();
    (!matches.is_empty()).then(|| FileMatches {
        path: path.to_path_buf(),
        matches,
    })
}

fn found_line(text: &str, at: Match) -> FoundLine {
    let before = &text[at.start - at.col..at.start];
    let text_start = at.start - before.trim_start().len();
    let line_end = text[at.start..].find('\n');
    let line_end = line_end.map_or(text.len(), |length| at.start + length);

    let first_shown = text.ceil_char_boundary(at.start.saturating_sub(LEAD_BYTES));
    let (cut_mark, start) = match first_shown > text_start {
        true => ("…", first_shown),
        false => ("", text_start),
    };
    let end = text.floor_char_boundary(line_end.min(start + LINE_BYTES));
    let shown = text[start..end].trim_end_matches('\r');
    let highlight_end = (at.end - start).min(shown.len());
    let highlight_start = (at.start - start).min(highlight_end);
    FoundLine {
        at,
        highlight: cut_mark.len() + highlight_start..cut_mark.len() + highlight_end,
        text: format!("{cut_mark}{shown}"),
    }
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/search/global.rs"]
mod tests;
