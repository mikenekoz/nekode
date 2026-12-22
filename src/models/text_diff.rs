//! 比较两份正文，找出哪些行不一样。

use super::slice_to_cow;
use imara_diff::{Algorithm, Diff, InternedInput};
use ropey::Rope;
use std::borrow::Cow;
use std::ops::Range;

/// 不一样的一处：旧的第 `old` 行换成了新的第 `new` 行。一边是空的就是纯粹的增加或删除。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// 一行的内容，不含换行符，这样换行符不同不算改动。
#[derive(Default, PartialEq, Eq, Hash)]
struct Line<'a>(Cow<'a, str>);

impl AsRef<[u8]> for Line<'_> {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// 从上到下所有不一样的地方。
pub fn diff_lines(old: &Rope, new: &Rope) -> Vec<Hunk> {
    diff_rows(old, 0..old.len_lines(), new, 0..new.len_lines())
}

/// 和 [`diff_lines`] 一样，只是先跳过开头和结尾没变的部分；长文件里只改了几处时快得多。
pub fn diff_edited(old: &Rope, new: &Rope) -> Vec<Hunk> {
    let head = same_len(old.chunks(), new.chunks(), false);
    fn from_end(rope: &Rope) -> impl Iterator<Item = &str> {
        rope.chunks_at_byte(rope.len_bytes()).0.reversed()
    }
    let tail = same_len(from_end(old), from_end(new), true);
    // 两头不能重叠：`aa` 变成 `aaa` 时，开头和结尾都有两个一样的。
    let tail = tail.min(old.len_bytes().min(new.len_bytes()) - head);

    // `\r` 后面跟不跟 `\n`，算出来的行号会差一。
    let first = old.byte_to_line(head).min(new.byte_to_line(head));
    let last = |rope: &Rope| rope.byte_to_line(rope.len_bytes() - tail) + 1;
    diff_rows(old, first..last(old), new, first..last(new))
}

/// 两段文字从头数起（`backwards` 时从尾数起，块也要倒着给）有多少字节一样。
fn same_len<'a>(
    mut left: impl Iterator<Item = &'a str>,
    mut right: impl Iterator<Item = &'a str>,
    backwards: bool,
) -> usize {
    let (mut a, mut b): (&[u8], &[u8]) = (&[], &[]);
    let mut same = 0;
    loop {
        for (rest, chunks) in [
            (&mut a, &mut left as &mut dyn Iterator<Item = &'a str>),
            (&mut b, &mut right),
        ] {
            while rest.is_empty() {
                match chunks.next() {
                    Some(chunk) => *rest = chunk.as_bytes(),
                    None => return same,
                }
            }
        }
        let len = a.len().min(b.len());
        let ((a_now, a_rest), (b_now, b_rest)) = match backwards {
            false => (a.split_at(len), b.split_at(len)),
            true => {
                let (a_rest, a_now) = a.split_at(a.len() - len);
                let (b_rest, b_now) = b.split_at(b.len() - len);
                ((a_now, a_rest), (b_now, b_rest))
            }
        };
        if a_now != b_now {
            let mut pairs = a_now.iter().zip(b_now);
            let differs = |(a, b): (&u8, &u8)| a != b;
            return same
                + match backwards {
                    false => pairs.position(differs).unwrap_or(len),
                    true => len - 1 - pairs.rposition(differs).unwrap_or(0),
                };
        }
        same += len;
        (a, b) = (a_rest, b_rest);
    }
}

/// 原来在 `rows` 的内容，改动之后在哪几行。整段都没了时给出它原来所在的那一行。
pub fn rows_after(rows: &Range<usize>, hunks: &[Hunk], line_count: usize) -> Range<usize> {
    let (mut start, mut end) = (rows.start, rows.end);
    for hunk in hunks {
        let (old, new) = (&hunk.old, &hunk.new);
        if old.end <= rows.start {
            start = rows.start - old.end + new.end;
        } else if old.start < rows.start {
            start = new.start + (rows.start - old.start).min(new.len());
        }
        if old.start >= rows.end {
            break;
        }
        end = match old.end <= rows.end {
            true => rows.end - old.end + new.end,
            false => new.end - (old.end - rows.end).min(new.len()),
        };
    }
    let start = start.min(line_count.saturating_sub(1));
    start..end.clamp(start + 1, line_count.max(start + 1))
}

fn diff_rows(old: &Rope, old_rows: Range<usize>, new: &Rope, new_rows: Range<usize>) -> Vec<Hunk> {
    let mut input = InternedInput::default();
    input.update_before(lines(old, &old_rows));
    input.update_after(lines(new, &new_rows));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let rows = |rows: Range<u32>, from: usize| from + rows.start as usize..from + rows.end as usize;
    let hunks = diff.hunks().map(|hunk| Hunk {
        old: rows(hunk.before, old_rows.start),
        new: rows(hunk.after, new_rows.start),
    });
    hunks.collect()
}

fn lines<'a>(rope: &'a Rope, rows: &Range<usize>) -> impl Iterator<Item = Line<'a>> {
    let lines = rope.lines_at(rows.start).take(rows.len());
    lines.map(|line| Line(without_line_break(line)))
}

