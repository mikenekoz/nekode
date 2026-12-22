//! 从终端自己的配色推算整套主题：界面不带自己的颜色，换终端主题就跟着换。
//!
//! 文字类颜色尽量直接引用终端调色板；只有和背景对比不够时才调亮（浅色主题则调暗）。
//! 底色由背景往前景方向掺一点得到，靠明暗分出层次。

use crate::core::color::{Rgb, SyntaxColorGroup, TerminalPalette};
use crate::ui::core::style::Color;
use crate::ui::core::theme::Theme;

const RED: u8 = 1;
const GREEN: u8 = 2;
const YELLOW: u8 = 3;
const BLUE: u8 = 4;
const MAGENTA: u8 = 5;
const CYAN: u8 = 6;
const BRIGHT_BLACK: u8 = 8;
const BRIGHT_WHITE: u8 = 15;

/// 终端没说调色板时，用来给底色着色的常见取值。
const TYPICAL_YELLOW: Rgb = (0xd7, 0xa6, 0x3a);
const TYPICAL_BLUE: Rgb = (0x5f, 0x8f, 0xd0);
const TYPICAL_GREEN: Rgb = (0x5f, 0xa8, 0x4f);
const TYPICAL_RED: Rgb = (0xd0, 0x50, 0x50);

/// 掺入比例，千分比。
const FRAME_MIX: u32 = 55;
const POPUP_MIX: u32 = 90;
const STATUS_MIX: u32 = 115;
const CODE_MIX: u32 = 130;
const GUIDE_MIX: u32 = 170;
const SEPARATOR_MIX: u32 = 260;
const CHANGED_LINE_MIX: u32 = 160;
const CHANGED_WORD_MIX: u32 = 380;
const MUTED_MIX: u32 = 580;
/// 阴影往黑色掺多少。浅色背景上很淡的阴影就看得出来。
const SHADOW_MIX_ON_DARK: u32 = 290;
const SHADOW_MIX_ON_LIGHT: u32 = 130;

const WHITE: Rgb = (255, 255, 255);
const BLACK: Rgb = (0, 0, 0);

/// 彩色文字与弱化文字对背景的最低对比度。
const MIN_TEXT_CONTRAST: f64 = 3.5;
const MIN_MUTED_CONTRAST: f64 = 3.0;

/// 主题用到的全部颜色来源；[`theme_from_roles`] 决定它们各自用在哪里。
struct Roles {
    red: Color,
    green: Color,
    yellow: Color,
    blue: Color,
    magenta: Color,
    cyan: Color,
    orange: Color,
    /// 注释、行号、次要说明。
    muted: Color,
    separator: Color,
    guide: Color,
    frame_bg: Color,
    popup_bg: Color,
    shadow_bg: Color,
    status_bg: Color,
    code_bg: Color,
    selected_bg: Color,
    selected_fg: Color,
    match_bg: Color,
    current_match_bg: Color,
    added_bg: Color,
    deleted_bg: Color,
    added_word_bg: Color,
    deleted_word_bg: Color,
}

impl Default for Theme {
    fn default() -> Self {
        theme_for_terminal(&TerminalPalette::default())
    }
}

pub fn theme_for_terminal(palette: &TerminalPalette) -> Theme {
    theme_from_roles(match palette.background {
        Some(background) => roles_on(background, palette),
        // 不知道背景就没法推算，只用调色板编号，仍然跟随终端。
        None => Roles {
            red: Color::Indexed(RED),
            green: Color::Indexed(GREEN),
            yellow: Color::Indexed(YELLOW),
            blue: Color::Indexed(BLUE),
            magenta: Color::Indexed(MAGENTA),
            cyan: Color::Indexed(CYAN),
            orange: Color::Indexed(YELLOW),
            muted: Color::Indexed(BRIGHT_BLACK),
            separator: Color::Indexed(BRIGHT_BLACK),
            guide: Color::Indexed(BRIGHT_BLACK),
            frame_bg: Color::Reset,
            popup_bg: Color::Reset,
            shadow_bg: Color::Reset,
            status_bg: Color::Reset,
            code_bg: Color::Reset,
            selected_bg: Color::Indexed(BRIGHT_BLACK),
            selected_fg: Color::Indexed(BRIGHT_WHITE),
            match_bg: rgb((0x5a, 0x4a, 0x1e)),
            current_match_bg: rgb((0x80, 0x60, 0x10)),
            added_bg: Color::Reset,
            deleted_bg: Color::Reset,
            added_word_bg: Color::Reset,
            deleted_word_bg: Color::Reset,
        },
    })
}

