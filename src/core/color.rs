//! 各层共用的颜色数据；怎么画由 `ui` 决定。

pub type Rgb = (u8, u8, u8);

/// 终端当前的配色；没有回答的项为 `None`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalPalette {
    pub foreground: Option<Rgb>,
    pub background: Option<Rgb>,
    /// 0–7 是常规色，8–15 是对应的亮色。
    pub ansi: [Option<Rgb>; 16],
}

/// 语法高亮的颜色分组。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxColorGroup {
    Comment,
    String,
    Regex,
    Keyword,
    KeywordControl,
    Type,
    Number,
    Function,
    Macro,
    Namespace,
    Variable,
    Constant,
    Attribute,
    Operator,
    Tag,
}

impl SyntaxColorGroup {
    pub const COUNT: usize = Self::Tag as usize + 1;
}
