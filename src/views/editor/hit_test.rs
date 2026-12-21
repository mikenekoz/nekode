use crate::kernel::editor::SearchBarState;
use crate::ui::core::geom::Pos;

use super::layout::{EditorPaneLayout, VerticalScrollbarMetrics};
use super::search_bar_layout::search_bar_nav_origin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchBarHitResult {
    PrevMatch,
    NextMatch,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorVerticalScrollbarHitResult {
    Thumb { row: u16 },
    Track { row: u16 },
}

pub fn hit_test_search_bar(
    layout: &EditorPaneLayout,
    state: &SearchBarState,
    column: u16,
    row: u16,
) -> Option<SearchBarHitResult> {
    if !state.visible {
        return None;
    }

    let area = layout.search_area?;
    if area.is_empty() || row != area.y {
        return None;
    }
    if column < area.x || column >= area.right() {
        return None;
    }

    let (nav_x, nav_y) = search_bar_nav_origin(area.x, area.y, area.w, state);
    if row != nav_y {
        return None;
    }

    if column == nav_x.saturating_add(1) {
        return Some(SearchBarHitResult::PrevMatch);
    }
    if column == nav_x.saturating_add(3) {
        return Some(SearchBarHitResult::NextMatch);
    }
    if column == nav_x.saturating_add(5) {
        return Some(SearchBarHitResult::Close);
    }

    None
}

pub fn hit_test_editor_mouse(
    layout: &EditorPaneLayout,
    column: u16,
    row: u16,
) -> Option<(u16, u16)> {
    if layout.content_area.is_empty() {
        return None;
    }
    if !layout.content_area.contains(Pos::new(column, row)) {
        return None;
    }
    Some((
        column.saturating_sub(layout.content_area.x),
        row.saturating_sub(layout.content_area.y),
    ))
}

pub fn hit_test_editor_vertical_scrollbar(
    layout: &EditorPaneLayout,
    metrics: &VerticalScrollbarMetrics,
    column: u16,
    row: u16,
) -> Option<EditorVerticalScrollbarHitResult> {
    let area = layout.v_scrollbar_area?;
    let pos = Pos::new(column, row);
    if !area.contains(pos) {
        return None;
    }

    let row = row.saturating_sub(area.y);
    if metrics.thumb_area.contains(pos) {
        Some(EditorVerticalScrollbarHitResult::Thumb { row })
    } else {
        Some(EditorVerticalScrollbarHitResult::Track { row })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragHitResult {
    pub x: u16,
    pub y: u16,
    pub overflow_y: i16,
    pub past_right: bool,
}

pub fn hit_test_editor_mouse_drag(
    layout: &EditorPaneLayout,
    column: u16,
    row: u16,
) -> Option<DragHitResult> {
    let ca = layout.content_area;
    if ca.is_empty() {
        return None;
    }

    let past_right = column >= ca.right();
    let clamped_col = column.clamp(ca.x, ca.right().saturating_sub(1));
    let x = clamped_col.saturating_sub(ca.x);

    let clamped_row = row.clamp(ca.y, ca.bottom().saturating_sub(1));
    let y = clamped_row.saturating_sub(ca.y);

    let overflow_y = if row < ca.y {
        -(ca.y.saturating_sub(row) as i16)
    } else if row >= ca.bottom() {
        row.saturating_sub(ca.bottom().saturating_sub(1)) as i16
    } else {
        0
    };

    Some(DragHitResult {
        x,
        y,
        overflow_y,
        past_right,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/hit_test.rs"]
mod tests;
