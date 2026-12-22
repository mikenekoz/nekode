use super::*;
use crate::ui::core::color_support::TerminalColorSupport;
use crate::ui::core::theme_adapter::adapt_theme;

fn hex(value: u32) -> Rgb {
    ((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

fn palette(background: u32, foreground: u32, ansi: [u32; 16]) -> TerminalPalette {
    TerminalPalette {
        background: Some(hex(background)),
        foreground: Some(hex(foreground)),
        ansi: ansi.map(|color| Some(hex(color))),
    }
}

/// 几种差别很大的终端主题：暖色深底、纯黑加饱和原色、浅底加浅黄。
fn palettes() -> [(&'static str, TerminalPalette); 4] {
    [
        (
            "gruvbox",
            palette(
                0x32302f,
                0xd5c4a1,
                [
                    0x32302f, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xd5c4a1,
                    0x665c54, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xfbf1c7,
                ],
            ),
        ),
        (
            "xterm",
            palette(
                0x000000,
                0xe5e5e5,
                [
                    0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5,
                    0x7f7f7f, 0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
                ],
            ),
        ),
        (
            "solarized light",
            palette(
                0xfdf6e3,
                0x657b83,
                [
                    0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
                    0x002b36, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
                ],
            ),
        ),
        (
            "pale yellow on white",
            palette(0xffffff, 0x000000, [0xffff99; 16]),
        ),
    ]
}

/// 主题里的颜色最终在这个终端上显示成什么。
fn shown(color: Color, palette: &TerminalPalette) -> Rgb {
    match color {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(index) => palette.ansi[index as usize].unwrap(),
        Color::Reset => palette.foreground.unwrap(),
    }
}

#[test]
fn every_text_color_is_readable_on_every_terminal() {
    for (name, palette) in palettes() {
        let theme = theme_for_terminal(&palette);
        let background = palette.background.unwrap();
        let texts = theme.syntax_colors.iter().chain([
            &theme.palette_fg,
            &theme.palette_muted_fg,
            &theme.header_fg,
            &theme.accent_fg,
            &theme.error_fg,
            &theme.warning_fg,
            &theme.md_heading1_fg,
            &theme.md_code_fg,
            &theme.bracket_match_fg,
        ]);
        for &color in texts {
            let ratio = contrast(shown(color, &palette), background);
            assert!(ratio >= MIN_MUTED_CONTRAST, "{name}: {color:?} {ratio:.2}");
        }
    }
}

#[test]
fn text_stays_readable_on_highlighted_rows() {
    for (name, palette) in palettes() {
        let theme = theme_for_terminal(&palette);
        for background in [
            theme.palette_selected_bg,
            theme.search_match_bg,
            theme.statusbar_bg,
        ] {
            let ratio = contrast(
                shown(theme.palette_fg, &palette),
                shown(background, &palette),
            );
            assert!(ratio >= 2.5, "{name}: {background:?} {ratio:.2}");
        }
    }
}

#[test]
fn readable_palette_colors_are_used_as_they_are() {
    // 直接引用编号，终端中途换主题时这些颜色会立刻跟着变。
    let [(_, gruvbox), ..] = palettes();
    let theme = theme_for_terminal(&gruvbox);
    assert_eq!(
        theme.syntax_fg(SyntaxColorGroup::String),
        Color::Indexed(GREEN)
    );
    assert_eq!(
        theme.syntax_fg(SyntaxColorGroup::Function),
        Color::Indexed(BLUE)
    );
    assert_eq!(theme.palette_fg, Color::Reset);
    assert_eq!(theme.editor_bg, Color::Reset);
}

#[test]
fn unreadable_palette_colors_keep_their_hue() {
    // xterm 的深蓝在黑底上看不清，应该变亮但仍然是蓝。
    let (_, xterm) = palettes()[1];
    let theme = theme_for_terminal(&xterm);
    let Color::Rgb(r, g, b) = theme.syntax_fg(SyntaxColorGroup::Function) else {
        panic!("blue should have been adjusted");
    };
    assert!(b > r && b > g, "({r}, {g}, {b})");
}

#[test]
fn layers_move_away_from_the_background_step_by_step() {
    for (name, palette) in palettes() {
        let theme = theme_for_terminal(&palette);
        let background = palette.background.unwrap();
        let steps: Vec<f64> = [theme.sidebar_bg, theme.popup_bg, theme.statusbar_bg]
            .map(|color| contrast(shown(color, &palette), background))
            .to_vec();
        assert!(steps[0] > 1.0, "{name}: {steps:?}");
        assert!(
            steps[0] < steps[1] && steps[1] < steps[2],
            "{name}: {steps:?}"
        );
        assert!(steps[2] < 1.6, "{name}: 底色不该抢眼 {steps:?}");
        assert!(theme.is_layered());
    }
}

#[test]
fn background_alone_is_enough_for_layers() {
    // 旧版 tmux 只回答前景和背景，不回答调色板。
    let theme = theme_for_terminal(&TerminalPalette {
        background: Some(hex(0x282c34)),
        ..Default::default()
    });
    assert!(theme.is_layered());
    assert_eq!(theme.error_fg, Color::Indexed(RED));
}

#[test]
fn silent_terminal_uses_only_its_own_palette_for_text() {
    let theme = theme_for_terminal(&TerminalPalette::default());
    assert!(!theme.is_layered());
    for color in theme.syntax_colors {
        assert!(matches!(color, Color::Reset | Color::Indexed(0..=15)));
    }
}

#[test]
fn layers_stay_distinct_after_256_color_mapping() {
    for (name, palette) in palettes() {
        let theme = adapt_theme(&theme_for_terminal(&palette), TerminalColorSupport::Ansi256);
        assert_ne!(theme.sidebar_bg, theme.statusbar_bg, "{name}");
        for color in [theme.sidebar_bg, theme.popup_bg, theme.statusbar_bg] {
            // 前 16 格由用户的终端主题决定，不能拿来当灰阶用。
            assert!(matches!(color, Color::Indexed(16..)), "{name}: {color:?}");
        }
    }
}

#[test]
fn shadows_are_darker_than_what_they_fall_on() {
    for (name, palette) in palettes() {
        let background = palette.background.unwrap();
        let Color::Rgb(r, g, b) = theme_for_terminal(&palette).shadow_bg else {
            panic!("{name}: no shadow");
        };
        let is_black = background == (0, 0, 0);
        assert_eq!((r, g, b) == background, is_black, "{name}");
        assert!(r <= background.0 && g <= background.1 && b <= background.2);
    }
    // 不知道背景色时没有阴影。
    let unknown = theme_for_terminal(&TerminalPalette::default());
    assert_eq!(unknown.shadow_bg, Color::Reset);
}
