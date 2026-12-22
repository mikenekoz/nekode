//! 查找那一行的布局。画出来、放光标、看点到了哪个按钮，都从这里取位置，免得各算各的。

use crate::core::text_window;
use crate::kernel::editor::{SearchBarField, SearchBarState};
use crate::ui::core::geom::Rect;
use unicode_width::UnicodeWidthStr;

pub(super) const FIND_LABEL: &str = "Find: ";
/// 上一处、下一处、关闭。
pub(super) const NAV_BUTTONS: &str = " \u{25B2} \u{25BC} \u{2715}";

/// 查找那一行的各个部分写什么，从哪一列开始。
pub(super) struct FindRow<'a> {
    /// 搜索词露出来的那一段。
    pub text: &'a str,
    pub text_x: u16,
    /// 光标在哪一列；正在填的是替换内容时没有用。
    pub cursor_x: u16,
    /// 区分大小写、正则这两个开关。
    pub switches: String,
    pub switches_x: u16,
    /// 第几处、共几处，或者哪里写错了。
    pub match_info: String,
    pub match_info_x: u16,
    pub nav_x: u16,
}

impl<'a> FindRow<'a> {
    pub fn new(row: Rect, state: &'a SearchBarState) -> Self {
        let case = if state.query.case_sensitive {
            "[Aa]"
        } else {
            "[aa]"
        };
        let regex = if state.query.is_regex { "[.*]" } else { "[  ]" };
        let switches = format!(" {case}{regex} ");
        let match_info = match_info(state);

        let width = |text: &str| text.width().min(u16::MAX.into()) as u16;
        let others = [FIND_LABEL, &switches, &match_info, NAV_BUTTONS].map(width);
        let taken = others.into_iter().fold(0, u16::saturating_add);
        let pattern = state.query.pattern.as_str();
        let cursor = match state.focused_field {
            SearchBarField::Search => state.cursor_pos.min(pattern.len()),
            SearchBarField::Replace => pattern.len(),
        };
        let (start, end) = text_window::window(pattern, cursor, row.w.saturating_sub(taken).into());
        let text = &pattern[start..end];

        let text_x = row.x.saturating_add(width(FIND_LABEL));
        let before = pattern.get(start..cursor).unwrap_or_default();
        let switches_x = text_x.saturating_add(width(text));
        let match_info_x = switches_x.saturating_add(width(&switches));
        Self {
            text,
            text_x,
            cursor_x: text_x.saturating_add(width(before)).min(switches_x),
            nav_x: match_info_x.saturating_add(width(&match_info)),
            switches,
            switches_x,
            match_info,
            match_info_x,
        }
    }
}

fn match_info(state: &SearchBarState) -> String {
    if let Some(err) = state.last_error.as_deref() {
        err.to_string()
    } else if state.matches.is_empty() {
        if state.query.pattern.is_empty() {
            String::new()
        } else {
            "No results".to_string()
        }
    } else {
        let current = state.current_match_index.map(|i| i + 1).unwrap_or(0);
        format!("{}/{}", current, state.matches.len())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/search_bar_layout.rs"]
mod tests;
