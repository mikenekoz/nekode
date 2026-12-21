use super::*;
use crate::ui::core::color_support::TerminalColorSupport;

#[test]
fn palette_references_survive_in_every_color_mode() {
    // 引用调色板编号的颜色由终端自己解释，降级时不能换成别的颜色。
    let theme = Theme::default();
    for support in [TerminalColorSupport::Ansi256, TerminalColorSupport::Ansi16] {
        let adapted = adapt_theme(&theme, support);
        assert_eq!(adapted.syntax_colors, theme.syntax_colors);
        assert_eq!(adapted.palette_fg, Color::Reset);
    }
}

#[test]
fn ansi256_rgb_mapping_avoids_theme_dependent_base16_palette() {
    // ANSI 0..15 colors can be customized by terminal themes (notably on macOS Terminal.app),
    // so RGB→ANSI256 mapping should prefer the standardized 16..255 palette for stability.
    assert_eq!(
        map_color_for_support(Color::Rgb(255, 0, 0), TerminalColorSupport::Ansi256),
        Color::Indexed(196)
    );
    assert_eq!(
        map_color_for_support(Color::Rgb(0, 255, 0), TerminalColorSupport::Ansi256),
        Color::Indexed(46)
    );
    assert_eq!(
        map_color_for_support(Color::Rgb(0, 0, 255), TerminalColorSupport::Ansi256),
        Color::Indexed(21)
    );
    assert_eq!(
        map_color_for_support(Color::Rgb(0, 0, 0), TerminalColorSupport::Ansi256),
        Color::Indexed(16)
    );
    assert_eq!(
        map_color_for_support(Color::Rgb(255, 255, 255), TerminalColorSupport::Ansi256),
        Color::Indexed(231)
    );
}
