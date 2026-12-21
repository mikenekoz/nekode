use crate::ui::core::geom::{Pos, Rect};

pub(super) fn rect_contains(area: Rect, x: u16, y: u16) -> bool {
    area.contains(Pos::new(x, y))
}

pub(super) fn sidebar_width(available: u16) -> u16 {
    if available == 0 {
        return 0;
    }

    let desired = available
        .saturating_mul(super::SIDEBAR_WIDTH_PERCENT)
        .saturating_div(100);
    clamp_sidebar_width(available, desired)
}

pub(super) fn clamp_sidebar_width(available: u16, desired: u16) -> u16 {
    if available == 0 {
        return 0;
    }

    // Keep some editor space so the UI remains usable even on small terminals.
    let min_width = super::SIDEBAR_MIN_WIDTH.min(available);
    let max_width = available.saturating_sub(10).max(min_width);

    desired.max(min_width).min(max_width)
}
