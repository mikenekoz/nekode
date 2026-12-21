use crate::kernel::editor::SyntaxColorGroup;
use crate::ui::core::color_support::TerminalPalette;
use crate::ui::core::style::Color;
use crate::ui::core::terminal_theme::theme_for_terminal;

/// Semantic theme: render code reads these fields directly.
#[derive(Debug, Clone)]
pub struct Theme {
    pub focus_border: Color,
    pub separator: Color,
    pub accent_fg: Color,
    pub syntax_colors: [Color; SyntaxColorGroup::COUNT],
    pub error_fg: Color,
    pub warning_fg: Color,
    pub info_fg: Color,
    pub header_fg: Color,
    pub palette_fg: Color,
    pub palette_selected_bg: Color,
    pub palette_selected_fg: Color,
    pub palette_muted_fg: Color,
    pub indent_guide_fg: Color,
    pub editor_bg: Color,
    pub sidebar_bg: Color,
    pub tab_bar_bg: Color,
    pub popup_bg: Color,
    pub statusbar_bg: Color,
    pub md_heading1_fg: Color,
    pub md_heading2_fg: Color,
    pub md_heading3_fg: Color,
    pub md_heading4_fg: Color,
    pub md_heading5_fg: Color,
    pub md_heading6_fg: Color,
    pub md_link_fg: Color,
    pub md_code_fg: Color,
    pub md_code_bg: Color,
    pub md_blockquote_fg: Color,
    pub md_blockquote_bar: Color,
    pub md_hr_fg: Color,
    pub md_marker_fg: Color,
    pub search_match_bg: Color,
    pub search_current_match_bg: Color,
    /// 光标所贴括号与其配对括号的前景色（加粗渲染）。
    pub bracket_match_fg: Color,
}

impl Theme {
    /// 各区域是否有自己的底色；没有时要靠线条和选中色分隔。
    pub fn is_layered(&self) -> bool {
        self.sidebar_bg != self.editor_bg
    }

    /// 浮层预览里目标行的底色。
    pub fn preview_line_bg(&self) -> Color {
        if self.is_layered() {
            self.md_code_bg
        } else {
            self.popup_bg
        }
    }

    pub fn syntax_fg(&self, group: SyntaxColorGroup) -> Color {
        self.syntax_colors[group as usize]
    }
}

impl Default for Theme {
    fn default() -> Self {
        theme_for_terminal(&TerminalPalette::default())
    }
}
