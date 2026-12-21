//! 诊断严重程度的统一画法：状态栏、列表、编辑区和文件列表用同一套图标与颜色。

use crate::kernel::ProblemSeverity;
use crate::ui::core::style::Color;
use crate::ui::core::theme::Theme;

pub fn severity_icon(severity: ProblemSeverity) -> &'static str {
    match severity {
        ProblemSeverity::Error => "✕",
        ProblemSeverity::Warning => "▲",
        ProblemSeverity::Information | ProblemSeverity::Hint => "·",
    }
}

pub fn severity_color(theme: &Theme, severity: ProblemSeverity) -> Color {
    match severity {
        ProblemSeverity::Error => theme.error_fg,
        ProblemSeverity::Warning => theme.warning_fg,
        ProblemSeverity::Information => theme.info_fg,
        ProblemSeverity::Hint => theme.palette_muted_fg,
    }
}

/// 把多行消息压成一行。去掉“这条规则默认开启”之类的说明，全文可在悬浮窗里看。
pub fn single_line(message: &str) -> String {
    message
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty() && !line.starts_with("`#["))
        .collect::<Vec<_>>()
        .join(" · ")
}
