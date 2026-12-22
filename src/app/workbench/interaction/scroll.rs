//! 滚轮：侧栏和编辑区都一行一行匀速地滚。

use super::super::state::ScrollTarget;
use super::super::Workbench;
use crate::core::event::{MouseEvent, MouseEventKind};
use crate::kernel::Action as KernelAction;
use std::time::Instant;

impl Workbench {
    /// 每个滚轮事件滚几行。
    pub(super) fn wheel_step(&self) -> isize {
        self.store.state().editor.config.scroll_step().max(1) as isize
    }

    /// 上下滚动 `target`，返回画面有没有变。不是上下滚动的事件不管。
    pub(super) fn scroll_by_event(&mut self, target: ScrollTarget, event: &MouseEvent) -> bool {
        match event.kind {
            MouseEventKind::ScrollUp => self.scroll_smoothly(target, -self.wheel_step()),
            MouseEventKind::ScrollDown => self.scroll_smoothly(target, self.wheel_step()),
            _ => false,
        }
    }

    pub(super) fn scroll_smoothly(&mut self, target: ScrollTarget, lines: isize) -> bool {
        self.smooth_scroll.push(target, lines, Instant::now());
        self.advance_scroll()
    }

    /// 滚轮的下一步该在什么时候走；没在滚动时是 `None`。
    pub fn next_scroll_at(&self) -> Option<Instant> {
        self.smooth_scroll.next_step_at()
    }

    /// 到时间了就走一步，返回画面有没有变。
    pub fn advance_scroll(&mut self) -> bool {
        let (target, lines) = self.smooth_scroll.step(Instant::now());
        if lines == 0 {
            return false;
        }
        let moved = match target {
            ScrollTarget::Editor => self.scroll_editor_by(lines),
            ScrollTarget::Explorer => {
                self.dispatch_kernel(KernelAction::ExplorerScroll { delta: lines })
            }
            ScrollTarget::Outline => {
                let height = self.frame_layout.outline_list_area.map_or(0, |area| area.h);
                self.outline.scroll_by(lines, height as usize)
            }
            ScrollTarget::Review => self.review.scroll_by(lines),
        };
        if !moved {
            self.smooth_scroll.stop();
        }
        moved
    }
}
