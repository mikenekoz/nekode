//! 只有 vim 模式才有的动作。组合得出来的（`d` 加 `iw`）不在这里，见 [`super::edit`]。

use super::edit::{Object, ScreenPart};

/// 从哪里开始打字。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InsertAt {
    /// `i`：光标所在的字前面；选中内容时在它的开头。
    Caret,
    /// `a`：光标所在的字后面；选中内容时在它的末尾。
    AfterCaret,
    /// `I`。
    Indent,
    /// `A`。
    LineEnd,
    /// `o`。
    RowBelow,
    /// `O`。
    RowAbove,
    /// `gi`：上次停止打字的地方。
    LastInsert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VisualKind {
    Char,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VimMode {
    Normal,
    Insert,
    /// 有选中的内容，不管是怎么选的。
    Visual(VisualKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VimCommand {
    Insert {
        at: InsertAt,
        count: usize,
    },
    /// 回到普通模式。
    Escape,
    /// `v` `V`；已经是这一种就取消。
    Visual(VisualKind),
    /// `gv`。
    Reselect,
    /// 可视模式里的 `o`：光标换到选区的另一头。
    SwapEnds,
    /// 可视模式里的 `iw` `a(`。
    SelectObject {
        object: Object,
        around: bool,
        count: usize,
    },
    /// `p` `P` `gp` `gP`。
    Put {
        register: char,
        before: bool,
        count: usize,
        /// 光标停在贴上的内容后面，而不是它的最后一个字上。
        after: bool,
        /// 不管原来是不是整行，都贴成整行。
        by_row: bool,
    },
    /// `r`。
    Replace {
        ch: char,
        count: usize,
    },
    /// `~`。
    ToggleCase {
        count: usize,
    },
    /// `J` `gJ`；`spaced` 时去掉缩进、补一个空格。
    Join {
        count: usize,
        spaced: bool,
    },
    /// `.`；没有写次数就用原来的。
    Repeat {
        count: Option<usize>,
    },
    /// `u` 和 `Ctrl+R`：一整段打字算一步。
    Undo {
        count: usize,
    },
    Redo {
        count: usize,
    },
    /// `ds(`。
    Unsurround(char),
    /// `cs("`。
    Resurround {
        from: char,
        to: char,
    },
    SetMark(char),
    /// `zt` `zz` `zb`：光标所在的行放到屏幕的哪里。
    Reveal(ScreenPart),
    /// `zM` `zR`。
    FoldAll,
    UnfoldAll,
    /// `/` `?`。
    StartSearch {
        forward: bool,
    },
    /// `:`；`rows` 时先填好从光标起的这么多行。
    CommandLine {
        rows: Option<usize>,
    },
    /// `q` 加寄存器：开始记录按键。
    Record(char),
    StopRecording,
    /// `@`；`@@` 是上次那个。
    Play {
        register: char,
        count: usize,
    },
}

impl VimCommand {
    /// `.` 能不能重复它。
    pub fn is_repeatable(self) -> bool {
        use VimCommand::*;
        matches!(
            self,
            Insert { .. }
                | Put { .. }
                | Replace { .. }
                | ToggleCase { .. }
                | Join { .. }
                | Unsurround(_)
                | Resurround { .. }
        )
    }

    /// 会不会改动正文；打字之前的那一步也算。
    pub fn changes_text(self) -> bool {
        let travels = matches!(
            self,
            Self::Undo { .. } | Self::Redo { .. } | Self::Repeat { .. }
        );
        travels || self.is_repeatable()
    }

    pub fn with_count(self, new: usize) -> Self {
        let mut command = self;
        use VimCommand::*;
        if let Insert { count, .. }
        | Put { count, .. }
        | Replace { count, .. }
        | ToggleCase { count }
        | Join { count, .. } = &mut command
        {
            *count = new;
        }
        command
    }
}
