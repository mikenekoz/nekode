use crate::kernel::services::ports::SearchMessage;
use crate::models::{Granularity, OpId};
use std::path::PathBuf;

use super::ReloadRequest;
use super::SyntaxHighlightPatch;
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
    ApplyTextEditToTab {
        pane: usize,
        tab_index: usize,
        start_byte: usize,
        end_byte: usize,
        text: String,
    },
    ReplaceRangeChars {
        pane: usize,
        start_char: usize,
        end_char: usize,
        text: String,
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
    ScrollHorizontal {
        pane: usize,
        delta_columns: isize,
    },
    SearchBarAppend {
        pane: usize,
        ch: char,
    },
    SearchBarBackspace {
        pane: usize,
    },
    SearchBarDeleteForward {
        pane: usize,
    },
    SearchBarCursorLeft {
        pane: usize,
    },
    SearchBarCursorRight {
        pane: usize,
    },
    SearchBarCursorHome {
        pane: usize,
    },
    SearchBarCursorEnd {
        pane: usize,
    },
    SearchBarSwitchField {
        pane: usize,
    },
    SearchBarToggleCaseSensitive {
        pane: usize,
    },
    SearchBarToggleRegex {
        pane: usize,
    },
    SearchBarToggleReplaceMode {
        pane: usize,
    },
    ReplaceCurrent {
        pane: usize,
    },
    ReplaceAll {
        pane: usize,
    },
    SearchStarted {
        pane: usize,
        search_id: u64,
    },
    SearchMessage {
        pane: usize,
        message: SearchMessage,
    },
    Saved {
        pane: usize,
        path: PathBuf,
        success: bool,
        // head：发起写盘那一刻的 HEAD，标识落盘内容；驱动保存后脏标记的重算。
        head: OpId,
    },
    CloseTabAt {
        pane: usize,
        index: usize,
    },
    CloseTabsById {
        pane: usize,
        tab_ids: Vec<u64>,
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
    ApplySyntaxHighlightPatches {
        tab_id: TabId,
        version: u64,
        patches: Vec<SyntaxHighlightPatch>,
    },
    FileExternallyModified {
        path: PathBuf,
    },
    FileExternallyDeleted {
        path: PathBuf,
    },
}
