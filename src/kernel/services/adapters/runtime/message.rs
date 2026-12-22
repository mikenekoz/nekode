use crate::kernel::editor::{ParsedSyntax, ReloadRequest, TabId};
use crate::kernel::services::ports::DirEntryInfo;
use crate::models::Revision;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOp {
    Open,
    Save,
    Create,
    Move,
    Copy,
    Delete,
    Edit,
}

pub enum AppMessage {
    DirLoaded {
        path: PathBuf,
        entries: Vec<DirEntryInfo>,
    },
    DirLoadError {
        path: PathBuf,
        error: String,
    },
    /// 工作区里的所有文件，相对根目录，用 `/` 分隔。
    FilesListed(Vec<String>),
    FileLoaded {
        path: PathBuf,
        content: String,
    },
    FileSaved {
        pane: usize,
        path: PathBuf,
        success: bool,
        /// 写进磁盘的是哪个状态。
        revision: Revision,
    },
    PathCreated {
        path: PathBuf,
        is_dir: bool,
    },
    PathDeleted {
        path: PathBuf,
    },
    PathRenamed {
        from: PathBuf,
        to: PathBuf,
    },
    FileOpFailed {
        op: FileOp,
        path: PathBuf,
        error: io::Error,
    },
    FileReloaded {
        request: ReloadRequest,
        content: String,
    },
    SyntaxParsed {
        tab_id: TabId,
        parsed: ParsedSyntax,
    },
}