fn roles_on(background: Rgb, palette: &TerminalPalette) -> Roles {
    let foreground = palette.foreground.unwrap_or(pole(background));
    let known = |index: u8| palette.ansi[index as usize];
    let blend = |weight| rgb(mix(background, foreground, weight));
    let text = |color, min_contrast| rgb(readable(color, background, min_contrast));
    let ansi = |index: u8| match known(index) {
        Some(color) if contrast(color, background) < MIN_TEXT_CONTRAST => {
            text(color, MIN_TEXT_CONTRAST)
        }
        _ => Color::Indexed(index),
    };
    let yellow = known(YELLOW).unwrap_or(TYPICAL_YELLOW);
    let blue = known(BLUE).unwrap_or(TYPICAL_BLUE);
    let green = known(GREEN).unwrap_or(TYPICAL_GREEN);
    let red = known(RED).unwrap_or(TYPICAL_RED);
    let shadow = match pole(background) {
        WHITE => SHADOW_MIX_ON_DARK,
        _ => SHADOW_MIX_ON_LIGHT,
    };
    Roles {
        red: ansi(RED),
        green: ansi(GREEN),
        yellow: ansi(YELLOW),
        blue: ansi(BLUE),
        magenta: ansi(MAGENTA),
        cyan: ansi(CYAN),
        orange: match (known(RED), known(YELLOW)) {
            (Some(red), Some(yellow)) => text(mix(red, yellow, 500), MIN_TEXT_CONTRAST),
            _ => ansi(YELLOW),
        },
        muted: text(mix(background, foreground, MUTED_MIX), MIN_MUTED_CONTRAST),
        separator: blend(SEPARATOR_MIX),
        guide: blend(GUIDE_MIX),
        frame_bg: blend(FRAME_MIX),
        popup_bg: blend(POPUP_MIX),
        shadow_bg: rgb(mix(background, BLACK, shadow)),
        status_bg: blend(STATUS_MIX),
        code_bg: blend(CODE_MIX),
        selected_bg: rgb(mix(mix(background, foreground, CODE_MIX), blue, 220)),
        selected_fg: Color::Reset,
        match_bg: rgb(mix(background, yellow, 220)),
        current_match_bg: rgb(mix(background, yellow, 400)),
        added_bg: rgb(mix(background, green, CHANGED_LINE_MIX)),
        deleted_bg: rgb(mix(background, red, CHANGED_LINE_MIX)),
        added_word_bg: rgb(mix(background, green, CHANGED_WORD_MIX)),
        deleted_word_bg: rgb(mix(background, red, CHANGED_WORD_MIX)),
    }
}

fn theme_from_roles(roles: Roles) -> Theme {
    let foreground = Color::Reset;
    let mut syntax_colors = [foreground; SyntaxColorGroup::COUNT];
    for (group, color) in [
        (SyntaxColorGroup::Comment, roles.muted),
        (SyntaxColorGroup::String, roles.green),
        (SyntaxColorGroup::Regex, roles.red),
        (SyntaxColorGroup::Keyword, roles.magenta),
        (SyntaxColorGroup::KeywordControl, roles.magenta),
        (SyntaxColorGroup::Type, roles.yellow),
        (SyntaxColorGroup::Number, roles.orange),
        (SyntaxColorGroup::Function, roles.blue),
        (SyntaxColorGroup::Macro, roles.cyan),
        (SyntaxColorGroup::Namespace, roles.cyan),
        (SyntaxColorGroup::Constant, roles.orange),
        (SyntaxColorGroup::Attribute, roles.cyan),
        (SyntaxColorGroup::Tag, roles.magenta),
    ] {
        syntax_colors[group as usize] = color;
    }
    Theme {
        focus_border: roles.cyan,
        separator: roles.separator,
        accent_fg: roles.yellow,
        syntax_colors,
        error_fg: roles.red,
        warning_fg: roles.yellow,
        info_fg: roles.blue,
        added_fg: roles.green,
        modified_fg: roles.blue,
        deleted_fg: roles.red,
        added_bg: roles.added_bg,
        deleted_bg: roles.deleted_bg,
        added_word_bg: roles.added_word_bg,
        deleted_word_bg: roles.deleted_word_bg,
        header_fg: roles.cyan,
        palette_fg: foreground,
        palette_selected_bg: roles.selected_bg,
        palette_selected_fg: roles.selected_fg,
        palette_muted_fg: roles.muted,
        indent_guide_fg: roles.guide,
        editor_bg: Color::Reset,
        sidebar_bg: roles.frame_bg,
        tab_bar_bg: roles.frame_bg,
        popup_bg: roles.popup_bg,
        shadow_bg: roles.shadow_bg,
        statusbar_bg: roles.status_bg,
        md_heading1_fg: roles.blue,
        md_heading2_fg: roles.cyan,
        md_heading3_fg: roles.yellow,
        md_heading4_fg: roles.orange,
        md_heading5_fg: roles.magenta,
        md_heading6_fg: roles.green,
        md_link_fg: roles.blue,
        md_code_fg: roles.orange,
        md_code_bg: roles.code_bg,
        md_blockquote_fg: roles.muted,
        md_blockquote_bar: roles.muted,
        md_hr_fg: roles.separator,
        md_marker_fg: roles.muted,
        search_match_bg: roles.match_bg,
        search_current_match_bg: roles.current_match_bg,
        bracket_match_fg: roles.orange,
    }
}

fn rgb((r, g, b): Rgb) -> Color {
    Color::Rgb(r, g, b)
}

/// `from` 与 `to` 按千分比混合，`weight` 是 `to` 的占比。
fn mix(from: Rgb, to: Rgb, weight: u32) -> Rgb {
    let channel = |a: u8, b: u8| {
        ((u32::from(a) * (1000 - weight) + u32::from(b) * weight + 500) / 1000) as u8
    };
    (
        channel(from.0, to.0),
        channel(from.1, to.1),
        channel(from.2, to.2),
    )
}

/// 把 `color` 往远离背景的方向调，直到对比度够为止，尽量保住色相。
fn readable(color: Rgb, background: Rgb, min_contrast: f64) -> Rgb {
    let target = pole(background);
    (0..=10)
        .map(|step| mix(color, target, step * 100))
        .find(|candidate| contrast(*candidate, background) >= min_contrast)
        .unwrap_or(target)
}

/// 与背景反差更大的那一端：纯白或纯黑。
fn pole(background: Rgb) -> Rgb {
    if contrast(WHITE, background) >= contrast(BLACK, background) {
        WHITE
    } else {
        BLACK
    }
}

/// WCAG 对比度，1 到 21。
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn luminance((r, g, b): Rgb) -> f64 {
    let linear = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

#[cfg(test)]
#[path = "../../../../tests/unit/ui/core/terminal_theme.rs"]
mod tests;
