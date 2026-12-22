//! 在正文里一个字一个字地走，用来找词的边界。
//!
//! 每一行末尾的换行符占一格，算作空白。文件末尾的换行符后面不再有一行。

use ropey::Rope;

/// 走一步之后到了哪里。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// 还在这一行的字上。
    Inside,
    /// 这一行的末尾。
    LineEnd,
    /// 另一行。
    OtherLine,
}

#[derive(Clone)]
pub(super) struct Walker<'a> {
    rope: &'a Rope,
    pub at: usize,
    /// 最后一行的末尾。
    end: usize,
    /// 只按空白分词。
    big: bool,
}

/// 空白是 0，标点是 1，其余的同一类连成一个词。
type Class = u32;
const BLANK: Class = 0;

impl<'a> Walker<'a> {
    pub fn new(rope: &'a Rope, at: usize, big: bool) -> Self {
        let end = end_of_text(rope);
        let at = at.min(end);
        Self { rope, at, end, big }
    }

    pub fn is_line_end(&self) -> bool {
        self.at >= self.end || is_break(self.rope, self.at)
    }

    pub fn is_line_start(&self) -> bool {
        self.at == 0 || self.rope.char(self.at - 1) == '\n'
    }

    fn is_empty_line(&self) -> bool {
        self.is_line_start() && self.is_line_end()
    }

    pub fn class(&self) -> Class {
        if self.is_line_end() {
            return BLANK;
        }
        match class_of(self.rope.char(self.at)) {
            BLANK => BLANK,
            _ if self.big => 1,
            class => class,
        }
    }

    pub fn is_blank(&self) -> bool {
        self.class() == BLANK
    }

    /// 往后一格；已经在文件末尾就没有。
    pub fn next(&mut self) -> Option<Step> {
        if self.is_line_end() {
            if self.at >= self.end {
                return None;
            }
            let row = self.rope.char_to_line(self.at);
            self.at = self.rope.line_to_char(row + 1);
            return Some(Step::OtherLine);
        }
        self.at += 1;
        while !self.is_line_end() && joins_previous(self.rope.char(self.at)) {
            self.at += 1;
        }
        Some(match self.is_line_end() {
            true => Step::LineEnd,
            false => Step::Inside,
        })
    }

    /// 往前一格；已经在文件开头就没有。
    pub fn back(&mut self) -> Option<Step> {
        if self.at == 0 {
            return None;
        }
        self.at -= 1;
        if self.rope.char(self.at) == '\n' {
            if self.at > 0 && self.rope.char(self.at - 1) == '\r' {
                self.at -= 1;
            }
            return Some(Step::OtherLine);
        }
        while !self.is_line_start() && joins_previous(self.rope.char(self.at)) {
            self.at -= 1;
        }
        Some(Step::Inside)
    }

    /// 同 [`Self::next`]，但不停在行尾，除非那是空行。
    pub fn next_char(&mut self) -> Option<Step> {
        match self.next()? {
            Step::Inside => Some(Step::Inside),
            _ if self.is_line_start() => Some(Step::OtherLine),
            _ => self.next(),
        }
    }

    pub fn back_char(&mut self) -> Option<Step> {
        match self.back()? {
            Step::OtherLine if !self.is_line_start() => self.back(),
            step => Some(step),
        }
    }

    /// 走过同一类的字；走到头时返回 `false`。
    fn skip(&mut self, class: Class, forward: bool) -> bool {
        while self.class() == class {
            let step = match forward {
                true => self.next(),
                false => self.back(),
            };
            if step.is_none() {
                return false;
            }
        }
        true
    }

    /// `w`。`within_line` 时最后一个词只到行尾，不去下一行：给操作符用。
    pub fn next_word(&mut self, count: usize, within_line: bool) -> bool {
        for left in (0..count).rev() {
            let stops = within_line && left == 0;
            let class = self.class();
            let on_last_line = self.is_on_last_line();
            match self.next() {
                None => return false,
                Some(Step::Inside) => {}
                Some(_) if on_last_line => return false,
                Some(_) if stops => return true,
                Some(_) => {}
            }
            if class != BLANK {
                while self.class() == class {
                    match self.next() {
                        None => return true,
                        Some(Step::Inside) => {}
                        Some(_) if stops => return true,
                        Some(_) => {}
                    }
                }
            }
            while self.is_blank() && !self.is_empty_line() {
                match self.next() {
                    None => return true,
                    Some(Step::Inside) => {}
                    Some(_) if on_last_line || stops => return true,
                    Some(_) => {}
                }
            }
        }
        true
    }

