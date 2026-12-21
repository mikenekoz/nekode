//! 视图层模块
//!
//! 所有 UI 视图组件：
//! - ExplorerView: 文件浏览器
//! - Editor: 纯渲染/命中测试
//! - doc: 文档/帮助渲染
//! - markdown: Markdown 所见即所得的解析与渲染
//! - picture: 图片缩放

pub mod doc;
pub mod editor;
pub mod explorer;
pub mod markdown;
mod picture;
mod severity;

pub use editor::{
    compute_editor_pane_layout, cursor_position_editor, hit_test_editor_mouse,
    hit_test_editor_mouse_drag, hit_test_editor_vertical_scrollbar, hit_test_search_bar,
    paint_editor_pane, vertical_scrollbar_metrics, EditorPaneLayout, EditorPaneRenderOptions,
    EditorVerticalScrollbarHitResult, MinimapInk, MinimapTile, MinimapView, SearchBarHitResult,
    TabRow, TabRowHit, TileSource, TransientRowHighlight, VerticalScrollbarMetrics, MINIMAP_COLS,
    MINIMAP_TILE_ROWS,
};
pub use explorer::{ExplorerPaintCtx, ExplorerView, RowProblems};
pub use picture::{Picture, PictureDrawing};
pub use severity::{severity_color, severity_icon, single_line};
