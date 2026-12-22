use crate::models::{Granularity, Revision};
use ropey::Rope;
use std::ops::Range;
use std::path::PathBuf;

use super::viewport::ExtraRows;
use super::ParsedSyntax;
use super::ReloadRequest;
use super::Snippet;
use super::TabId;

#[derive(Debug, Clone)]
pub enum EditorAction {
    OpenFile {
        pane: usize,
        path: PathBuf,
        content: String,
    },
    GotoByteOffset {
        pane: usize,
        byte_offset: usize,
    },
    /// 把当前标签页的光标和滚动位置放回上次的地方。
    RestoreView {
        pane: usize,
        cursor: (usize, usize),
        top: usize,
    },
    SetActiveTab {
        pane: usize,
        index: usize,
    },
    SetViewportSize {
        pane: usize,
        width: usize,
        height: usize,
    },
    InsertText {
        pane: usize,
        text: String,
    },
    /// 把几段文字（字符偏移，从前到后排列）换成新的，算一次编辑。
    ReplaceRanges {
        tab_id: TabId,
        edits: Vec<(Range<usize>, String)>,
    },
    /// 末尾没有换行就补一个。
    EndWithNewline {
        tab_id: TabId,
    },
    /// 把主光标处的 `range` 换成片段，开始填它的占位符。`others` 是一起做的别的改动。
    InsertSnippet {
        tab_id: TabId,
        range: Range<usize>,
        snippet: Snippet,
        others: Vec<(Range<usize>, String)>,
    },
    PlaceCursor {
        pane: usize,
        row: usize,
        col: usize,
        granularity: Granularity,
    },
    AddCursorAt {
        pane: usize,
        row: usize,
        col: usize,
    },
    ExtendSelection {
        pane: usize,
        row: usize,
        col: usize,
    },
    EndSelectionGesture {
        pane: usize,
    },
    Scroll {
        pane: usize,
        delta_lines: isize,
    },
    /// 让第 `line` 行出现在最上面。
    ScrollTo {
        pane: usize,
        line: usize,
    },
    /// 上次提交里的内容；没提交过就是 `None`。
    SetCommittedText {
        tab_id: TabId,
        text: Option<Rope>,
    },
    /// 摊开或收起第 `line` 行处的改动。
    ToggleChange {
        pane: usize,
        line: usize,
    },
    /// 把第 `line` 行处的改动换回上次提交的样子。
    RevertChange {
        pane: usize,
        line: usize,
    },
    /// 当前标签页各行下面要空出几行。
    SetExtraRows {
        pane: usize,
        rows: ExtraRows,
    },
    ScrollHorizontal {
        pane: usize,
        delta_columns: isize,
    },
    /// 在搜索栏里输入或粘贴。
    SearchBarInput {
        pane: usize,
        text: String,
    },
    Saved {
        pane: usize,
        path: PathBuf,
        success: bool,
        /// 写进磁盘的是哪个状态。
        revision: Revision,
    },
    CloseTabs {
        pane: usize,
        tab_ids: Vec<TabId>,
    },
    MoveTab {
        pane: usize,
        tab_id: TabId,
        /// 插入位置，按标签还没移走时的下标算。
        to_index: usize,
    },
    FileReloaded {
        content: String,
        request: ReloadRequest,
    },
    /// 后台解析完成。
    SyntaxParsed {
        tab_id: TabId,
        parsed: ParsedSyntax,
    },
    FileExternallyModified {
        path: PathBuf,
    },
    FileExternallyDeleted {
        path: PathBuf,
    },
}
