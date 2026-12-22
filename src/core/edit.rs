//! 编辑的原语：光标怎么移动、动哪一段、做什么。
//!
//! 常规按键用固定的组合，比如 `Ctrl+Shift+K` 是「删除」加「整行」；vim 自由组合，`diw` 是
//! 「删除」加「一个词」。谁来执行、怎么执行都不在这里。

/// 光标怎么移动。前一半是常规按键的，光标停在两个字之间；后一半是 vim 的，光标停在字上。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    HalfPageUp,
    HalfPageDown,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    FileStart,
    FileEnd,

    /// `h` `l`；`wraps` 时到了行首行尾接着走到别的行，那是退格和空格。
    Char {
        forward: bool,
        wraps: bool,
    },
    /// `j` `k`。
    Row {
        forward: bool,
    },
    /// `+` `-`：几行之后（之前）第一个不是空白的字。
    RowStart {
        forward: bool,
    },
    /// `w` `b` `e` `ge`，`big` 时只按空白分词。
    Word {
        forward: bool,
        end: bool,
        big: bool,
    },
    /// `^`：这一行第一个不是空白的字。
    Indent,
    /// `$`。
    LineLast,
    /// `g_`：最后一个不是空白的字。
    TextLast,
    /// `|`：第几列，从 1 数起。
    Column,
    /// `gg` `G`：第几行，从 1 数起；没有说就是最后一行。
    Line(Option<usize>),
    /// `50%`。
    Percent(usize),
    /// `{` `}`。
    Paragraph {
        forward: bool,
    },
    /// `f` `t` `F` `T`；`again` 是用 `;` 重复，紧挨着的那个要跳过。
    Find {
        ch: char,
        forward: bool,
        till: bool,
        again: bool,
    },
    /// `%`。
    Bracket,
    /// `H` `M` `L`。
    Screen(ScreenPart),
    /// `` `a `` 和 `'a`；后者只管行。
    Mark {
        name: char,
        by_line: bool,
    },
    /// `n` `N`。
    Search {
        reversed: bool,
    },
    /// `*` `#`；`whole` 时整个词都要一样。
    WordAtCaret {
        forward: bool,
        whole: bool,
    },
    /// 已经知道去哪里，字符偏移。
    Offset(usize),
}

impl Motion {
    pub const fn word(forward: bool) -> Self {
        Self::Word {
            forward,
            end: false,
            big: false,
        }
    }

    /// `l` 或 `h`。
    pub const fn char(forward: bool) -> Self {
        Self::Char {
            forward,
            wraps: false,
        }
    }

    /// 是不是常规按键的。
    pub fn is_plain(self) -> bool {
        use Motion::*;
        let turns = matches!(self, PageUp | PageDown | HalfPageUp | HalfPageDown);
        let steps = matches!(self, Left | Right | Up | Down | WordLeft | WordRight);
        turns || steps || matches!(self, LineStart | LineEnd | FileStart | FileEnd)
    }

    /// 换行时想停在原来那一列。
    pub fn is_vertical(self) -> bool {
        use Motion::*;
        let regular = matches!(
            self,
            Up | Down | PageUp | PageDown | HalfPageUp | HalfPageDown
        );
        regular || matches!(self, Row { .. })
    }

    /// 走得远，要记下原来的位置，好用后退键回来。
    pub fn is_jump(self) -> bool {
        use Motion::*;
        matches!(
            self,
            Line(_)
                | Percent(_)
                | Paragraph { .. }
                | Bracket
                | Screen(_)
                | Mark { .. }
                | Search { .. }
                | WordAtCaret { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenPart {
    Top,
    Middle,
    Bottom,
}

/// 一眼就能看出头尾的一段文字。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Object {
    Word {
        big: bool,
    },
    Paragraph,
    Quote(char),
    /// 一对括号，写左边那个。
    Bracket(char),
    Function,
    Class,
    Argument,
}

/// 动哪一段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// 选中的内容。
    Selection,
    /// 选中内容碰到的每一行，不管选没选全。
    SelectedRows,
    /// 光标移动经过的内容。
    Motion(Motion),
    /// `around` 时连同两边的括号、引号或空白。
    Object { object: Object, around: bool },
    /// 从光标所在的行起，数几行，都是整行。
    Rows,
    /// 光标所在的一行和它的换行符。
    Line,
    /// 到行尾；已经在行尾就是换行符。
    RestOfLine,
    /// 退格要删的那一段：前面全是缩进时是一级，否则是一个字。
    Backspace,
    /// 和上次选中的一样大：往下 `rows` 行，最后一行 `cols` 个字。
    Extent { rows: usize, cols: usize },
}

/// 做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operator {
    Delete,
    /// 删掉，接着打字。
    Change,
    Yank,
    Indent,
    Outdent,
    Comment,
    Format,
    Uppercase,
    Lowercase,
    ToggleCase,
    /// 用这个字符代表的括号或引号包起来。
    Surround(char),
}

/// 一次编辑：对 `target` 做 `operator`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Edit {
    pub operator: Operator,
    pub target: Target,
    pub count: usize,
    /// 删掉或复制的内容记到哪个寄存器；常规按键不记。
    pub register: Option<char>,
}

impl Edit {
    /// 常规按键的固定组合。
    pub const fn new(operator: Operator, target: Target) -> Self {
        Self {
            operator,
            target,
            count: 1,
            register: None,
        }
    }
}