    /// `b`。`stay` 时已经在词的开头就不动。
    pub fn previous_word(&mut self, count: usize, mut stay: bool) -> bool {
        for _ in 0..count {
            let class = self.class();
            if self.back().is_none() {
                return false;
            }
            if !stay || class == BLANK || self.class() == class {
                while self.is_blank() {
                    if self.is_empty_line() {
                        break;
                    }
                    if self.back().is_none() {
                        return true;
                    }
                }
                if self.is_empty_line() {
                    stay = false;
                    continue;
                }
                if !self.skip(self.class(), false) {
                    return true;
                }
            }
            self.next();
            stay = false;
        }
        true
    }

    /// `e`。`stay` 时已经在词尾就不动，`stops_at_empty` 时停在空行上。
    pub fn word_end(&mut self, count: usize, mut stay: bool, stops_at_empty: bool) -> bool {
        for _ in 0..count {
            let class = self.class();
            if self.next().is_none() {
                return false;
            }
            if class != BLANK && self.class() == class {
                if !self.skip(class, true) {
                    return false;
                }
            } else if !stay || class == BLANK {
                while self.is_blank() {
                    if stops_at_empty && self.is_empty_line() {
                        return true;
                    }
                    if self.next().is_none() {
                        return false;
                    }
                }
                if !self.skip(self.class(), true) {
                    return false;
                }
            }
            self.back();
            stay = false;
        }
        true
    }

    /// `ge`。`within_line` 时到了行首就停。
    pub fn previous_word_end(&mut self, count: usize, within_line: bool) -> bool {
        let leaves = |step| within_line && step == Step::OtherLine;
        for _ in 0..count {
            let class = self.class();
            match self.back() {
                None => return false,
                Some(step) if leaves(step) => return true,
                Some(_) => {}
            }
            while class != BLANK && self.class() == class {
                match self.back() {
                    Some(step) if !leaves(step) => {}
                    _ => return true,
                }
            }
            while self.is_blank() && !self.is_empty_line() {
                match self.back() {
                    Some(step) if !leaves(step) => {}
                    _ => return true,
                }
            }
        }
        true
    }

    /// 退到这一段同类的字的开头，不离开这一行。
    pub fn start_of_run(&mut self) {
        let class = self.class();
        while !self.is_line_start() {
            let before = self.at;
            self.back();
            if self.class() != class {
                self.at = before;
                return;
            }
        }
    }

    fn is_on_last_line(&self) -> bool {
        self.rope.char_to_line(self.at) == self.rope.char_to_line(self.end)
    }
}

/// 最后一行内容的末尾，它的换行符不算。
pub(super) fn end_of_text(rope: &Rope) -> usize {
    let len = rope.len_chars();
    match len.checked_sub(1) {
        Some(last) if rope.char(last) == '\n' => match last.checked_sub(1) {
            Some(before) if rope.char(before) == '\r' => before,
            _ => last,
        },
        _ => len,
    }
}

fn is_break(rope: &Rope, at: usize) -> bool {
    match rope.char(at) {
        '\n' => true,
        '\r' => rope.get_char(at + 1) == Some('\n'),
        _ => false,
    }
}

/// 和前一个字符合起来才是一个字。
fn joins_previous(ch: char) -> bool {
    matches!(ch,
        '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
}

/// 和 Neovim 的分法一致：汉字、假名、谚文各自连成词，中文标点算标点。
fn class_of(ch: char) -> Class {
    match ch {
        ' ' | '\t' | '\0' | '\u{a0}' => BLANK,
        '_' => 2,
        ch if ch.is_ascii_alphanumeric() => 2,
        '\0'..='\u{bf}' if ch != '\u{b5}' => 1,
        '\u{2000}'..='\u{200b}' | '\u{2028}'..='\u{2029}' | '\u{202f}' | '\u{205f}' => BLANK,
        '\u{3000}' => BLANK,
        '\u{2070}'..='\u{207f}' => 0x2070,
        '\u{2080}'..='\u{2094}' => 0x2080,
        '\u{2800}'..='\u{28ff}' => 0x2800,
        '\u{37e}' | '\u{387}' | '\u{55a}'..='\u{55f}' | '\u{589}' => 1,
        '\u{200c}'..='\u{206f}' | '\u{20a0}'..='\u{2998}' | '\u{29d8}'..='\u{29db}' => 1,
        '\u{29fc}'..='\u{29fd}' | '\u{2e00}'..='\u{2e7f}' | '\u{3001}'..='\u{3020}' => 1,
        '\u{3030}' | '\u{303d}' | '\u{fd3e}'..='\u{fd3f}' | '\u{fe30}'..='\u{fe6b}' => 1,
        '\u{ff00}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff40}' => 1,
        '\u{ff5b}'..='\u{ff65}' => 1,
        '\u{1f000}'..='\u{1faff}' => 3,
        '\u{3040}'..='\u{309f}' => 0x3040,
        '\u{30a0}'..='\u{30ff}' => 0x30a0,
        '\u{3300}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}' => 0x4e00,
        '\u{ac00}'..='\u{d7a3}' => 0xac00,
        _ => 2,
    }
}