/// 编辑之后更新 `hunks`，只重新比较编辑碰到的那一段，文件再长也不会卡。
///
/// `edited` 是编辑碰到的行，按编辑之后的行号；`lines_before` 是编辑之前一共几行。
pub fn update_diff(
    hunks: &mut Vec<Hunk>,
    old: &Rope,
    new: &Rope,
    edited: Range<usize>,
    lines_before: usize,
) {
    let lines = new.len_lines();
    // 前后各多比一行：改动可能正好和旁边那处连上。
    let start = edited.start.saturating_sub(1);
    let end = (edited.end + 1).min(lines);
    // `hunks` 里还是编辑之前的行号，编辑下面的行都要挪这么多。
    let to_new = |row: usize| row + lines - lines_before;
    let above = hunks.partition_point(|hunk| hunk.new.end < start);
    let end_before = end + lines_before - lines;
    let below = hunks.partition_point(|hunk| hunk.new.start <= end_before);
    let below = below.max(above);

    let touched = &hunks[above..below];
    let start = touched.first().map_or(start, |h| h.new.start.min(start));
    let end = touched.last().map_or(end, |h| to_new(h.new.end).max(end));
    // 没碰到的行新旧一一对应，从旁边那处改动数过来就行。
    let old_start = match above.checked_sub(1).map(|index| &hunks[index]) {
        Some(hunk) => hunk.old.end + (start - hunk.new.end),
        None => start,
    };
    let old_end = match hunks.get(below) {
        Some(hunk) => hunk.old.start - (to_new(hunk.new.start) - end),
        None => old.len_lines() - (lines - end),
    };
    for hunk in &mut hunks[below..] {
        hunk.new = to_new(hunk.new.start)..to_new(hunk.new.end);
    }
    hunks.splice(
        above..below,
        diff_rows(old, old_start..old_end, new, start..end),
    );
}

/// 改过的一行里，旧的哪些字节去掉了，新的哪些字节是加上的。整行都不像时两边都是空的，
/// 那时把零碎的相同之处标出来反而看不清。
pub fn diff_words(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (old_words, new_words) = (words(old), words(new));
    let mut input = InternedInput::default();
    input.update_before(old_words.iter().map(|word| &old[word.clone()]));
    input.update_after(new_words.iter().map(|word| &new[word.clone()]));
    let diff = Diff::compute(Algorithm::Myers, &input);
    let bytes = |words: &[Range<usize>], hunk: Range<u32>| {
        let words = &words[hunk.start as usize..hunk.end as usize];
        Some(words.first()?.start..words.last()?.end)
    };
    let changed: Vec<_> = diff.hunks().collect();
    let removed = changed.iter();
    let removed = removed.filter_map(|hunk| bytes(&old_words, hunk.before.clone()));
    let removed: Vec<Range<usize>> = removed.collect();
    let added = changed.iter();
    let added = added.filter_map(|hunk| bytes(&new_words, hunk.after.clone()));
    let added: Vec<Range<usize>> = added.collect();
    let len = |ranges: &[Range<usize>]| ranges.iter().map(Range::len).sum::<usize>();
    let is_alike = len(&removed) * 3 <= old.len() * 2 && len(&added) * 3 <= new.len() * 2;
    match is_alike {
        true => (removed, added),
        false => (Vec::new(), Vec::new()),
    }
}

/// 把一行切成单词、连着的空白和单个的符号。
fn words(line: &str) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    let mut last = None;
    for (at, ch) in line.char_indices() {
        let kind = if ch.is_alphanumeric() || ch == '_' {
            Some('a')
        } else {
            ch.is_whitespace().then_some(' ')
        };
        let end = at + ch.len_utf8();
        match words.last_mut() {
            Some(word) if kind.is_some() && kind == last => word.end = end,
            _ => words.push(at..end),
        }
        last = kind;
    }
    words
}

impl Hunk {
    pub fn is_empty(&self) -> bool {
        self.old.is_empty() && self.new.is_empty()
    }

    /// 把这一处换回旧的样子：换掉 `new` 里的哪些字符，换成什么。
    pub fn revert(&self, old: &Rope, new: &Rope, line_break: &str) -> (Range<usize>, String) {
        let rows = self.old.clone().map(|row| line_at(old, row));
        let mut text = rows.collect::<Vec<_>>().join(line_break);
        let (start, end) = (self.new.start, self.new.end);
        let line_end = |row| new.line_to_char(row) + line_at(new, row).chars().count();
        let range = if !self.old.is_empty() && !self.new.is_empty() {
            new.line_to_char(start)..line_end(end - 1)
        } else if end < new.len_lines() {
            // 整行地增减，带上后面的换行符。
            if !self.old.is_empty() {
                text.push_str(line_break);
            }
            new.line_to_char(start)..new.line_to_char(end)
        } else {
            // 到了文件末尾，后面没有换行符，带上前面的。
            if !self.old.is_empty() {
                text.insert_str(0, line_break);
            }
            let from = start.checked_sub(1).map_or(0, line_end);
            from..new.len_chars()
        };
        (range, text)
    }
}

/// 第 `row` 行，不含换行符。
pub fn line_at(rope: &Rope, row: usize) -> Cow<'_, str> {
    without_line_break(rope.line(row))
}

fn without_line_break(line: ropey::RopeSlice<'_>) -> Cow<'_, str> {
    let len = |text: &str| text.trim_end_matches(['\n', '\r']).len();
    match slice_to_cow(line) {
        Cow::Borrowed(text) => Cow::Borrowed(&text[..len(text)]),
        Cow::Owned(mut text) => {
            text.truncate(len(&text));
            Cow::Owned(text)
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/models/text_diff.rs"]
mod tests;
