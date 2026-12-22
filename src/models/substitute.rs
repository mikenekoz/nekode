//! `:s` 的查找和替换：把 vim 写法的正则和替换内容翻译过来，算出每一处换成什么。

use regex::{Captures, Regex, RegexBuilder};
use ropey::Rope;
use std::iter::Peekable;
use std::ops::{Range, RangeInclusive};
use std::str::Chars;

/// 要换的一段（字符偏移）和换成什么。
pub type Replacement = (Range<usize>, String);

/// 一次替换：找什么、换成什么。
#[derive(Debug, Clone)]
pub struct Substitution {
    regex: Regex,
    template: Vec<Piece>,
    /// 一行里的每一处都换，而不只是第一处。
    pub every_match: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    /// 第几个括号里的内容，0 是找到的全部。
    Group(usize),
    Case(Case),
}

/// 后面的内容改成大写还是小写。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Case {
    AsIs,
    Upper,
    Lower,
    /// 只管下一个字。
    UpperNext,
    LowerNext,
}

impl Substitution {
    pub fn new(regex: Regex, template: &str, every_match: bool) -> Self {
        Self {
            regex,
            template: read_template(template),
            every_match,
        }
    }

    /// 这几行里要换的地方，从前到后。
    pub fn replacements(&self, rope: &Rope, rows: RangeInclusive<usize>) -> Vec<Replacement> {
        let start = rope.line_to_byte(*rows.start());
        let end = rope.line_to_byte(*rows.end() + 1);
        let text = rope.byte_slice(start..end).to_string();
        let mut found = Vec::new();
        // 上一处在哪一行：不加 `g` 时一行只换一处。
        let mut last: Option<Range<usize>> = None;
        for groups in self.regex.captures_iter(&text) {
            let Some(all) = groups.get(0) else {
                continue;
            };
            // 这几行的最后一个换行之后，已经是下一行了。
            let is_outside = all.start() == text.len() && text.ends_with('\n');
            let on_same_line = last
                .as_ref()
                .is_some_and(|last| !text[last.start..all.start()].contains('\n'));
            // `:s/x*/-/g` 换过前面之后，行尾的空处不再算一处。
            let is_leftover = all.is_empty()
                && on_same_line
                && matches!(text[all.start()..].chars().next(), None | Some('\n'));
            if is_outside || is_leftover || (on_same_line && !self.every_match) {
                continue;
            }
            last = Some(all.range());
            let at = |byte: usize| rope.byte_to_char(start + byte);
            found.push((at(all.start())..at(all.end()), self.expand(&groups)));
        }
        found
    }

    fn expand(&self, groups: &Captures<'_>) -> String {
        let mut text = String::new();
        let mut case = Case::AsIs;
        // `\u` 用过之后回到哪种。
        let mut lasting = Case::AsIs;
        for piece in &self.template {
            let part = match piece {
                Piece::Case(new) => {
                    let is_waiting = matches!(case, Case::UpperNext | Case::LowerNext);
                    match new {
                        Case::UpperNext | Case::LowerNext => case = *new,
                        // `\u\L`：先把一个字符变成大写，再轮到后面的小写。
                        Case::Upper | Case::Lower if is_waiting => lasting = *new,
                        _ => (case, lasting) = (*new, *new),
                    }
                    continue;
                }
                Piece::Text(text) => text.as_str(),
                Piece::Group(index) => groups.get(*index).map_or("", |group| group.as_str()),
            };
            for ch in part.chars() {
                match case {
                    Case::AsIs => text.push(ch),
                    Case::Upper | Case::UpperNext => text.extend(ch.to_uppercase()),
                    Case::Lower | Case::LowerNext => text.extend(ch.to_lowercase()),
                }
                case = lasting;
            }
        }
        text
    }
}

fn read_template(template: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut chars = template.chars();
    while let Some(ch) = chars.next() {
        let piece = match ch {
            '&' => Piece::Group(0),
            '\\' => match chars.next() {
                Some(digit @ '0'..='9') => Piece::Group(digit as usize - '0' as usize),
                Some('u') => Piece::Case(Case::UpperNext),
                Some('l') => Piece::Case(Case::LowerNext),
                Some('U') => Piece::Case(Case::Upper),
                Some('L') => Piece::Case(Case::Lower),
                Some('e' | 'E') => Piece::Case(Case::AsIs),
                other => {
                    text.push(match other {
                        Some('n' | 'r') => '\n',
                        Some('t') => '\t',
                        Some(other) => other,
                        None => '\\',
                    });
                    continue;
                }
            },
            ch => {
                text.push(ch);
                continue;
            }
        };
        if !text.is_empty() {
            pieces.push(Piece::Text(std::mem::take(&mut text)));
        }
        pieces.push(piece);
    }
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    pieces
}

