//! 把滚轮的大步拆成匀速的小步。
//!
//! 终端只能整行地滚。触控板隔几十毫秒才送来一次滚动，每次又可能要滚好几行，照单全收
//! 画面就是跳一下、停一下。这里把要滚的行数摊到下一次滚动到来之前，一行一行地走完。

use std::time::{Duration, Instant};

/// 隔了这么久没有滚动，就算另一次滑动。
const GESTURE_GAP: Duration = Duration::from_millis(150);
/// 一次滑动的第一下还看不出快慢，先按这么久走完。
const FIRST_SPREAD: Duration = Duration::from_millis(60);
/// 本机上两步之间最短的间隔，跟得上 120 Hz 的屏幕。
const LOCAL_FRAME: Duration = Duration::from_millis(8);
/// 隔着网络时少画一些帧，免得画面积压在路上。
const REMOTE_FRAME: Duration = Duration::from_millis(16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::workbench) enum ScrollTarget {
    Editor,
    Explorer,
    Outline,
    Review,
}

pub(in crate::app::workbench) struct SmoothScroll {
    frame: Duration,
    target: ScrollTarget,
    /// 还没走完的行数，负数是往上。
    remaining: isize,
    /// 要在这之前走完。
    arrive_at: Option<Instant>,
    last_step: Option<Instant>,
    last_wheel: Option<Instant>,
}

impl SmoothScroll {
    pub(in crate::app::workbench) fn new(is_remote: bool) -> Self {
        Self {
            frame: if is_remote { REMOTE_FRAME } else { LOCAL_FRAME },
            target: ScrollTarget::Editor,
            remaining: 0,
            arrive_at: None,
            last_step: None,
            last_wheel: None,
        }
    }

    /// 滚轮又要把 `target` 滚 `lines` 行。换了地方或方向反过来时，原来没走完的作废。
    pub(in crate::app::workbench) fn push(
        &mut self,
        target: ScrollTarget,
        lines: isize,
        now: Instant,
    ) {
        let gap = self.last_wheel.replace(now).map(|last| now - last);
        let spread = match gap {
            // 滚轮一格会连着送来几个事件，算作同一下。
            Some(gap) if gap < self.frame / 2 => None,
            Some(gap) if gap < GESTURE_GAP => Some(gap),
            _ => Some(FIRST_SPREAD),
        };
        if let Some(spread) = spread {
            self.arrive_at = Some(now + spread);
        }
        if self.target != target || self.remaining.signum() != lines.signum() {
            self.target = target;
            self.remaining = 0;
        }
        self.remaining += lines;
    }

    pub(in crate::app::workbench) fn stop(&mut self) {
        self.remaining = 0;
    }

    /// 下一步该在什么时候走；都走完了是 `None`。
    pub(in crate::app::workbench) fn next_step_at(&self) -> Option<Instant> {
        if self.remaining == 0 {
            return None;
        }
        let (last, arrive_at) = (self.last_step?, self.arrive_at?);
        let steps = self.remaining.unsigned_abs() as u32 + 1;
        let even = arrive_at.saturating_duration_since(last) / steps;
        Some(last + even.max(self.frame))
    }

    /// 到时间了就走一步，返回这一步滚哪里、滚几行。
    pub(in crate::app::workbench) fn step(&mut self, now: Instant) -> (ScrollTarget, isize) {
        if self.next_step_at().is_some_and(|at| now < at) {
            return (self.target, 0);
        }
        let left = self
            .arrive_at
            .map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
        let frames = left.as_micros().div_ceil(self.frame.as_micros()).max(1);
        let lines = self.remaining.unsigned_abs().div_ceil(frames as usize);
        let lines = lines as isize * self.remaining.signum();
        if lines != 0 {
            self.remaining -= lines;
            self.last_step = Some(now);
        }
        (self.target, lines)
    }
}

/// 触控板很难滑得笔直，竖着滑时会夹带横向的滚动。一次滑动里只认走得远的那个方向。
#[derive(Default)]
pub(in crate::app::workbench) struct ScrollAxis {
    last_wheel: Option<Instant>,
    rows: usize,
    columns: usize,
}

impl ScrollAxis {
    /// 记下一次滚动，返回要不要理会它。
    pub(in crate::app::workbench) fn accepts(&mut self, sideways: bool, now: Instant) -> bool {
        let last = self.last_wheel.replace(now);
        if last.is_none_or(|last| now - last >= GESTURE_GAP) {
            (self.rows, self.columns) = (0, 0);
        }
        if sideways {
            self.columns += 1;
        } else {
            self.rows += 1;
        }
        // 一格的高大约是宽的两倍。
        sideways == (self.columns > self.rows * 2)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/smooth_scroll.rs"]
mod tests;
