//! vim 的按键怎么变成命令。这里不碰正文：执行在 [`crate::kernel::editor`] 里。
//!
//! 每按一个键，就把还没用掉的键从头读一遍：读得通就执行，读到一半就等下一个键。
//! 语法是 `["寄存器] [次数] 操作 [次数] 移动或对象`。

use crate::core::edit::{Edit, Motion, Object, Operator, ScreenPart, Target};
use crate::core::event::{Key, KeyCode, KeyModifiers};
use crate::core::vim::{InsertAt, VimCommand, VimMode, VisualKind};
use crate::core::Command;
use crate::kernel::editor::UNNAMED;

const MAX_COUNT: usize = 99_999;

/// 方向键在等移动的时候也算数，用不会打出来的字符代表。
const ARROWS: [(KeyCode, char, char); 6] = [
    (KeyCode::Left, '\u{f0000}', 'h'),
    (KeyCode::Right, '\u{f0001}', 'l'),
    (KeyCode::Up, '\u{f0002}', 'k'),
    (KeyCode::Down, '\u{f0003}', 'j'),
    (KeyCode::Home, '\u{f0004}', '0'),
    (KeyCode::End, '\u{f0005}', '$'),
];
const BACKSPACE: char = '\u{8}';
const DELETE: char = '\u{7f}';

/// 按了一半的命令。
#[derive(Debug, Default)]
pub struct VimKeys {
    pressed: Vec<char>,
    /// 上一次 `f` `t`，给 `;` `,` 用。
    last_find: Option<Find>,
    pub is_recording: bool,
}

#[derive(Debug, Clone, Copy)]
struct Find {
    ch: char,
    forward: bool,
    till: bool,
}

/// 读不下去的原因。
#[derive(Debug, PartialEq, Eq)]
enum Stop {
    /// 还没按完。
    More,
    /// 没有这样的命令。
    Unknown,
}

type Parsed<T> = Result<T, Stop>;

impl VimKeys {
    /// 按下一个键。返回要执行的命令，空的表示还在等或者没有这个命令；不归 vim 管的键返回 `None`。
    pub fn press(&mut self, key: &Key, mode: VimMode) -> Option<Vec<Command>> {
        if mode == VimMode::Insert {
            self.pressed.clear();
            return None;
        }
        let Some(ch) = self.char_of(key, mode) else {
            let cancels = self.cancel() && key.code == KeyCode::Esc;
            return cancels.then(Vec::new);
        };
        self.pressed.push(ch);
        let mut parser = Parser {
            keys: self.pressed.iter(),
            visual: matches!(mode, VimMode::Visual(_)),
            last_find: self.last_find,
            is_recording: self.is_recording,
        };
        let commands = match parser.commands() {
            Err(Stop::More) => return Some(Vec::new()),
            Err(Stop::Unknown) => Vec::new(),
            Ok(commands) => commands,
        };
        self.last_find = parser.last_find;
        self.pressed.clear();
        Some(commands)
    }

    /// 放弃按了一半的命令。
    pub fn cancel(&mut self) -> bool {
        !std::mem::take(&mut self.pressed).is_empty()
    }

    pub fn is_waiting(&self) -> bool {
        !self.pressed.is_empty()
    }

    /// 按了一半的键，给状态栏显示。
    pub fn pressed(&self) -> String {
        self.pressed.iter().map(|ch| plain_char(*ch)).collect()
    }

    fn char_of(&self, key: &Key, mode: VimMode) -> Option<char> {
        let is_plain = key.modifiers.is_empty();
        match key.code {
            KeyCode::Char(ch) if is_plain || key.modifiers == KeyModifiers::SHIFT => Some(ch),
            KeyCode::Enter if is_plain => Some('\n'),
            KeyCode::Backspace if is_plain => Some(BACKSPACE),
            KeyCode::Delete if is_plain => Some(DELETE),
            // 选中了几行时，Tab 仍然是缩进。
            KeyCode::Tab if is_plain && mode == VimMode::Normal => Some('\t'),
            code if is_plain && self.is_waiting() => {
                let arrow = ARROWS.iter().find(|(arrow, ..)| *arrow == code);
                arrow.map(|(_, stands_for, _)| *stands_for)
            }
            _ => None,
        }
    }
}

