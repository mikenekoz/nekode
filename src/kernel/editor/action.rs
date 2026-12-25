use crate::core::vim::VimCommand;
use crate::core::Command;
use crate::models::{Granularity, Replacement, Revision, SearchQuery};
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
        path: PathBuf,
        content: String,
    },
    GotoByteOffset {
        byte_offset: usize,
    },
    /// 把当前标签页的光标和滚动位置放回上次的地方。
    RestoreView {
        cursor: (usize, usize),
        top: usize,
    },
    SetActiveTab {
        index: usize,
    },
    SetViewportSize {
        width: usize,
        height: usize,
    },
    InsertText {
        text: String,
    },
    /// 按 vim 的规矩贴上剪贴板里的内容。
    PutText {
        text: String,
        put: VimCommand,
    },
    /// 把几段文字（字符偏移，从前到后排列）换成新的，算一次编辑。
    ReplaceRanges {
        tab_id: TabId,
        edits: Vec<(Range<usize>, String)>,
    },
    /// 把光标放到第 `row` 行再执行，不算作 `.` 要重复的改动。
    OnRow {
        row: usize,
        command: Command,
    },
    /// 把寄存器里的内容当作整行，贴到第 `row` 行下面（或上面）。
    PutRows {
        row: usize,
        register: char,
        before: bool,
    },
    /// 在正文里显示换完的样子，不真的改；没有内容就不再显示，回到原来看的地方。
    Preview {
        edits: Option<Vec<Replacement>>,
    },
    /// `n` 接下来找什么。
    SetSearch {
        query: SearchQuery,
    },
    StopHighlighting,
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
        row: usize,
        col: usize,
        granularity: Granularity,
    },
    AddCursorAt {
        row: usize,
        col: usize,
    },
    ExtendSelection {
        row: usize,
        col: usize,
    },
    EndSelectionGesture,
    Scroll {
        delta_lines: isize,
    },
    /// 让第 `line` 行出现在最上面。
    ScrollTo {
        line: usize,
    },
    /// 上次提交里的内容；没提交过就是 `None`。
    SetCommittedText {
        tab_id: TabId,
        text: Option<Rope>,
    },
    /// 摊开或收起第 `line` 行处的改动。
    ToggleChange {
        line: usize,
    },
    /// 把第 `line` 行处的改动换回上次提交的样子。
    RevertChange {
        line: usize,
    },
    /// 当前标签页各行下面要空出几行。
    SetExtraRows {
        rows: ExtraRows,
    },
    ScrollHorizontal {
        delta_columns: isize,
    },
    /// 在搜索栏里输入或粘贴。
    SearchBarInput {
        text: String,
    },
    Saved {
        path: PathBuf,
        success: bool,
        /// 写进磁盘的是哪个状态。
        revision: Revision,
    },
    CloseTabs {
        tab_ids: Vec<TabId>,
    },
    MoveTab {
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
    /// 别的程序改了文件，却读不出来。
    ReloadFailed {
        request: ReloadRequest,
        is_missing: bool,
    },
    FileExternallyDeleted {
        path: PathBuf,
    },
}

impl EditorAction {
    /// 会改动正文。
    pub fn changes_text(&self) -> bool {
        match self {
            Self::OnRow { command, .. } => command.changes_files(),
            _ => matches!(
                self,
                Self::InsertText { .. }
                    | Self::PutText { .. }
                    | Self::ReplaceRanges { .. }
                    | Self::PutRows { .. }
                    | Self::EndWithNewline { .. }
                    | Self::InsertSnippet { .. }
                    | Self::RevertChange { .. }
            ),
        }
    }
}
