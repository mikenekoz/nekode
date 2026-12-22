use super::Workbench;
use crate::kernel::{Action as KernelAction, EditorAction, FocusTarget};
use crate::ui::backend::Backend;
use crate::ui::core::geom::Rect;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Style as UiStyle};
use crate::ui::core::theme::Theme;
use std::time::Duration;
use std::time::Instant;

mod breadcrumbs;
mod command_line;
mod context_menu;
mod cursor_popup;
mod dialogs;
mod editor;
mod layout;
mod markdown;
mod minimap;
mod note_bar;
mod outline;
mod overlay;
mod picture;
mod review;
mod sidebar;
mod start_page;
mod status;

/// 把 `text` 按匹配位置切成几段，匹配上的用 `matched` 样式。
/// `positions` 是字节位置，从 `offset` 处数起，落在 `text` 外面的不管。
fn highlight_matches<'a>(
    text: &'a str,
    offset: usize,
    positions: &[usize],
    base: UiStyle,
    matched: UiStyle,
) -> Vec<(&'a str, UiStyle)> {
    let is_match = |at: usize| positions.binary_search(&(offset + at)).is_ok();
    let mut parts = Vec::new();
    let mut start = 0;
    for (at, _) in text.char_indices().skip(1) {
        if is_match(at) != is_match(start) {
            parts.push((start, at));
            start = at;
        }
    }
    parts.push((start, text.len()));
    let styled = |(start, end)| {
        let style = if is_match(start) { matched } else { base };
        (&text[start..end], style)
    };
    parts.into_iter().map(styled).collect()
}

fn popup_style(theme: &Theme) -> UiStyle {
    UiStyle::default().bg(theme.popup_bg).fg(theme.palette_fg)
}

/// 浮层的底：自己的底色，右边和下边投一道阴影，看起来浮在正文上面。
fn paint_popup(painter: &mut Painter, theme: &Theme, area: Rect) {
    /// 一行的高度约等于两列的宽度。
    const DEPTH: (u16, u16) = (2, 1);
    if theme.shadow_bg != Color::Reset {
        let shadow = UiStyle::default().bg(theme.shadow_bg);
        let right = Rect::new(area.right(), area.y + DEPTH.1, DEPTH.0, area.h);
        let width = area.w.saturating_sub(DEPTH.0);
        let below = Rect::new(area.x + DEPTH.0, area.bottom(), width, DEPTH.1);
        painter.style_rect(right, shadow);
        painter.style_rect(below, shadow);
    }
    painter.fill_rect(area, popup_style(theme));
}

pub(super) fn render(workbench: &mut Workbench, backend: &mut dyn Backend, area: Rect) {
    layout::render(workbench, backend, area);
}

impl Workbench {
    /// 把这一帧量出来的尺寸告诉内核。返回状态是否因此变化，变了就要再画一帧。
    pub fn flush_post_render_sync(&mut self) -> bool {
        let mut changed = false;

        if let Some((width, height)) = self.render_cache.editor_size.take_change() {
            let pane = self.active_editor_pane();
            changed |= self.dispatch_editor(EditorAction::SetViewportSize {
                pane,
                width: width as usize,
                height: height as usize,
            });

            // 可见范围变了，行内提示和折叠要按新范围重新请求。
            if self.store.state().ui.focus == FocusTarget::Editor {
                let debounce = &self
                    .store
                    .state()
                    .editor
                    .config
                    .lsp_input_timing
                    .identifier_debounce_ms;
                let now = Instant::now();
                let inlay_hints = now + Duration::from_millis(debounce.inlay_hints);
                let folding_range = now + Duration::from_millis(debounce.folding_range);
                self.lsp_sync.debounce.inlay_hints = Some(inlay_hints);
                self.lsp_sync.debounce.folding_range = Some(folding_range);
            }
        }

        if let Some(height) = self.render_cache.explorer_height.take_change() {
            let height = height as usize;
            changed |= self.dispatch_kernel(KernelAction::ExplorerSetViewHeight { height });
        }

        if let Some((kind, height)) = self.render_cache.overlay_height.take_change() {
            let height = height as usize;
            changed |= self.dispatch_kernel(KernelAction::ListSetViewHeight { kind, height });
        }

        changed
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/mod.rs"]
mod tests;