/// 中文输入法开着时打出来的标点，当成同一个键上的英文标点。
fn plain_char(ch: char) -> char {
    match ch {
        '。' => '.',
        '、' => '/',
        '“' | '”' => '"',
        '‘' | '’' => '\'',
        '【' => '[',
        '】' => ']',
        '「' => '{',
        '」' => '}',
        '《' => '<',
        '》' => '>',
        '￥' => '$',
        '…' => '^',
        '—' => '_',
        '·' => '`',
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch),
        '\u{f0000}'..='\u{f0005}' => ARROWS[ch as usize - 0xf0000].2,
        ch => ch,
    }
}

struct Parser<'a> {
    keys: std::slice::Iter<'a, char>,
    /// 有选中的内容：操作直接用在上面。
    visual: bool,
    last_find: Option<Find>,
    is_recording: bool,
}

impl Parser<'_> {
    /// 下一个键，当作命令。
    fn key(&mut self) -> Parsed<char> {
        self.keys.next().map(|ch| plain_char(*ch)).ok_or(Stop::More)
    }

    /// 下一个键，当作打出来的字。
    fn typed(&mut self) -> Parsed<char> {
        let ch = self.keys.next().copied().ok_or(Stop::More)?;
        let is_text = !ch.is_control() || matches!(ch, '\n' | '\t');
        let is_arrow = ('\u{f0000}'..='\u{f0005}').contains(&ch);
        match is_text && !is_arrow {
            true => Ok(ch),
            false => Err(Stop::Unknown),
        }
    }

    /// 次数和它后面那个键。
    fn counted_key(&mut self) -> Parsed<(Option<usize>, char)> {
        let mut count = None;
        loop {
            let key = self.key()?;
            match key.to_digit(10) {
                Some(digit) if digit > 0 || count.is_some() => {
                    let so_far: usize = count.unwrap_or(0);
                    count = Some((so_far * 10 + digit as usize).min(MAX_COUNT));
                }
                _ => return Ok((count, key)),
            }
        }
    }

    fn commands(&mut self) -> Parsed<Vec<Command>> {
        let mut register = UNNAMED;
        let (mut count, mut key) = self.counted_key()?;
        while key == '"' {
            register = self.typed()?;
            let (more, next) = self.counted_key()?;
            count = times(count, more);
            key = next;
        }
        let edit = |operator, target| {
            vec![Command::Edit(Edit {
                operator,
                target,
                count: count.unwrap_or(1),
                register: Some(register),
            })]
        };
        let vim = |command| vec![Command::Vim(command)];
        let by_char = Target::Motion(Motion::char(true));
        let back = Target::Motion(Motion::char(false));
        let to_line_end = Target::Motion(Motion::LineLast);
        let times_once = count.unwrap_or(1);
        let put = |before, after| {
            vim(VimCommand::Put {
                register,
                before,
                count: times_once,
                after,
                by_row: false,
            })
        };
        let insert = |at| {
            vim(VimCommand::Insert {
                at,
                count: times_once,
            })
        };

        if let Some((motion, count)) = self.clone_and_try(|parser| parser.motion(key, count))? {
            if !self.visual {
                return Ok(vec![Command::Move(motion, count)]);
            }
            let mut commands = vec![Command::Select(motion, count)];
            // 找选中的内容时，找到之后就不再选着了。
            if matches!(motion, Motion::WordAtCaret { .. }) {
                commands.push(Command::Vim(VimCommand::Escape));
            }
            return Ok(commands);
        }
        if let Some(operator) = self.clone_and_try(|parser| parser.operator(key))? {
            return match self.visual {
                true => Ok(edit(operator, Target::Selection)),
                false => self.operate(key, operator, count, register),
            };
        }

        if self.visual {
            let rows = Target::SelectedRows;
            let command = match key {
                'x' | DELETE | BACKSPACE => Some(edit(Operator::Delete, Target::Selection)),
                's' => Some(edit(Operator::Change, Target::Selection)),
                'u' => Some(edit(Operator::Lowercase, Target::Selection)),
                'U' => Some(edit(Operator::Uppercase, Target::Selection)),
                '~' => Some(edit(Operator::ToggleCase, Target::Selection)),
                'S' => {
                    let around = self.typed()?;
                    Some(edit(Operator::Surround(around), Target::Selection))
                }
                'X' | 'D' => Some(edit(Operator::Delete, rows)),
                'C' | 'R' => Some(edit(Operator::Change, rows)),
                'Y' => Some(edit(Operator::Yank, rows)),
                'o' | 'O' => Some(vim(VimCommand::SwapEnds)),
                'I' => Some(insert(InsertAt::Caret)),
                'A' => Some(insert(InsertAt::AfterCaret)),
                'i' | 'a' => Some(vim(VimCommand::SelectObject {
                    object: self.object()?,
                    around: key == 'a',
                    count: times_once,
                })),
                _ => None,
            };
            if let Some(command) = command {
                return Ok(command);
            }
        }

        Ok(match key {
            'x' | DELETE => edit(Operator::Delete, by_char),
            'X' => edit(Operator::Delete, back),
            's' => edit(Operator::Change, by_char),
            'S' => edit(Operator::Change, Target::Rows),
            'D' => edit(Operator::Delete, to_line_end),
            'C' => edit(Operator::Change, to_line_end),
            'Y' => edit(Operator::Yank, to_line_end),
            'r' => vim(VimCommand::Replace {
                ch: self.typed()?,
                count: times_once,
            }),
            '~' => vim(VimCommand::ToggleCase { count: times_once }),
            'J' => vim(VimCommand::Join {
                count: times_once,
                spaced: true,
            }),
            'p' => put(false, false),
            'P' => put(true, false),
            'u' => vim(VimCommand::Undo { count: times_once }),
            '.' => vim(VimCommand::Repeat { count }),
            'v' => vim(VimCommand::Visual(VisualKind::Char)),
            'V' => vim(VimCommand::Visual(VisualKind::Line)),
            'i' => insert(InsertAt::Caret),
            'a' => insert(InsertAt::AfterCaret),
            'I' => insert(InsertAt::Indent),
            'A' => insert(InsertAt::LineEnd),
            'o' => insert(InsertAt::RowBelow),
            'O' => insert(InsertAt::RowAbove),
            '/' => vim(VimCommand::StartSearch { forward: true }),
            '?' => vim(VimCommand::StartSearch { forward: false }),
            ':' => vim(VimCommand::CommandLine { rows: count }),
            'K' => vec![Command::LspHover],
            '\t' => vec![Command::JumpForward],
            'q' if self.is_recording => vim(VimCommand::StopRecording),
            'q' => vim(VimCommand::Record(self.typed()?)),
            '@' => vim(VimCommand::Play {
                register: self.typed()?,
                count: times_once,
            }),
            'm' => vim(VimCommand::SetMark(self.typed()?)),
            'g' => match self.key()? {
                'J' => vim(VimCommand::Join {
                    count: times_once,
                    spaced: false,
                }),
                'p' => put(false, true),
                'P' => put(true, true),
                'v' => vim(VimCommand::Reselect),
                'i' => insert(InsertAt::LastInsert),
                'I' => {
                    let mut commands = vec![Command::Move(Motion::LineStart, 1)];
                    commands.extend(insert(InsertAt::Caret));
                    commands
                }
                'd' | 'D' => vec![Command::LspDefinition],
                'r' => vec![Command::LspReferences],
                't' => vec![Command::NextTab],
                'T' => vec![Command::PrevTab],
                _ => return Err(Stop::Unknown),
            },
            'z' => match self.key()? {
                't' | '\n' => vim(VimCommand::Reveal(ScreenPart::Top)),
                'z' | '.' => vim(VimCommand::Reveal(ScreenPart::Middle)),
                'b' | '-' => vim(VimCommand::Reveal(ScreenPart::Bottom)),
                'o' | 'O' => vec![Command::EditorUnfold],
                'c' | 'C' => vec![Command::EditorFold],
                'a' | 'A' => vec![Command::EditorFoldToggle],
                'M' => vim(VimCommand::FoldAll),
                'R' => vim(VimCommand::UnfoldAll),
                _ => return Err(Stop::Unknown),
            },
            ']' => match self.key()? {
                'c' => vec![Command::NextChange],
                'd' => vec![Command::NextProblem],
                _ => return Err(Stop::Unknown),
            },
            '[' => match self.key()? {
                'c' => vec![Command::PrevChange],
                'd' => vec![Command::PrevProblem],
                _ => return Err(Stop::Unknown),
            },
            'Z' => match self.key()? {
                'Z' => vec![Command::SaveAndQuit],
                'Q' => vec![Command::QuitWithoutSaving],
                _ => return Err(Stop::Unknown),
            },
            _ => return Err(Stop::Unknown),
        })
    }

    /// 试着读，读不出来就退回原处。
    fn clone_and_try<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Parsed<Option<T>>,
    ) -> Parsed<Option<T>> {
        let keys = self.keys.clone();
        let read = read(self);
        if matches!(read, Ok(None)) {
            self.keys = keys;
        }
        read
    }

    /// 操作后面的那一段：再按一次是整行，`i` `a` 开头的是对象，其余的是移动。
    fn operate(
        &mut self,
        key: char,
        operator: Operator,
        count: Option<usize>,
        register: char,
    ) -> Parsed<Vec<Command>> {
        let (more, next) = self.counted_key()?;
        let count = times(count, more);
        let edit = |operator, target, count| {
            Ok(vec![Command::Edit(Edit {
                operator,
                target,
                count,
                register: Some(register),
            })])
        };
        let once = count.unwrap_or(1);
        // `ds"` `cs"'` `ysiw"`。
        let surrounds = match (key, next) {
            ('d', 's') => return Ok(vec![Command::Vim(VimCommand::Unsurround(self.typed()?))]),
            ('c', 's') => {
                let (from, to) = (self.typed()?, self.typed()?);
                return Ok(vec![Command::Vim(VimCommand::Resurround { from, to })]);
            }
            ('y', 's') => true,
            _ => false,
        };
        let (count, next) = match surrounds {
            true => {
                let (more, next) = self.counted_key()?;
                (times(count, more), next)
            }
            false => (count, next),
        };
        let doubled = match (key, operator) {
            _ if surrounds => 's',
            ('g', Operator::Comment) => 'c',
            ('g', Operator::Lowercase) => 'u',
            ('g', Operator::Uppercase) => 'U',
            ('g', Operator::ToggleCase) => '~',
            (key, _) => key,
        };
        let (target, count) = if next == doubled || next == '_' {
            (Target::Rows, count.unwrap_or(1))
        } else if matches!(next, 'i' | 'a') {
            let around = next == 'a';
            let object = self.object()?;
            (Target::Object { object, around }, count.unwrap_or(1))
        } else {
            let again = key == 'g' && next == 'g';
            if again && self.keys.clone().next().is_some_and(|ch| *ch == doubled) {
                // `gUgU` 和 `gUU` 一样。
                self.key()?;
                (Target::Rows, once)
            } else {
                let motion = self.motion(next, count)?.ok_or(Stop::Unknown)?;
                (Target::Motion(motion.0), motion.1)
            }
        };
        match surrounds {
            true => edit(Operator::Surround(self.typed()?), target, count),
            false => edit(operator, target, count),
        }
    }

    fn operator(&mut self, key: char) -> Parsed<Option<Operator>> {
        Ok(Some(match key {
            'd' => Operator::Delete,
            'c' => Operator::Change,
            'y' => Operator::Yank,
            '>' => Operator::Indent,
            '<' => Operator::Outdent,
            '=' => Operator::Format,
            'g' => match self.key()? {
                'c' => Operator::Comment,
                'u' => Operator::Lowercase,
                'U' => Operator::Uppercase,
                '~' => Operator::ToggleCase,
                _ => return Ok(None),
            },
            _ => return Ok(None),
        }))
    }

    fn object(&mut self) -> Parsed<Object> {
        Ok(match self.key()? {
            'w' => Object::Word { big: false },
            'W' => Object::Word { big: true },
            'p' => Object::Paragraph,
            quote @ ('"' | '\'' | '`') => Object::Quote(quote),
            '(' | ')' | 'b' => Object::Bracket('('),
            '{' | '}' | 'B' => Object::Bracket('{'),
            '[' | ']' => Object::Bracket('['),
            '<' | '>' => Object::Bracket('<'),
            'f' => Object::Function,
            'c' => Object::Class,
            'a' => Object::Argument,
            _ => return Err(Stop::Unknown),
        })
    }

    /// 移动和它的次数；`key` 不是移动时没有。
    fn motion(&mut self, key: char, count: Option<usize>) -> Parsed<Option<(Motion, usize)>> {
        let once = count.unwrap_or(1);
        let word = |forward, end, big| Motion::Word { forward, end, big };
        let steps = |forward| Motion::Char {
            forward,
            wraps: true,
        };
        let motion = match key {
            'h' => Motion::char(false),
            'l' => Motion::char(true),
            ' ' => steps(true),
            BACKSPACE if !self.visual => steps(false),
            'j' => Motion::Row { forward: true },
            'k' => Motion::Row { forward: false },
            '+' | '\n' => Motion::RowStart { forward: true },
            '-' => Motion::RowStart { forward: false },
            '_' => return Ok(Some((Motion::RowStart { forward: true }, once - 1))),
            'w' => word(true, false, false),
            'W' => word(true, false, true),
            'e' => word(true, true, false),
            'E' => word(true, true, true),
            'b' => word(false, false, false),
            'B' => word(false, false, true),
            '0' => return Ok(Some((Motion::LineStart, 1))),
            '^' => Motion::Indent,
            '$' => Motion::LineLast,
            '|' => Motion::Column,
            'G' => return Ok(Some((Motion::Line(count), 1))),
            '%' => match count {
                Some(count) => return Ok(Some((Motion::Percent(count), 1))),
                None => Motion::Bracket,
            },
            '{' => Motion::Paragraph { forward: false },
            '}' => Motion::Paragraph { forward: true },
            'H' => Motion::Screen(ScreenPart::Top),
            'M' => Motion::Screen(ScreenPart::Middle),
            'L' => Motion::Screen(ScreenPart::Bottom),
            'f' | 't' | 'F' | 'T' => {
                let find = Find {
                    ch: self.typed()?,
                    forward: key.is_ascii_lowercase(),
                    till: key.eq_ignore_ascii_case(&'t'),
                };
                self.last_find = Some(find);
                find.motion(false)
            }
            ';' => self.last_find.ok_or(Stop::Unknown)?.motion(true),
            ',' => {
                let find = self.last_find.ok_or(Stop::Unknown)?;
                let forward = !find.forward;
                Find { forward, ..find }.motion(true)
            }
            '`' | '\'' => {
                let name = match self.key()? {
                    '`' => '\'',
                    name => name,
                };
                let by_line = key == '\'';
                return Ok(Some((Motion::Mark { name, by_line }, 1)));
            }
            'n' => Motion::Search { reversed: false },
            'N' => Motion::Search { reversed: true },
            '*' | '#' => Motion::WordAtCaret {
                forward: key == '*',
                whole: true,
            },
            'g' => match self.key()? {
                'g' => return Ok(Some((Motion::Line(Some(once)), 1))),
                'e' => word(false, true, false),
                'E' => word(false, true, true),
                '_' => Motion::TextLast,
                'j' => Motion::Row { forward: true },
                'k' => Motion::Row { forward: false },
                '0' => return Ok(Some((Motion::LineStart, 1))),
                '^' => Motion::Indent,
                '$' => Motion::LineLast,
                next @ ('*' | '#') => Motion::WordAtCaret {
                    forward: next == '*',
                    whole: false,
                },
                ';' => Motion::Mark {
                    name: '.',
                    by_line: false,
                },
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        Ok(Some((motion, once)))
    }
}

impl Find {
    fn motion(self, again: bool) -> Motion {
        Motion::Find {
            ch: self.ch,
            forward: self.forward,
            till: self.till,
            again,
        }
    }
}

/// `2d3w` 是六个词。
fn times(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a * b).min(MAX_COUNT)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/vim.rs"]
mod tests;
