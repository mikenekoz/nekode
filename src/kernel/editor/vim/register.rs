//! 寄存器：删掉和复制的内容，所有标签页共用。

use rustc_hash::FxHashMap;
use std::collections::VecDeque;

/// 不指名时用的寄存器。
pub const UNNAMED: char = '"';

/// 一次复制的内容。有几个光标就有几段。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clip {
    pub pieces: Vec<String>,
    /// 整行复制的，每段都以换行结尾。
    pub by_line: bool,
}

impl Clip {
    /// 别处来的一段文字；以换行结尾就当作整行。
    pub fn from_text(text: &str) -> Self {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        Self {
            by_line: text.ends_with('\n'),
            pieces: vec![text],
        }
    }

    pub fn text(&self) -> String {
        let separator = if self.by_line { "" } else { "\n" };
        self.pieces.join(separator)
    }

    pub(super) fn into_rows(self) -> Self {
        if self.by_line {
            return self;
        }
        Self {
            pieces: vec![format!("{}\n", self.text())],
            by_line: true,
        }
    }

    fn append(&mut self, more: Self) {
        let mut text = self.text();
        if more.by_line && !self.by_line {
            text.push('\n');
        }
        let ends_line = self.by_line && !more.by_line;
        text.push_str(&more.text());
        if ends_line {
            text.push('\n');
        }
        self.by_line |= more.by_line;
        self.pieces = vec![text];
    }
}

/// 内容是怎么来的，决定记到哪几个寄存器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Taken {
    Yanked,
    Deleted,
}

#[derive(Debug, Default)]
pub struct Registers {
    named: FxHashMap<char, Clip>,
    /// `"1` 到 `"9`：最近删掉的几次。
    deleted: VecDeque<Clip>,
    /// `""` 现在指的内容。
    unnamed: Option<Clip>,
}

impl Registers {
    pub fn get(&self, name: char) -> Option<&Clip> {
        match name {
            UNNAMED => self.unnamed.as_ref(),
            '1'..='9' => self.deleted.get(name as usize - '1' as usize),
            name => self.named.get(&name.to_ascii_lowercase()),
        }
    }

    pub fn set(&mut self, name: char, clip: Clip) {
        self.named.insert(name, clip);
    }

    pub fn take_deleted(&mut self, name: char, clip: Clip) {
        self.record(name, clip, Taken::Deleted);
    }

    /// 记下复制或删掉的内容。大写字母接在原来的后面，`"_` 哪里都不记。
    pub(super) fn record(&mut self, name: char, clip: Clip, taken: Taken) {
        match name {
            '_' => return,
            'A'..='Z' => {
                let name = name.to_ascii_lowercase();
                self.named.entry(name).or_default().append(clip.clone());
            }
            UNNAMED if taken == Taken::Yanked => {
                self.named.insert('0', clip.clone());
            }
            UNNAMED if clip.by_line || clip.text().contains('\n') => {
                self.deleted.push_front(clip.clone());
                self.deleted.truncate(9);
            }
            UNNAMED => {
                self.named.insert('-', clip.clone());
            }
            name => {
                self.named.insert(name, clip.clone());
            }
        }
        self.unnamed = Some(clip);
    }
}