/// 哪些标点不加反斜杠就有特殊含义。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Magic {
    /// `\v`：所有标点。
    Very,
    Normal,
    /// `\V`：只有开头的 `^` 和结尾的 `$`。
    None,
}

/// 编译一条 vim 写法的正则。写错了，或者用了做不到的写法，返回给用户看的说明。
pub fn compile_vim(pattern: &str, ignore_case: bool) -> Result<Regex, String> {
    let translated = Translator::new(pattern).translate()?;
    RegexBuilder::new(&translated.pattern)
        .case_insensitive(translated.ignore_case.unwrap_or(ignore_case))
        .multi_line(true)
        .crlf(true)
        .build()
        .map_err(|_| format!("Invalid pattern: {pattern}"))
}

/// 翻译成 Rust 写法的正则。
#[derive(Debug, PartialEq, Eq)]
pub struct Translated {
    pub pattern: String,
    /// 写了 `\c` 或 `\C`。
    pub ignore_case: Option<bool>,
}

pub fn translate_vim(pattern: &str) -> Result<Translated, String> {
    Translator::new(pattern).translate()
}

struct Translator<'a> {
    whole: &'a str,
    chars: Peekable<Chars<'a>>,
    magic: Magic,
    /// 在一段的开头：这里的 `^` 是行首，`*` 只是星号。
    at_start: bool,
    out: String,
}

impl<'a> Translator<'a> {
    fn new(pattern: &'a str) -> Self {
        Self {
            whole: pattern,
            chars: pattern.chars().peekable(),
            magic: Magic::Normal,
            at_start: true,
            out: String::new(),
        }
    }

    fn translate(mut self) -> Result<Translated, String> {
        let mut ignore_case = None;
        while let Some(ch) = self.chars.next() {
            let (ch, escaped) = match ch {
                '\\' => match self.chars.next() {
                    Some(ch) => (ch, true),
                    None => ('\\', false),
                },
                ch => (ch, false),
            };
            let bare = match self.magic {
                Magic::Very => ch.is_ascii_punctuation() && ch != '_',
                Magic::Normal => matches!(ch, '^' | '$' | '.' | '*' | '['),
                Magic::None => matches!(ch, '^' | '$'),
            };
            // 平时就特殊的，加了反斜杠反而是它自己。
            if bare == escaped {
                self.literal(ch);
                continue;
            }
            let was_start = std::mem::replace(&mut self.at_start, false);
            match ch {
                'c' => ignore_case = Some(true),
                'C' => ignore_case = Some(false),
                'v' => self.magic = Magic::Very,
                'm' => self.magic = Magic::Normal,
                'M' | 'V' => self.magic = Magic::None,
                _ => {
                    self.special(ch, was_start)?;
                    continue;
                }
            }
            self.at_start = was_start;
        }
        Ok(Translated {
            pattern: self.out,
            ignore_case,
        })
    }

    fn literal(&mut self, ch: char) {
        self.at_start = false;
        self.out
            .push_str(&regex::escape(ch.encode_utf8(&mut [0; 4])));
    }

