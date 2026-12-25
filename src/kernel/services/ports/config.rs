use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct EditorConfig {
    pub tab_size: u8,
    pub default_viewport_height: usize,
    pub triple_click_ms: u64,
    pub click_slop: u16,
    pub scroll_lines: usize,
    pub show_line_numbers: bool,
    /// 标签栏下显示文件路径和光标所在的函数。
    pub breadcrumbs: bool,
    /// 滚进很长的函数里时，把它的第一行固定在顶部。
    #[serde(alias = "stickyHeader")]
    pub sticky_header: bool,
    /// 编辑区右侧显示整个文件的缩略图；窗口较窄时自动隐藏。
    pub minimap: bool,
    pub auto_indent: bool,
    /// 用 vim 的按键编辑；原来的 Ctrl、Alt 和方向键照样能用。
    #[serde(alias = "vimMode")]
    pub vim_mode: bool,
    /// 离开插入模式就换成英文输入法，回来再换回去。只有 macOS 本机做得到。
    #[serde(alias = "vimInputMethod")]
    pub vim_input_method: bool,
    /// 行号从光标所在的行往两边数。
    #[serde(alias = "relativeLineNumbers")]
    pub relative_line_numbers: bool,
    #[serde(alias = "showIndentGuides")]
    pub show_indent_guides: bool,
    #[serde(alias = "lspInputTiming")]
    pub lsp_input_timing: LspInputTimingConfig,
    #[serde(alias = "lspHover")]
    pub lsp_hover: LspHoverConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LspInputTimingConfig {
    #[serde(alias = "boundaryChars")]
    pub boundary_chars: String,
    #[serde(alias = "boundaryImmediate")]
    pub boundary_immediate: bool,
    #[serde(alias = "identifierDebounceMs")]
    pub identifier_debounce_ms: LspIdentifierDebounceMs,
    #[serde(alias = "deleteDebounceMs")]
    pub delete_debounce_ms: LspDeleteDebounceMs,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LspIdentifierDebounceMs {
    pub completion: u64,
    pub inlay_hints: u64,
    pub folding_range: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LspDeleteDebounceMs {
    pub completion: u64,
    pub inlay_hints: u64,
    pub folding_range: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LspHoverConfig {
    #[serde(alias = "showDefinitionSource")]
    pub show_definition_source: bool,
    #[serde(alias = "definitionMaxLines")]
    pub definition_max_lines: usize,
    /// 鼠标在一个词上停多久才显示说明。
    #[serde(alias = "delayMs")]
    pub delay_ms: u64,
}

impl Default for LspIdentifierDebounceMs {
    fn default() -> Self {
        Self {
            completion: 240,
            inlay_hints: 420,
            folding_range: 480,
        }
    }
}

impl Default for LspDeleteDebounceMs {
    fn default() -> Self {
        Self {
            completion: 120,
            inlay_hints: 180,
            folding_range: 220,
        }
    }
}

impl Default for LspInputTimingConfig {
    fn default() -> Self {
        Self {
            boundary_chars: " \t\n.,;:()[]{}".to_string(),
            boundary_immediate: true,
            identifier_debounce_ms: LspIdentifierDebounceMs::default(),
            delete_debounce_ms: LspDeleteDebounceMs::default(),
        }
    }
}

impl Default for LspHoverConfig {
    fn default() -> Self {
        Self {
            show_definition_source: true,
            definition_max_lines: 400,
            delay_ms: 1000,
        }
    }
}

impl LspHoverConfig {
    pub fn definition_max_lines_clamped(&self) -> usize {
        self.definition_max_lines.clamp(20, 2000)
    }

    pub fn delay(&self) -> Duration {
        Duration::from_millis(self.delay_ms.clamp(100, 10_000))
    }
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            tab_size: 8,
            default_viewport_height: 20,
            triple_click_ms: 450,
            click_slop: 2,
            scroll_lines: 1,
            show_line_numbers: true,
            breadcrumbs: true,
            sticky_header: true,
            minimap: true,
            auto_indent: true,
            vim_mode: false,
            vim_input_method: true,
            relative_line_numbers: false,
            show_indent_guides: true,
            lsp_input_timing: LspInputTimingConfig::default(),
            lsp_hover: LspHoverConfig::default(),
        }
    }
}

impl EditorConfig {
    pub fn scroll_step(&self) -> usize {
        self.scroll_lines
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/ports/config.rs"]
mod tests;
