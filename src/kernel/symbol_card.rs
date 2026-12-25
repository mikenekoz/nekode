//! 悬浮窗里对一个符号的说明：它是什么、用到的类型是什么意思、用在哪里。

use crate::kernel::editor::CodeLine;
use crate::kernel::services::ports::LspPosition;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SymbolCard {
    pub name: String,
    /// 定义在哪个文件里，`signature` 里的类型名也在这里。
    pub path: PathBuf,
    /// 源码里的写法。局部变量、常量和别的库里的东西没有，看服务器的说明。
    pub signature: Vec<CodeLine>,
    /// 定义在哪里，例如 `values.rs:97`。
    pub place: String,
    /// 源码里的注释，服务器没给说明时用。
    pub comment: String,
    /// 函数提到的类型往往有好几种，各写一句话；别的把类型里有什么也列出来。
    pub is_function: bool,
    /// 源码里没写类型，把服务器推断的写在前面。
    pub is_untyped: bool,
}

/// 一种类型是什么意思。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeNote {
    pub name: String,
    pub path: PathBuf,
    /// 一句话的写法，例如 `ValueDigest = [u8; 32]`。
    pub summary: CodeLine,
    pub comment: String,
    /// 有字段或者几种取值的，源码里的写法；一句话就说完了的没有。
    pub members: Vec<CodeLine>,
}

/// 用在哪里。`rows` 里的次数、`in_tests`、`more` 加起来就是 `total`。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Usages {
    pub total: usize,
    pub rows: Vec<UsageRow>,
    pub in_tests: usize,
    /// 没有列出来的。
    pub more: usize,
    /// 服务器还没看完整个工程，实际可能更多。
    pub is_partial: bool,
}

/// 用到的地方多时，同一个函数里的都算在一行里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRow {
    /// 第一次用到的地方。同一个文件里只有行号，别的文件带上文件名。
    pub place: String,
    pub function: String,
    /// 函数的名字写在哪个文件的第几个字符处；不在函数、类型里的没有。
    pub declared: Option<(PathBuf, usize)>,
    pub count: usize,
    pub code: CodeLine,
}

/// 知道了符号是什么之后，还要向服务器问什么。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SymbolQuestions {
    /// 定义在哪个文件的第几行，从 0 数起。
    pub path: PathBuf,
    pub line: u32,
    /// 这个文件里，声明提到的各个类型写在哪里。
    pub type_names: Vec<LspPosition>,
    /// 直接问它的值是什么类型。
    pub value_type: bool,
    pub implementation: bool,
    pub usages: bool,
}
