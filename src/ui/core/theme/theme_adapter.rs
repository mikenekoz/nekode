use crate::core::color::{Rgb, TerminalPalette};
use crate::ui::core::color_support::TerminalColorSupport;
use crate::ui::core::style::Color;
use crate::ui::core::theme::Theme;

pub fn adapt_theme(theme: &Theme, support: TerminalColorSupport) -> Theme {
    if support == TerminalColorSupport::TrueColor {
        return theme.clone();
    }

    Theme {
        focus_border: map_color_for_support(theme.focus_border, support),
        separator: map_color_for_support(theme.separator, support),
        accent_fg: map_color_for_support(theme.accent_fg, support),
        syntax_colors: theme
            .syntax_colors
            .map(|c| map_color_for_support(c, support)),
        error_fg: map_color_for_support(theme.error_fg, support),
        warning_fg: map_color_for_support(theme.warning_fg, support),
        info_fg: map_color_for_support(theme.info_fg, support),
        added_fg: map_color_for_support(theme.added_fg, support),
        modified_fg: map_color_for_support(theme.modified_fg, support),
        deleted_fg: map_color_for_support(theme.deleted_fg, support),
        added_bg: map_color_for_support(theme.added_bg, support),
        deleted_bg: map_color_for_support(theme.deleted_bg, support),
        added_word_bg: map_color_for_support(theme.added_word_bg, support),
        deleted_word_bg: map_color_for_support(theme.deleted_word_bg, support),
        header_fg: map_color_for_support(theme.header_fg, support),
        palette_fg: map_color_for_support(theme.palette_fg, support),
        palette_selected_bg: map_color_for_support(theme.palette_selected_bg, support),
        palette_selected_fg: map_color_for_support(theme.palette_selected_fg, support),
        palette_muted_fg: map_color_for_support(theme.palette_muted_fg, support),
        indent_guide_fg: map_color_for_support(theme.indent_guide_fg, support),
        editor_bg: map_color_for_support(theme.editor_bg, support),
        sidebar_bg: map_color_for_support(theme.sidebar_bg, support),
        tab_bar_bg: map_color_for_support(theme.tab_bar_bg, support),
        popup_bg: map_color_for_support(theme.popup_bg, support),
        shadow_bg: map_color_for_support(theme.shadow_bg, support),
        statusbar_bg: map_color_for_support(theme.statusbar_bg, support),
        md_heading1_fg: map_color_for_support(theme.md_heading1_fg, support),
        md_heading2_fg: map_color_for_support(theme.md_heading2_fg, support),
        md_heading3_fg: map_color_for_support(theme.md_heading3_fg, support),
        md_heading4_fg: map_color_for_support(theme.md_heading4_fg, support),
        md_heading5_fg: map_color_for_support(theme.md_heading5_fg, support),
        md_heading6_fg: map_color_for_support(theme.md_heading6_fg, support),
        md_link_fg: map_color_for_support(theme.md_link_fg, support),
        md_code_fg: map_color_for_support(theme.md_code_fg, support),
        md_code_bg: map_color_for_support(theme.md_code_bg, support),
        md_blockquote_fg: map_color_for_support(theme.md_blockquote_fg, support),
        md_blockquote_bar: map_color_for_support(theme.md_blockquote_bar, support),
        md_hr_fg: map_color_for_support(theme.md_hr_fg, support),
        md_marker_fg: map_color_for_support(theme.md_marker_fg, support),
        search_match_bg: map_color_for_support(theme.search_match_bg, support),
        search_current_match_bg: map_color_for_support(theme.search_current_match_bg, support),
        bracket_match_fg: map_color_for_support(theme.bracket_match_fg, support),
    }
}

