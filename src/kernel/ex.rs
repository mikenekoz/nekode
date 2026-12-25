//! `:` 后面写全了的 vim 命令：读懂它要做什么。执行在 [`crate::kernel::store`] 里。
//!
//! 语法是 `[范围] 命令[!] [参数]`，几条命令之间用 `|` 隔开。

use crate::core::edit::Operator;
use crate::core::Command;
use crate::kernel::editor::UNNAMED;

/// 从哪里数起。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Base {
    /// 第几行，从 1 数起。
    Line(usize),
    Current,
    Last,
    Mark(char),
    Pattern {
        pattern: String,
        forward: bool,
    },
}

/// 一行，`.+3` 是往下数三行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub base: Base,
    pub offset: isize,
}

/// 命令前面写的范围。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rows {
    /// 没写。
    Unsaid,
    One(Address),
    Span(Address, Address),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substitute {
    /// 空的是上一次找的内容。
    pub pattern: String,
    /// 写到第二个分隔符了；还没写到时先不预览换成什么。
    pub template: Option<String>,
    pub every_match: bool,
    pub ignore_case: bool,
    pub confirms: bool,
    /// 只数有几处，不换。
    pub counts: bool,
    /// 一处都没找到也不算出错。
    pub may_find_nothing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ex {
    /// 只写了范围：去那一行。
    Goto,
    Run(Command),
    Write {
        path: Option<String>,
        force: bool,
    },
    WriteAll,
    Quit {
        /// 所有文件，而不只是正在看的这个。
        all: bool,
        force: bool,
    },
    Close {
        force: bool,
    },
    Edit {
        path: Option<String>,
        force: bool,
    },
    /// 没有内容时重复上一次。
    Substitute(Option<Substitute>),
    /// `:g`；`inverted` 时是没找到的那些行。
    Global {
        pattern: String,
        inverted: bool,
        command: Box<Ex>,
    },
    /// 对这几行做一次操作。
    Operate {
        operator: Operator,
        register: char,
        /// 从范围的最后一行起一共几行。
        count: Option<usize>,
        /// `:>>` 做两遍。
        times: usize,
    },
    Join {
        spaced: bool,
    },
    Put {
        register: char,
        before: bool,
    },
    /// 移到或抄到某一行后面。
    Transfer {
        to: Address,
        copies: bool,
    },
    Sort {
        reversed: bool,
        unique: bool,
        numeric: bool,
        ignore_case: bool,
    },
    StopHighlighting,
    Set(Vec<String>),
    /// 看某次提交；没写是哪次，就看还没提交的改动。
    Review(Option<String>),
    Help,
}

impl Ex {
    /// 会不会改动正文。
    pub fn changes_text(&self) -> bool {
        !matches!(
            self,
            Self::Goto
                | Self::Write { .. }
                | Self::WriteAll
                | Self::Quit { .. }
                | Self::Close { .. }
                | Self::Edit { .. }
                | Self::StopHighlighting
                | Self::Set(_)
                | Self::Review(_)
                | Self::Help
                | Self::Run(Command::SaveAndQuit | Command::NextTab | Command::PrevTab)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExLine {
    pub rows: Rows,
    pub command: Ex,
    /// 给用户看的说明。
    pub label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExError {
    /// 没有这个命令。
    Unknown(String),
    /// 有这个命令，后面写得不对。
    Invalid(String),
}

type Parsed<T> = Result<T, ExError>;

fn invalid<T>(message: impl Into<String>) -> Parsed<T> {
    Err(ExError::Invalid(message.into()))
}

/// 一个命令的名字。写到 `short` 那么长就认得，写全也行。
#[derive(Debug)]
pub struct ExName {
    pub short: &'static str,
    long: &'static str,
    pub label: &'static str,
    kind: Kind,
    /// 后面跟文件路径。
    pub takes_path: bool,
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Write,
    WriteAll,
    WriteQuit,
    Quit,
    QuitAll,
    Edit,
    Close,
    NextTab,
    PrevTab,
    Substitute,
    Operate(Operator),
    Join,
    Put,
    Move,
    Copy,
    Global,
    GlobalNot,
    Sort,
    Undo,
    Redo,
    StopHighlighting,
    Set,
    Review,
    Help,
}

const fn name(short: &'static str, long: &'static str, kind: Kind, label: &'static str) -> ExName {
    ExName {
        short,
        long,
        label,
        kind,
        takes_path: matches!(kind, Kind::Write | Kind::Edit),
    }
}

/// 列出来的顺序就是给用户看的顺序。
pub static NAMES: &[ExName] = &[
    name(
        "w",
        "write",
        Kind::Write,
        "Save (or :w path to save a copy)",
    ),
    name("wa", "wall", Kind::WriteAll, "Save all files"),
    name("wq", "wq", Kind::WriteQuit, "Save and quit"),
    name("x", "xit", Kind::WriteQuit, "Save and quit"),
    name("wqa", "wqall", Kind::WriteQuit, "Save all files and quit"),
    name("xa", "xall", Kind::WriteQuit, "Save all files and quit"),
    name("q", "quit", Kind::Quit, "Quit (:q! drops unsaved changes)"),
    name(
        "qa",
        "qall",
        Kind::QuitAll,
        "Quit (:qa! drops all unsaved changes)",
    ),
    name(
        "quita",
        "quitall",
        Kind::QuitAll,
        "Quit (:qa! drops all unsaved changes)",
    ),
    name(
        "e",
        "edit",
        Kind::Edit,
        "Open a file (:e! reloads this one)",
    ),
    name("tabe", "tabedit", Kind::Edit, "Open a file"),
    name("tabnew", "tabnew", Kind::Edit, "Open a file"),
    name(
        "bd",
        "bdelete",
        Kind::Close,
        "Close tab (:bd! drops unsaved changes)",
    ),
    name("tabc", "tabclose", Kind::Close, "Close tab"),
    name("bn", "bnext", Kind::NextTab, "Next tab"),
    name("bp", "bprevious", Kind::PrevTab, "Previous tab"),
    name("bN", "bNext", Kind::PrevTab, "Previous tab"),
    name("tabn", "tabnext", Kind::NextTab, "Next tab"),
    name("tabp", "tabprevious", Kind::PrevTab, "Previous tab"),
    name("tabN", "tabNext", Kind::PrevTab, "Previous tab"),
    name(
        "s",
        "substitute",
        Kind::Substitute,
        "Replace: :s/old/new/g, :%s/old/new/gc",
    ),
    name(
        "g",
        "global",
        Kind::Global,
        "Delete or replace in matching lines: :g/text/d",
    ),
    name(
        "v",
        "vglobal",
        Kind::GlobalNot,
        "The same for the other lines: :v/text/d",
    ),
    name(
        "d",
        "delete",
        Kind::Operate(Operator::Delete),
        "Delete lines: :10,20d",
    ),
    name(
        "y",
        "yank",
        Kind::Operate(Operator::Yank),
        "Copy lines: :.,$y",
    ),
    name("pu", "put", Kind::Put, "Paste as new lines below"),
    name("m", "move", Kind::Move, "Move lines: :m 0, :m +1"),
    name("t", "t", Kind::Copy, "Duplicate lines: :t."),
    name("co", "copy", Kind::Copy, "Duplicate lines: :co $"),
    name("j", "join", Kind::Join, "Join lines"),
    name("sor", "sort", Kind::Sort, "Sort lines: :sort, :sort! u"),
    name("u", "undo", Kind::Undo, "Undo"),
    name("red", "redo", Kind::Redo, "Redo"),
    name(
        "noh",
        "nohlsearch",
        Kind::StopHighlighting,
        "Stop highlighting matches",
    ),
    name("se", "set", Kind::Set, "Change a setting for now: :set rnu"),
    name(
        "rev",
        "review",
        Kind::Review,
        "Review changes, or a commit: :review 1a2b3c",
    ),
    name("h", "help", Kind::Help, "List these commands"),
    name(">", ">", Kind::Operate(Operator::Indent), "Indent lines"),
    name("<", "<", Kind::Operate(Operator::Outdent), "Outdent lines"),
    name("=", "=", Kind::Operate(Operator::Format), "Format lines"),
];

impl ExName {
    fn is_called(&self, word: &str) -> bool {
        word.starts_with(self.short) && self.long.starts_with(word)
    }

    /// 接着往下写能不能写成它。
    pub fn begins_with(&self, word: &str) -> bool {
        self.long.starts_with(word)
    }
}

pub fn find_name(word: &str) -> Option<&'static ExName> {
    NAMES.iter().find(|name| name.is_called(word))
}

pub fn parse(line: &str) -> Parsed<Vec<ExLine>> {
    let mut reader = Reader { rest: line };
    let mut commands = Vec::new();
    loop {
        reader.skip_blanks();
        commands.push(reader.line()?);
        reader.skip_blanks();
        if !reader.take('|') {
            break;
        }
    }
    match reader.rest {
        "" => Ok(commands),
        rest => invalid(format!("Trailing characters: {rest}")),
    }
}

struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn take(&mut self, ch: char) -> bool {
        match self.rest.strip_prefix(ch) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn take_while(&mut self, wanted: impl Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|ch| !wanted(ch)).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }

    fn skip_blanks(&mut self) {
        self.take_while(|ch| ch == ' ' || ch == '\t' || ch == ':');
    }

    fn number(&mut self) -> Option<usize> {
        // 数字太大就当作最大的那个，反正没有那么多行。
        let digits = self.take_while(|ch| ch.is_ascii_digit());
        (!digits.is_empty()).then(|| digits.parse().unwrap_or(usize::MAX / 4))
    }

    /// 到没有转义的 `end` 为止，连它一起读掉；没写就到最后。返回写没写。
    fn until(&mut self, end: char) -> (String, bool) {
        let mut text = String::new();
        let mut chars = self.rest.char_indices();
        while let Some((index, ch)) = chars.next() {
            if ch == end {
                self.rest = &self.rest[index + ch.len_utf8()..];
                return (text, true);
            }
            if ch == '\\' {
                match chars.next() {
                    Some((_, next)) if next == end => text.push(next),
                    Some((_, next)) => text.extend([ch, next]),
                    None => text.push(ch),
                }
            } else {
                text.push(ch);
            }
        }
        self.rest = "";
        (text, false)
    }

    /// 普通的参数，到 `|` 为止。
    fn argument(&mut self) -> &'a str {
        let escaped = |at: usize| self.rest[..at].ends_with('\\');
        let mut bars = self.rest.match_indices('|').map(|(at, _)| at);
        let end = bars.find(|at| !escaped(*at)).unwrap_or(self.rest.len());
        let (argument, rest) = self.rest.split_at(end);
        self.rest = rest;
        argument.trim()
    }

    fn line(&mut self) -> Parsed<ExLine> {
        let rows = self.rows()?;
        self.skip_blanks();
        let line = |command, label| {
            Ok(ExLine {
                rows: rows.clone(),
                command,
                label,
            })
        };
        let symbol = self.peek();
        match symbol {
            None | Some('|') if rows == Rows::Unsaid => {
                return Err(ExError::Unknown(String::new()))
            }
            None | Some('|') => return line(Ex::Goto, "Go to line"),
            Some('!') => return invalid("Running shell commands is not supported"),
            Some('&') => {
                self.take_while(|ch| ch == '&');
                return line(Ex::Substitute(None), "Repeat the last replacement");
            }
            _ => {}
        }
        let word = match symbol {
            Some(ch @ ('<' | '>' | '=')) => &self.rest[..ch.len_utf8()],
            _ => {
                let word = self.rest.find(|ch: char| !ch.is_ascii_alphabetic());
                &self.rest[..word.unwrap_or(self.rest.len())]
            }
        };
        let Some(name) = find_name(word) else {
            let said = self.take_while(|ch| !ch.is_whitespace() && ch != '|');
            return Err(ExError::Unknown(said.to_string()));
        };
        self.rest = &self.rest[word.len()..];
        let command = self.command(name.kind, word)?;
        line(command, name.label)
    }

    fn command(&mut self, kind: Kind, word: &str) -> Parsed<Ex> {
        if let Kind::Operate(operator @ (Operator::Indent | Operator::Outdent)) = kind {
            let more = self.take_while(|ch| word.starts_with(ch)).len();
            return self.operate(operator, 1 + more);
        }
        let force = self.take('!');
        // 这些后面不能再写别的。
        let plain = match kind {
            Kind::WriteAll => Some(Ex::WriteAll),
            Kind::WriteQuit => Some(Ex::Run(Command::SaveAndQuit)),
            Kind::Quit => Some(Ex::Quit { all: false, force }),
            Kind::QuitAll => Some(Ex::Quit { all: true, force }),
            Kind::Close => Some(Ex::Close { force }),
            Kind::NextTab => Some(Ex::Run(Command::NextTab)),
            Kind::PrevTab => Some(Ex::Run(Command::PrevTab)),
            Kind::Undo => Some(Ex::Run(Command::Undo)),
            Kind::Redo => Some(Ex::Run(Command::Redo)),
            Kind::StopHighlighting => Some(Ex::StopHighlighting),
            _ => None,
        };
        if let Some(command) = plain {
            return Ok(command);
        }
        Ok(match kind {
            Kind::Write => Ex::Write {
                path: self.path(),
                force,
            },
            Kind::Edit => Ex::Edit {
                path: self.path(),
                force,
            },
            Kind::Operate(operator) => return self.operate(operator, 1),
            Kind::Join => Ex::Join { spaced: !force },
            Kind::Put => Ex::Put {
                register: self.register(),
                before: force,
            },
            Kind::Move | Kind::Copy => {
                self.skip_blanks();
                let Some(to) = self.address()? else {
                    return invalid("Where to? For example :m 0 or :t .");
                };
                Ex::Transfer {
                    to,
                    copies: matches!(kind, Kind::Copy),
                }
            }
            Kind::Substitute => return self.substitute(),
            Kind::Global | Kind::GlobalNot => {
                return self.global(force || matches!(kind, Kind::GlobalNot));
            }
            Kind::Sort => {
                let flags = self.argument();
                if let Some(flag) = flags
                    .chars()
                    .find(|ch| !matches!(ch, 'u' | 'n' | 'i' | ' '))
                {
                    return invalid(format!("Unknown sort flag: {flag}"));
                }
                Ex::Sort {
                    reversed: force,
                    unique: flags.contains('u'),
                    numeric: flags.contains('n'),
                    ignore_case: flags.contains('i'),
                }
            }
            Kind::Review => {
                let commit = self.argument();
                Ex::Review((!commit.is_empty()).then(|| commit.to_string()))
            }
            Kind::Set => {
                let options = self.argument().split_whitespace();
                Ex::Set(options.map(str::to_string).collect())
            }
            _ => {
                self.argument();
                Ex::Help
            }
        })
    }

    fn path(&mut self) -> Option<String> {
        let path = self.argument().replace("\\ ", " ");
        (!path.is_empty()).then_some(path)
    }

    fn register(&mut self) -> char {
        self.skip_blanks();
        let named = |ch: &char| ch.is_ascii_alphabetic() || matches!(ch, '"' | '+' | '*' | '_');
        let register = self.peek().filter(named);
        if let Some(register) = register {
            self.take(register);
        }
        register.unwrap_or(UNNAMED)
    }

    fn operate(&mut self, operator: Operator, times: usize) -> Parsed<Ex> {
        let register = self.register();
        self.skip_blanks();
        Ok(Ex::Operate {
            operator,
            register,
            count: self.number(),
            times,
        })
    }

    fn substitute(&mut self) -> Parsed<Ex> {
        let blanks = self.rest.len();
        self.take_while(|ch| ch == ' ');
        let had_blank = self.rest.len() < blanks;
        let is_delimiter =
            |ch: &char| !ch.is_alphanumeric() && !matches!(ch, '\\' | '"' | '|' | ' ');
        let Some(delimiter) = self.peek().filter(is_delimiter) else {
            return match self.rest.is_empty() || self.rest.starts_with('|') || had_blank {
                true => Ok(Ex::Substitute(None)),
                false => invalid("Try :s/old/new/"),
            };
        };
        self.take(delimiter);
        let (pattern, closed) = self.until(delimiter);
        // 替换内容可以不写右边的分隔符。
        let template = closed.then(|| self.until(delimiter).0);
        let flags = self.take_while(|ch| ch.is_ascii_alphabetic() || ch == '&');
        if let Some(flag) = flags.chars().find(|flag| !"&cegiIn".contains(*flag)) {
            return invalid(format!("Unknown flag: {flag}"));
        }
        Ok(Ex::Substitute(Some(Substitute {
            pattern,
            template,
            every_match: flags.contains('g'),
            ignore_case: flags.contains('i'),
            confirms: flags.contains('c'),
            counts: flags.contains('n'),
            may_find_nothing: flags.contains('e'),
        })))
    }

    fn global(&mut self, inverted: bool) -> Parsed<Ex> {
        self.skip_blanks();
        let is_delimiter = |ch: &char| !ch.is_alphanumeric() && !matches!(ch, '\\' | '"' | '|');
        let Some(delimiter) = self.peek().filter(is_delimiter) else {
            return invalid("Try :g/text/d");
        };
        self.take(delimiter);
        let (pattern, _) = self.until(delimiter);
        self.skip_blanks();
        let command = match self.line() {
            Ok(line) if line.rows == Rows::Unsaid => line.command,
            Err(ExError::Invalid(message)) => return invalid(message),
            _ => return invalid(ONLY_WITH_GLOBAL),
        };
        match command {
            Ex::Operate {
                operator: Operator::Delete,
                ..
            }
            | Ex::Substitute(Some(_)) => Ok(Ex::Global {
                pattern,
                inverted,
                command: Box::new(command),
            }),
            _ => invalid(ONLY_WITH_GLOBAL),
        }
    }

    fn rows(&mut self) -> Parsed<Rows> {
        if self.take('%') {
            let first = Address::new(Base::Line(1));
            return Ok(Rows::Span(first, Address::new(Base::Last)));
        }
        let first = self.address()?;
        self.take_while(|ch| ch == ' ');
        if !self.take(',') && !self.take(';') {
            return Ok(first.map_or(Rows::Unsaid, Rows::One));
        }
        self.take_while(|ch| ch == ' ');
        let here = || Address::new(Base::Current);
        let last = self.address()?.unwrap_or_else(here);
        Ok(Rows::Span(first.unwrap_or_else(here), last))
    }

    fn address(&mut self) -> Parsed<Option<Address>> {
        let base = match self.peek() {
            Some('0'..='9') => self.number().map(Base::Line),
            Some('.') => {
                self.take('.');
                Some(Base::Current)
            }
            Some('$') => {
                self.take('$');
                Some(Base::Last)
            }
            Some('\'') => {
                self.take('\'');
                let Some(mark) = self.peek() else {
                    return invalid("Which mark?");
                };
                self.take(mark);
                Some(Base::Mark(mark))
            }
            Some(end @ ('/' | '?')) => {
                self.take(end);
                let (pattern, _) = self.until(end);
                let forward = end == '/';
                Some(Base::Pattern { pattern, forward })
            }
            Some('+' | '-') => Some(Base::Current),
            _ => None,
        };
        let Some(base) = base else {
            return Ok(None);
        };
        let mut address = Address::new(base);
        while let Some(sign @ ('+' | '-')) = self.peek() {
            self.take(sign);
            let steps = self.number().unwrap_or(1) as isize;
            address.offset += if sign == '+' { steps } else { -steps };
        }
        Ok(Some(address))
    }
}

const ONLY_WITH_GLOBAL: &str = "Only d and s work here: :g/text/d, :g/text/s/old/new/";

impl Address {
    fn new(base: Base) -> Self {
        Self { base, offset: 0 }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/ex.rs"]
mod tests;
