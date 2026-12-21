//! 主题状态：核心渲染主题 `core`，由终端自己的配色和色彩能力推算。
//! 配色跟随终端，不做用户可定制，因此只持有派生结果。

use crate::core::color::{Rgb, TerminalPalette};
use crate::ui::core::color_support::{TerminalColorSupport, TerminalColors};
use crate::ui::core::style::Color;
use crate::ui::core::terminal_theme::theme_for_terminal;
use crate::ui::core::theme::Theme;
use crate::ui::core::theme_adapter::{adapt_theme, map_color_for_support};

pub(in crate::app::workbench) struct ThemeState {
    pub(in crate::app::workbench) core: Theme,
    /// 画图片时要知道调色板编号实际是什么颜色。
    pub(in crate::app::workbench) palette: TerminalPalette,
    support: TerminalColorSupport,
}

impl ThemeState {
    pub(in crate::app::workbench) fn new(colors: TerminalColors) -> Self {
        // 16 色里没有足够接近的灰阶，不推算底色，全部引用终端的 16 色。
        let theme = match colors.support {
            TerminalColorSupport::Ansi16 => Theme::default(),
            _ => theme_for_terminal(&colors.palette),
        };
        Self {
            core: adapt_theme(&theme, colors.support),
            palette: colors.palette,
            support: colors.support,
        }
    }

    /// 不属于主题的颜色，例如图片里的。
    pub(in crate::app::workbench) fn show_rgb(&self, (r, g, b): Rgb) -> Color {
        map_color_for_support(Color::Rgb(r, g, b), self.support)
    }
}
