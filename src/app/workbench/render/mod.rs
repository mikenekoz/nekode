use super::Workbench;
use crate::kernel::{Action as KernelAction, EditorAction, FocusTarget};
use crate::ui::backend::Backend;
use crate::ui::core::geom::Rect;
use std::time::Duration;
use std::time::Instant;

mod breadcrumbs;
mod command_line;
mod dialogs;
mod editor;
mod layout;
mod outline;
mod overlay;
mod sidebar;
mod start_page;
mod status;

pub(super) use start_page::MAX_RECENT;

pub(super) fn render(workbench: &mut Workbench, backend: &mut dyn Backend, area: Rect) {
    layout::render(workbench, backend, area);
}

impl Workbench {
    /// 把这一帧量出来的尺寸告诉内核。返回状态是否因此变化，变了就要再画一帧。
    pub fn flush_post_render_sync(&mut self) -> bool {
        let mut changed = false;

        if let Some((width, height)) = self.render_cache.editor_size.take_change() {
            let pane = self.active_editor_pane();
            changed |= self.dispatch_kernel(KernelAction::Editor(EditorAction::SetViewportSize {
                pane,
                width: width as usize,
                height: height as usize,
            }));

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
