use crate::kernel::editor::{ParsedSyntax, ReloadRequest, TabId};
use crate::kernel::services::adapters::{SavedTab, SeenVersion};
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
    FileLoaded {
        path: PathBuf,
        content: String,
    },
    /// 要打开的文件还没有，从空的开始写。
    FileMissing {
        path: PathBuf,
    },
    /// 给命令行补全路径：`typed` 这个文件夹里有什么。
    FolderListed {
        typed: String,
        entries: Vec<DirEntryInfo>,
    },
    /// 上次开着的标签页和它们的内容。已经读不了的文件不在里面。
    SessionLoaded {
        tabs: Vec<(SavedTab, String)>,
        active: Option<PathBuf>,
        /// 从哪里读出来的。
        storage: PathBuf,
    },
    FileSaved {
        path: PathBuf,
        success: bool,
        /// 写进磁盘的是哪个状态。
        revision: Revision,
        /// 写完时磁盘上的样子。
        left: SeenVersion,
    },
    /// 别的程序改过，没有写进去，要先问。
    SaveRefused {
        path: PathBuf,
    },
    /// 用户新建的文件，接着要打开它。
    FileCreated {
        path: PathBuf,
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
    ReloadFailed {
        request: ReloadRequest,
        error: io::Error,
    },
    SyntaxParsed {
        tab_id: TabId,
        parsed: ParsedSyntax,
    },
}
