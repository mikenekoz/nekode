//! 行内格式：粗体、斜体、删除线、代码、链接、转义。

use crate::views::doc::{DocLine, DocSpanKind};
use std::ops::Range;

/// 超过这么多字节的一段原样显示。
const MAX_LEN: usize = 4096;

/// 一处行内格式：标记去掉，只留下 `content`。
struct Inline {
    content: Range<usize>,
    /// 连同后面的标记到哪里为止。
    end: usize,
    kind: Option<DocSpanKind>,
}

/// 把 `source` 的一段排版后接到 `line` 后面。
pub(super) fn render(line: &mut DocLine, source: &str, range: Range<usize>) {
    let text = &source[..range.end];
    let mut plain = range.start;
    let mut at = range.start;
    while at < text.len() && range.len() <= MAX_LEN {
        let Some(found) = inline_at(text, at) else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        line.copy(source, plain..at);
        let start = line.text.len();
        match found.kind {
            // 代码和转义过的字符不再解释。
            None | Some(DocSpanKind::Code) => line.copy(source, found.content),
            _ => render(line, source, found.content),
        }
        if let Some(kind) = found.kind {
            line.mark(start, kind);
        }
        at = found.end;
        plain = at;
    }
    line.copy(source, plain..text.len());
}

fn inline_at(text: &str, at: usize) -> Option<Inline> {
    let bytes = text.as_bytes();
    let mark = bytes[at];
    match mark {
        b'\\' => {
            let is_escape = bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation);
            is_escape.then_some(Inline {
                content: at + 1..at + 2,
                end: at + 2,
                kind: None,
            })
        }
        b'`' => code(text, at),
        b'[' => link(text, at),
        // 夹在文字里的图片只显示说明。
        b'!' if bytes.get(at + 1) == Some(&b'[') => link(text, at + 1),
        b'*' | b'_' | b'~' => {
            // 粗体和删除线用两个，斜体用一个，三个是又粗又斜。
            let lens: &[usize] = match run_len(bytes, at) {
                1 if mark == b'~' => &[],
                1 => &[1],
                2 => &[2],
                _ if mark == b'~' => &[2],
                _ => &[2, 1],
            };
            lens.iter().find_map(|len| emphasis(text, at, *len))
        }
        _ => None,
    }
}

/// 同一个字符从 `at` 起连着几个。
fn run_len(bytes: &[u8], at: usize) -> usize {
    let same = bytes[at..].iter().take_while(|byte| **byte == bytes[at]);
    same.count()
}

/// 前后各 `len` 个相同的标记，中间不能以空白开头或结尾：`2 * 3 * 4` 不是斜体。
fn emphasis(text: &str, at: usize, len: usize) -> Option<Inline> {
    let bytes = text.as_bytes();
    let mark = bytes[at];
    let start = at + len;
    // 下划线常出现在名字里，两边都要在单词外面才算。
    let is_word = |ch: Option<char>| mark == b'_' && ch.is_some_and(char::is_alphanumeric);
    let opens = text[start..].starts_with(|ch: char| !ch.is_whitespace());
    if !opens || is_word(text[..at].chars().next_back()) {
        return None;
    }
    let mut i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => i = code(text, i).map_or(i + run_len(bytes, i), |code| code.end),
            byte if byte == mark => {
                // `***` 里外两层都到这里结束，外面这层用最后几个。
                let run = run_len(bytes, i);
                let end = i + run;
                let closes = (run == len || run == 3)
                    && end - len > start
                    && !text[..i].ends_with(char::is_whitespace)
                    && !is_word(text[end..].chars().next());
                if closes {
                    return Some(Inline {
                        content: start..end - len,
                        end,
                        kind: Some(match (mark, len) {
                            (b'~', _) => DocSpanKind::Strike,
                            (_, 1) => DocSpanKind::Italic,
                            _ => DocSpanKind::Bold,
                        }),
                    });
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    None
}

/// 用同样多的反引号括起来，里面可以有更少或更多的反引号。
fn code(text: &str, at: usize) -> Option<Inline> {
    let bytes = text.as_bytes();
    let len = run_len(bytes, at);
    let start = at + len;
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let run = run_len(bytes, i);
        if run == len {
            return Some(Inline {
                content: start..i,
                end: i + run,
                kind: Some(DocSpanKind::Code),
            });
        }
        i += run;
    }
    None
}

/// `[文字](地址)`，只留下文字。
fn link(text: &str, at: usize) -> Option<Inline> {
    let (label, _, end) = label_and_target(text, at)?;
    (!label.is_empty()).then_some(Inline {
        content: label,
        end,
        kind: Some(DocSpanKind::Link),
    })
}

/// 从 `at` 开始的 `![说明](地址)`：说明、地址的范围，以及到哪里为止。
pub(super) fn picture(text: &str, at: usize) -> Option<(Range<usize>, Range<usize>, usize)> {
    text[at..].starts_with("![").then_some(())?;
    label_and_target(text, at + 1)
}

/// 从 `at` 开始的 `[文字](地址)`：文字、地址的范围，以及到哪里为止。
fn label_and_target(text: &str, at: usize) -> Option<(Range<usize>, Range<usize>, usize)> {
    let label_end = closing(text, at, b'[', b']')?;
    let open = label_end + 1;
    let has_target = text.as_bytes().get(open) == Some(&b'(');
    let end = has_target.then(|| closing(text, open, b'(', b')'))??;
    Some((at + 1..label_end, open + 1..end, end + 1))
}

/// 和 `at` 处的 `open` 配对的 `close` 在哪里。
fn closing(text: &str, at: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut i = at;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            byte if byte == open => depth += 1,
            byte if byte == close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}
