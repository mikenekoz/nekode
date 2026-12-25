//! 视图层模块
//!
//! 所有 UI 视图组件：
//! - ExplorerView: 文件浏览器
//! - Editor: 纯渲染/命中测试
//! - doc: 排版好的一行文字，以及怎样画出来
//! - hover: 悬浮窗里的符号说明
//! - markdown: Markdown 所见即所得，建立在 doc 之上
//! - math: 排版 LaTeX 公式
//! - notes: 底部的批注栏
//! - picture: 图片缩放
//! - pixel_art: 把图片变成像素画
//! - review: 审阅没提交的改动，或者某次提交

pub mod doc;
pub mod editor;
pub mod explorer;
pub mod hover;
pub mod markdown;
pub mod math;
mod notes;
mod picture;
mod pixel_art;
mod review;
mod severity;

pub use editor::{
    change_button_at, change_color, compute_editor_pane_layout, cursor_position_editor,
    effective_viewport, hit_test_editor_mouse, hit_test_editor_mouse_drag,
    hit_test_editor_vertical_scrollbar, hit_test_search_bar, paint_editor_pane,
    vertical_scrollbar_metrics, ChangeButton, EditorPaneLayout, EditorPaneRenderOptions,
    EditorVerticalScrollbarHitResult, MinimapInk, MinimapTile, MinimapView, ScreenLines,
    SearchBarHitResult, TabRow, TabRowHit, TileSource, TransientRowHighlight,
    VerticalScrollbarMetrics, MINIMAP_COLS, MINIMAP_TILE_ROWS,
};
pub use explorer::{ExplorerPaintCtx, ExplorerView, RowProblems};
pub use notes::{count_cites, place_label, NoteBarLayout, NoteBarPainter};
pub use picture::{pixel_art, Picture, PictureDrawing, ART_VERSION};
pub use review::{
    about_commit, count_labels, is_side_by_side, paint_counts, review_button_at, review_rows,
    review_side_at, ReviewButton, ReviewDiff, ReviewFile, ReviewFolds, ReviewPainter, ReviewRow,
    ReviewSelection,
};
pub use severity::{severity_color, severity_icon, single_line};
