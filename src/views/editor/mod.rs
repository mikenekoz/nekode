//! Editor UI: pure render + hit-test over kernel state.

mod changes;
pub mod coord;
mod diagnostics;
mod hit_test;
mod layout;
mod minimap;
mod preview;
mod render;
mod search_bar_layout;
mod sticky;
mod tab_row;

pub use changes::{change_button_at, change_color, right_aligned, ChangeButton};
pub use hit_test::{
    hit_test_editor_mouse, hit_test_editor_mouse_drag, hit_test_editor_vertical_scrollbar,
    hit_test_search_bar, DragHitResult, EditorVerticalScrollbarHitResult, SearchBarHitResult,
};
pub use layout::{
    compute_editor_pane_layout, vertical_scrollbar_metrics, EditorPaneLayout,
    VerticalScrollbarMetrics,
};
pub use minimap::{
    MinimapInk, MinimapTile, MinimapView, TileSource, COLS as MINIMAP_COLS,
    TILE_ROWS as MINIMAP_TILE_ROWS,
};
pub use render::{
    cursor_position_editor, effective_viewport, paint_editor_pane, EditorPaneRenderOptions,
    TransientRowHighlight,
};
pub use sticky::ScreenLines;
pub use tab_row::{TabRow, TabRowHit, TabSlot};
