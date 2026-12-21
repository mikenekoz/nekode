#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalColorSupport {
    TrueColor,
    Ansi256,
    Ansi16,
}

pub type Rgb = (u8, u8, u8);

/// 终端当前的配色；没有回答的项为 `None`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalPalette {
    pub foreground: Option<Rgb>,
    pub background: Option<Rgb>,
    /// 0–7 是常规色，8–15 是对应的亮色。
    pub ansi: [Option<Rgb>; 16],
}

/// 派生主题所需的终端信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalColors {
    pub support: TerminalColorSupport,
    pub palette: TerminalPalette,
}

/// 结合终端自己的回答：`true_color` 为真时至少是真彩色，但不越过用户用
/// `ZCODE_COLOR_SUPPORT` 指定的值。
pub fn resolve_terminal_color_support(true_color: bool) -> TerminalColorSupport {
    if true_color && env_override().is_none() {
        return TerminalColorSupport::TrueColor;
    }
    detect_terminal_color_support()
}

fn env_override() -> Option<TerminalColorSupport> {
    let value = std::env::var("ZCODE_COLOR_SUPPORT").ok()?;
    match value.trim().to_ascii_lowercase().as_str() {
        "truecolor" | "24bit" | "rgb" => Some(TerminalColorSupport::TrueColor),
        "256" | "ansi256" => Some(TerminalColorSupport::Ansi256),
        "16" | "ansi16" | "basic" => Some(TerminalColorSupport::Ansi16),
        _ => None,
    }
}

pub fn detect_terminal_color_support() -> TerminalColorSupport {
    if let Some(support) = env_override() {
        return support;
    }

    let colorterm = std::env::var("COLORTERM")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let term = std::env::var("TERM")
        .unwrap_or_default()
        .to_ascii_lowercase();

    if colorterm.contains("truecolor")
        || colorterm.contains("24bit")
        || colorterm.contains("direct")
        || term.contains("truecolor")
        || term.contains("24bit")
        || term.contains("direct")
    {
        return TerminalColorSupport::TrueColor;
    }

    if term.contains("256color") {
        return TerminalColorSupport::Ansi256;
    }

    TerminalColorSupport::Ansi16
}

#[cfg(test)]
#[path = "../../../../tests/unit/ui/core/color_support.rs"]
mod tests;
