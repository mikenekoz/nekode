//! 帧布局契约：最近一帧渲染产出的几何区域。
//!
//! 仅由 render 写入；interaction / mouse / overlay 在其后的 tick 读取它来做命中测试与
//! 坐标映射。这是合法的跨帧单向数据流（immediate-mode 纪律）：输入事件映射到 N-1 帧的
//! 布局——render 与其后输入之间终端不会 resize（resize 会先触发重渲染再处理输入），
//! 因此读到的几何与屏幕一致。除 render 外不得写入。

use crate::core::event::KeyCode;
use crate::core::Command;
use crate::kernel::notes::NoteId;
use crate::ui::core::geom::{Pos, Rect};
use crate::views::{MinimapView, NoteBarLayout};
use std::path::PathBuf;

/// 数字键 1–9 直接打开，所以最多列 9 个。
pub(in crate::app::workbench) const MAX_RECENT: usize = 9;

/// 启动页上一行点下去做什么。
#[derive(Debug, Clone)]
pub(in crate::app::workbench) enum StartAction {
    OpenFile(PathBuf),
    Run(Command),
}

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct FrameLayout {
    pub(in crate::app::workbench) render_area: Option<Rect>,
    pub(in crate::app::workbench) sidebar_area: Option<Rect>,
    pub(in crate::app::workbench) sidebar_container_area: Option<Rect>,
    pub(in crate::app::workbench) outline_list_area: Option<Rect>,
    /// 面包屑里各个符号的位置与对应的大纲项。
    pub(in crate::app::workbench) breadcrumbs: Vec<(Rect, usize)>,
    pub(in crate::app::workbench) overlay_area: Option<Rect>,
    pub(in crate::app::workbench) overlay_list_area: Option<Rect>,
    /// 图片查看器的外框。
    pub(in crate::app::workbench) picture_viewer: Option<Rect>,
    /// 审阅改动时的正文和右边的文件列表，以及列表从第几个文件开始显示。
    pub(in crate::app::workbench) review_body: Option<Rect>,
    pub(in crate::app::workbench) review_list: Option<Rect>,
    pub(in crate::app::workbench) review_list_top: usize,
    /// 浮层预览里的图片，以及画在哪。
    pub(in crate::app::workbench) preview_picture: Option<(PathBuf, Rect)>,
    /// 启动页各行的位置；不在启动页时为空。
    pub(in crate::app::workbench) start_page: Vec<(Rect, StartAction)>,
    /// 对话框的按钮，以及点它等于按哪个键。
    pub(in crate::app::workbench) dialog_buttons: Vec<(Rect, KeyCode)>,
    /// 命令行上方每条候选的位置与序号。
    pub(in crate::app::workbench) command_matches: Vec<(Rect, usize)>,
    /// 审阅里看得见的批注标记，以及是哪条。
    pub(in crate::app::workbench) review_notes: Vec<(Pos, NoteId)>,
    pub(in crate::app::workbench) note_bar: Option<NoteBarLayout>,
    pub(in crate::app::workbench) minimap: Option<MinimapView>,
    pub(in crate::app::workbench) editor_area: Option<Rect>,
}