    fn special(&mut self, ch: char, at_start: bool) -> Result<(), String> {
        let class = match ch {
            '^' if at_start => {
                self.at_start = true;
                "^"
            }
            '$' if self.at_end() => "$",
            '*' if !at_start || self.out.ends_with(r"\n") => "*",
            '.' => ".",
            '+' => "+",
            '?' | '=' => "?",
            '<' => r"\b{start}",
            '>' => r"\b{end}",
            ')' => ")",
            '(' | '|' => {
                self.at_start = true;
                self.out.push(ch);
                return Ok(());
            }
            '%' if self.chars.next_if_eq(&'(').is_some() => {
                self.at_start = true;
                "(?:"
            }
            '%' if self.magic != Magic::Very => {
                // `\%(` 里的括号不用再加反斜杠；别的 `\%` 写法都做不到。
                return Err(self.unsupported("\\%"));
            }
            '{' => return self.repeat(),
            '[' => return self.collection(),
            'n' => {
                self.at_start = true;
                r"\n"
            }
            't' => r"\t",
            'r' => r"\r",
            'e' => r"\x1B",
            's' => r"[ \t]",
            'S' => r"[^ \t\n]",
            'd' => "[0-9]",
            'D' => r"[^0-9\n]",
            'k' | 'i' => r"\w",
            'w' => "[0-9A-Za-z_]",
            'W' => r"[^0-9A-Za-z_\n]",
            'a' => "[A-Za-z]",
            'A' => r"[^A-Za-z\n]",
            // 问的就是大小写，不能跟着忽略。
            'l' => "(?-i:[a-z])",
            'L' => r"(?-i:[^a-z\n])",
            'u' => "(?-i:[A-Z])",
            'U' => r"(?-i:[^A-Z\n])",
            'h' => "[A-Za-z_]",
            'H' => r"[^A-Za-z_\n]",
            'x' => "[0-9A-Fa-f]",
            'X' => r"[^0-9A-Fa-f\n]",
            'o' => "[0-7]",
            '_' => match self.chars.next() {
                Some('s') => r"[ \t\n]",
                Some('.') => "(?s:.)",
                Some('^') => "^",
                Some('$') => "$",
                _ => return Err(self.unsupported("\\_")),
            },
            'z' | '@' | '&' | '0'..='9' => {
                return Err(self.unsupported(&format!("\\{ch}")));
            }
            ch => {
                self.literal(ch);
                return Ok(());
            }
        };
        self.out.push_str(class);
        Ok(())
    }

    fn unsupported(&self, what: &str) -> String {
        format!("{what} is not supported in patterns: {}", self.whole)
    }

    /// `$` 后面这一段是不是就结束了。
    fn at_end(&self) -> bool {
        let mut rest = self.chars.clone();
        match (rest.next(), self.magic) {
            (None, _) | (Some('|' | ')'), Magic::Very) => true,
            (Some('\\'), _) => matches!(rest.next(), Some('|' | ')' | 'n')),
            _ => false,
        }
    }

    /// `\{2,3}`；带减号的能少就少。
    fn repeat(&mut self) -> Result<(), String> {
        let is_lazy = self.chars.next_if_eq(&'-').is_some();
        let mut bounds = String::new();
        loop {
            match self.chars.next() {
                Some('}') => break,
                Some('\\') if self.chars.peek() == Some(&'}') => {}
                Some(ch @ ('0'..='9' | ',')) => bounds.push(ch),
                _ => return Err(format!("Invalid pattern: {}", self.whole)),
            }
        }
        match bounds.as_str() {
            "" | "," => self.out.push('*'),
            bounds if bounds.starts_with(',') => self.out.push_str(&format!("{{0{bounds}}}")),
            bounds => self.out.push_str(&format!("{{{bounds}}}")),
        }
        if is_lazy {
            self.out.push('?');
        }
        Ok(())
    }

    /// `[a-z]`；没有右边那个就只是一个括号。
    fn collection(&mut self) -> Result<(), String> {
        let mut rest = self.chars.clone();
        let is_negated = rest.next_if_eq(&'^').is_some();
        let mut class = String::from(if is_negated { r"[^\n" } else { "[" });
        let mut is_first = true;
        loop {
            let Some(ch) = rest.next() else {
                self.literal('[');
                return Ok(());
            };
            match ch {
                ']' if !is_first => break,
                '\\' => match rest.peek().copied() {
                    Some(next @ ('n' | 't' | 'r')) => {
                        rest.next();
                        class.push('\\');
                        class.push(next);
                    }
                    Some(next @ (']' | '\\' | '^' | '-')) => {
                        rest.next();
                        class.push('\\');
                        class.push(next);
                    }
                    _ => class.push_str(r"\\"),
                },
                '[' if rest.peek() == Some(&':') => {
                    let mut ahead = rest.clone();
                    let name: String = ahead.by_ref().take_while(|ch| *ch != ']').collect();
                    match name.len() > 2 && name.ends_with(':') {
                        true => {
                            class.push_str(&format!("[{name}]"));
                            rest = ahead;
                        }
                        false => class.push_str(r"\["),
                    }
                }
                '-' => class.push('-'),
                ch if ch.is_ascii_punctuation() => {
                    class.push('\\');
                    class.push(ch);
                }
                ch => class.push(ch),
            }
            is_first = false;
        }
        class.push(']');
        self.chars = rest;
        // 和 `\u` 一样，问的就是大小写。
        match class.contains("[:upper:]") || class.contains("[:lower:]") {
            true => self.out.push_str(&format!("(?-i:{class})")),
            false => self.out.push_str(&class),
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/models/substitute.rs"]
mod tests;