/// 换成终端能显示的最接近的颜色。
pub fn map_color_for_support(color: Color, support: TerminalColorSupport) -> Color {
    match (support, color) {
        (TerminalColorSupport::TrueColor, value) => value,
        (_, Color::Reset) => Color::Reset,
        (TerminalColorSupport::Ansi256, Color::Rgb(r, g, b)) => {
            Color::Indexed(rgb_to_ansi256_index(r, g, b))
        }
        (TerminalColorSupport::Ansi256, Color::Indexed(i)) => Color::Indexed(i),
        (TerminalColorSupport::Ansi16, Color::Rgb(r, g, b)) => {
            Color::Indexed(rgb_to_ansi16_index(r, g, b))
        }
        (TerminalColorSupport::Ansi16, Color::Indexed(i)) if i <= 15 => Color::Indexed(i),
        (TerminalColorSupport::Ansi16, Color::Indexed(i)) => {
            let (r, g, b) = ansi256_index_to_rgb(i);
            Color::Indexed(rgb_to_ansi16_index(r, g, b))
        }
    }
}

/// 颜色在当前终端里实际显示成什么样，用来画图片。默认前景色不知道时按中灰算。
pub fn color_to_rgb(color: Color, palette: &TerminalPalette) -> Rgb {
    const UNKNOWN_FOREGROUND: Rgb = (160, 160, 160);
    match color {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(index) => {
            let known = palette.ansi.get(index as usize).copied().flatten();
            known.unwrap_or_else(|| ansi256_index_to_rgb(index))
        }
        Color::Reset => palette.foreground.unwrap_or(UNKNOWN_FOREGROUND),
    }
}

fn rgb_to_ansi256_index(r: u8, g: u8, b: u8) -> u8 {
    // Note: ANSI 0..15 colors are terminal-theme-dependent. For predictable results across
    // terminals (notably macOS Terminal.app), prefer the standardized 16..255 palette.
    let mut best_index = 16u8;
    let mut best_distance = u32::MAX;

    for index in 16u16..=255u16 {
        let index_u8 = index as u8;
        let (pr, pg, pb) = ansi256_index_to_rgb(index_u8);
        let distance = color_distance_sq(r, g, b, pr, pg, pb);
        if distance < best_distance {
            best_distance = distance;
            best_index = index_u8;
        }
    }

    best_index
}

fn rgb_to_ansi16_index(r: u8, g: u8, b: u8) -> u8 {
    let mut best_index = 0u8;
    let mut best_distance = u32::MAX;

    for (index, (pr, pg, pb)) in ANSI16_RGB.iter().copied().enumerate() {
        let distance = color_distance_sq(r, g, b, pr, pg, pb);
        if distance < best_distance {
            best_distance = distance;
            best_index = index as u8;
        }
    }

    best_index
}

fn ansi256_index_to_rgb(index: u8) -> (u8, u8, u8) {
    if index <= 15 {
        return ANSI16_RGB[index as usize];
    }

    if (16..=231).contains(&index) {
        let level = [0u8, 95, 135, 175, 215, 255];
        let offset = index - 16;
        let r = level[(offset / 36) as usize];
        let g = level[((offset / 6) % 6) as usize];
        let b = level[(offset % 6) as usize];
        return (r, g, b);
    }

    let gray = 8u8.saturating_add((index - 232).saturating_mul(10));
    (gray, gray, gray)
}

fn color_distance_sq(r1: u8, g1: u8, b1: u8, r2: u8, g2: u8, b2: u8) -> u32 {
    let dr = i32::from(r1) - i32::from(r2);
    let dg = i32::from(g1) - i32::from(g2);
    let db = i32::from(b1) - i32::from(b2);
    (dr * dr + dg * dg + db * db) as u32
}

const ANSI16_RGB: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (205, 0, 0),
    (0, 205, 0),
    (205, 205, 0),
    (0, 0, 238),
    (205, 0, 205),
    (0, 205, 205),
    (229, 229, 229),
    (127, 127, 127),
    (255, 0, 0),
    (0, 255, 0),
    (255, 255, 0),
    (92, 92, 255),
    (255, 0, 255),
    (0, 255, 255),
    (255, 255, 255),
];

#[cfg(test)]
#[path = "../../../../tests/unit/ui/core/theme_adapter.rs"]
mod tests;
