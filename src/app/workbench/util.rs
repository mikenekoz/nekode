pub(super) fn sidebar_width(available: u16) -> u16 {
    let desired = u32::from(available) * u32::from(super::SIDEBAR_WIDTH_PERCENT) / 100;
    clamp_sidebar_width(available, desired as u16)
}

/// 侧栏不能窄得没法用，也要给编辑区留点地方。
pub(super) fn clamp_sidebar_width(available: u16, desired: u16) -> u16 {
    let min_width = super::SIDEBAR_MIN_WIDTH.min(available);
    let max_width = available.saturating_sub(10).max(min_width);
    desired.clamp(min_width, max_width)
}
