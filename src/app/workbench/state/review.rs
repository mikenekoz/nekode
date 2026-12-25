//! 审阅改动：哪些文件改过在后台读，读好了排成一长条，记住看到了哪里。

mod selection;

use self::selection::Selecting;
use super::Background;
use crate::core::isolate::isolate;
use crate::core::wakeup::WakeupSender;
use crate::kernel::editor::TabId;
use crate::kernel::notes::Side;
use crate::kernel::services::adapters::{
    text_on_disk, Blob, ChangedFile, CommittedChange, GitRepo, HeadStamp, Snapshot,
};
use crate::kernel::services::ports::FileChange;
use crate::models::Hunk;
use crate::views::{about_commit, review_rows, ReviewDiff, ReviewFile, ReviewFolds, ReviewRow};
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::runtime::Handle;

/// 开着的时候隔多久重新看一遍哪些文件改过。
const REFRESH: Duration = Duration::from_secs(2);
/// 最多看这么多个文件，免得误把依赖目录也读进来。
pub(in crate::app::workbench) const MAX_REVIEWED_FILES: usize = 1000;
/// 同时读几个文件。
const READERS: usize = 8;

/// 内容取自哪里。都没变就不用重新比较。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    head: HeadStamp,
    change: FileChange,
    source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Tab(TabId, u64),
    Disk(Option<(SystemTime, u64)>),
}

#[derive(Debug)]
struct ReadFile {
    /// 历史提交里的不会再变，没有。
    stamp: Option<Stamp>,
    file: ReviewFile,
}

/// 编辑器里打开着的文件，没保存的修改也要看得到。
pub(in crate::app::workbench) struct OpenText {
    pub(in crate::app::workbench) path: PathBuf,
    pub(in crate::app::workbench) tab: TabId,
    pub(in crate::app::workbench) version: u64,
    pub(in crate::app::workbench) text: Rope,
    pub(in crate::app::workbench) is_unsaved: bool,
}

/// 撤回一处改动：内容仍是 `expected` 时，把 `edit` 这段字符换掉。
#[derive(Debug, Clone)]
pub(in crate::app::workbench) struct Revert {
    pub(in crate::app::workbench) path: PathBuf,
    pub(in crate::app::workbench) expected: Rope,
    pub(in crate::app::workbench) edit: (Range<usize>, String),
}

/// 读到的文件，或者给用户看的失败原因。
type ReadFiles = Result<Vec<Arc<ReadFile>>, String>;

pub(in crate::app::workbench) struct ReviewState {
    pub(in crate::app::workbench) is_open: bool,
    /// 看的是历史上的哪次提交；没有就是还没提交的改动。
    snapshot: Option<Arc<Snapshot>>,
    /// 提交说明，一行一项。
    pub(in crate::app::workbench) about: Vec<String>,
    files: Vec<Arc<ReadFile>>,
    /// 至少读完过一遍。
    pub(in crate::app::workbench) is_loaded: bool,
    is_loading: bool,
    /// 打开之后还没有为这些文件启动过语言服务器。
    needs_lsp: bool,
    asked_at: Instant,
    /// 正在读的那一遍已经过时，读完要马上再读。
    is_stale: bool,
    pub(in crate::app::workbench) folds: ReviewFolds,
    pub(in crate::app::workbench) rows: Vec<ReviewRow>,
    pub(in crate::app::workbench) side_by_side: bool,
    width: u16,
    pub(in crate::app::workbench) top: usize,
    /// 屏幕上显示得下几行。
    height: usize,
    /// 向右滚过了几列。
    pub(in crate::app::workbench) skip: u32,
    /// 正在看的是第几个文件的第几处改动。
    pub(in crate::app::workbench) current: Option<(usize, usize)>,
    selecting: Option<Selecting>,
    /// 鼠标按在哪一行的哪一边，还没松开。
    pressed: Option<(usize, Side)>,
    /// 打开时光标在哪个文件的哪一行，读好之后先显示那里。
    came_from: Option<(PathBuf, usize)>,
    /// 等文件读好之后，显示某个文件改动前的第几行。
    pub(in crate::app::workbench) look_for: Option<(PathBuf, usize)>,
    /// 等文件打开之后再撤回。
    pub(in crate::app::workbench) pending_revert: Option<Revert>,
    /// 撤回过的标签页，以及撤回之后有没有替用户保存。
    pub(in crate::app::workbench) reverted: Vec<(TabId, bool)>,
    /// 读不出来的原因。
    pub(in crate::app::workbench) failure: Option<String>,
    /// `None` 表示读的时候崩溃了。
    background: Background<Option<ReadFiles>>,
}

impl ReviewState {
    pub(in crate::app::workbench) fn new(
        snapshot: Option<Arc<Snapshot>>,
        executor: Handle,
        wakeup: Option<WakeupSender>,
    ) -> Self {
        Self {
            is_open: false,
            snapshot,
            about: Vec::new(),
            files: Vec::new(),
            is_loaded: false,
            is_loading: false,
            needs_lsp: false,
            asked_at: Instant::now(),
            is_stale: false,
            folds: ReviewFolds::default(),
            rows: Vec::new(),
            side_by_side: false,
            width: 0,
            top: 0,
            height: 1,
            skip: 0,
            current: None,
            selecting: None,
            pressed: None,
            came_from: None,
            look_for: None,
            pending_revert: None,
            reverted: Vec::new(),
            failure: None,
            background: Background::new(executor, wakeup),
        }
    }

    pub(in crate::app::workbench) fn is_of_commit(&self) -> bool {
        self.snapshot.is_some()
    }

    pub(in crate::app::workbench) fn open(&mut self, came_from: Option<(PathBuf, usize)>) {
        self.is_open = true;
        // 历史提交不会再变，接着看上次看到的地方。
        if self.is_of_commit() && self.is_loaded {
            return;
        }
        self.is_loaded = false;
        self.needs_lsp = true;
        self.failure = None;
        self.is_stale = true;
        self.came_from = came_from;
        self.folds = ReviewFolds::default();
        (self.top, self.skip, self.current) = (0, 0, None);
        self.look_for = None;
        self.clear_selection();
        self.rebuild();
    }

    pub(in crate::app::workbench) fn close(&mut self) {
        self.is_open = false;
        if self.is_of_commit() {
            self.clear_selection();
            return;
        }
        self.files.clear();
        self.rows.clear();
        self.reverted.clear();
        self.look_for = None;
        self.clear_selection();
    }

    /// 内容变了，尽快重新读。
    pub(in crate::app::workbench) fn refresh_soon(&mut self) {
        self.is_stale = true;
    }

    pub(in crate::app::workbench) fn wants_refresh(&self) -> bool {
        let is_due = !self.is_of_commit() && self.asked_at.elapsed() > REFRESH;
        self.is_open && !self.is_loading && (self.is_stale || is_due)
    }

    /// 刚读好的、还没提交的改动涉及哪些文件；每次打开只给一次。
    /// 历史提交的要等代码到齐，不在这里。
    pub(in crate::app::workbench) fn files_to_prepare(&mut self) -> Vec<PathBuf> {
        let is_due = self.is_open && self.is_loaded && !self.is_of_commit();
        if !is_due || !std::mem::take(&mut self.needs_lsp) {
            return Vec::new();
        }
        self.files().map(|file| file.path.clone()).collect()
    }

    /// 看历史提交时读它改过的文件，返回是不是这样。
    pub(in crate::app::workbench) fn read_commit(&mut self) -> bool {
        let Some(snapshot) = self.snapshot.clone() else {
            return false;
        };
        self.is_loading = true;
        self.is_stale = false;
        self.background.detach(move |read| {
            let files = isolate(|| {
                snapshot.download_changes()?;
                Ok(read_commit(&snapshot))
            });
            read.send(files);
        });
        true
    }

    pub(in crate::app::workbench) fn refresh(
        &mut self,
        (repo, head): (GitRepo, HeadStamp),
        workspace: PathBuf,
        open: Vec<OpenText>,
    ) {
        self.is_loading = true;
        self.is_stale = false;
        self.asked_at = Instant::now();
        let known = self.files.clone();
        self.background
            .spawn(move || isolate(|| Ok(read_files(&repo, head, &workspace, open, &known))));
    }

    /// 读好了就换上，返回画面有没有变。
    pub(in crate::app::workbench) fn poll(&mut self) -> bool {
        let Some(files) = self.background.finished().last() else {
            return false;
        };
        self.is_loading = false;
        let files = match files.filter(|_| self.is_open) {
            Some(Ok(files)) => files,
            Some(Err(reason)) => {
                self.failure = Some(reason);
                return true;
            }
            None => return false,
        };
        let is_first = !std::mem::replace(&mut self.is_loaded, true);
        let is_same = files.len() == self.files.len()
            && files
                .iter()
                .zip(&self.files)
                .all(|(a, b)| Arc::ptr_eq(a, b));
        if is_same {
            return is_first;
        }

        let anchor = self.rows.get(self.top).copied();
        let anchor = anchor.and_then(|row| Some((self.path_of(row.file()?), line_of(row))));
        let current = self.current_hunk();
        let current = current.map(|(file, hunk)| (file.path.clone(), hunk.old.start));
        let (kept, pressed) = (self.bookmark(), self.pressed);
        self.selecting = None;
        self.files = files;
        self.rebuild();
        self.pressed = pressed;
        self.restore_selection(kept);

        if is_first {
            self.go_to_origin();
            return true;
        }
        if let Some((path, line)) = anchor {
            self.top = self.row_near(&path, line).unwrap_or(self.top);
        }
        self.current = current.and_then(|(path, old)| self.hunk_near(&path, old));
        self.scroll_by(0);
        true
    }

    fn go_to_origin(&mut self) {
        let origin = self.came_from.take();
        let found = origin.and_then(|(path, line)| {
            let index = self.files.iter().position(|read| read.file.path == path)?;
            let hunks = self.files[index].file.hunks();
            let hunk = hunks.partition_point(|hunk| hunk.new.end <= line);
            (!hunks.is_empty()).then(|| (index, hunk.min(hunks.len() - 1)))
        });
        match found.or_else(|| self.rows.iter().find_map(|row| row.hunk())) {
            Some(hunk) => self.show_hunk(hunk),
            None => drop(self.scroll_by(0)),
        }
    }

    fn rebuild(&mut self) {
        let files = self.files.iter().map(|read| &read.file);
        let files = review_rows(files, &self.folds, self.side_by_side);
        let about = self
            .snapshot
            .as_ref()
            .map(|snapshot| about_commit(&snapshot.commit, self.folds.shows_message, self.width));
        self.about = about.unwrap_or_default();
        let about = (0..self.about.len()).map(ReviewRow::About);
        let gap = (!self.about.is_empty()).then_some(ReviewRow::Blank);
        let rows = about.chain(gap).chain(files).collect();
        let kept = self.bookmark();
        self.rows = rows;
        self.restore_selection(kept);
    }

    /// 画之前告诉它有多大地方。
    pub(in crate::app::workbench) fn set_space(
        &mut self,
        side_by_side: bool,
        width: u16,
        height: usize,
    ) {
        let was_shown = self.top..self.top + self.height;
        self.height = height.max(1);
        // 批注栏占掉了底下几行，正在看的地方别被它挡住。
        if let Some(row) = self.last_row_in_use(was_shown) {
            self.top = self.top.max((row + 1).saturating_sub(self.height));
        }
        // 提交说明要按宽度折行。
        let rewraps = self.width != width && self.folds.shows_message;
        self.width = width;
        if self.side_by_side != side_by_side || rewraps {
            self.side_by_side = side_by_side;
            let anchor = self.rows.get(self.top).copied();
            self.rebuild();
            let row = anchor.and_then(|row| {
                let path = self.path_of(row.file()?);
                self.row_near(&path, line_of(row))
            });
            self.top = row.unwrap_or(0);
        }
        self.top = self.top.min(self.max_top());
    }

    /// 选区移动着的那一头，没有选就是正在看的那处改动的末尾；只看 `shown` 里的。
    fn last_row_in_use(&self, shown: Range<usize>) -> Option<usize> {
        if let Some(selecting) = self.selecting {
            return Some(selecting.head).filter(|row| shown.contains(row));
        }
        let current = self.current?;
        let mut shown = shown.take_while(|row| *row < self.rows.len());
        let first = shown.find(|row| self.rows[*row].hunk() == Some(current))?;
        let rest = shown.take_while(|row| self.rows[*row].hunk() == Some(current));
        // 改动比屏幕还长时，开头要看得见。
        let last = rest.last().unwrap_or(first);
        Some(last.min(first + self.height.saturating_sub(2)))
    }

    pub(in crate::app::workbench) fn files(&self) -> impl Iterator<Item = &ReviewFile> {
        self.files.iter().map(|read| &read.file)
    }

    pub(in crate::app::workbench) fn file(&self, index: usize) -> &ReviewFile {
        &self.files[index].file
    }

    fn path_of(&self, file: usize) -> PathBuf {
        self.files[file].file.path.clone()
    }

    /// 屏幕最上面显示的是第几个文件。
    pub(in crate::app::workbench) fn file_at_top(&self) -> Option<usize> {
        self.rows.get(self.top..)?.iter().find_map(|row| row.file())
    }

    pub(in crate::app::workbench) fn current_hunk(&self) -> Option<(&ReviewFile, &Hunk)> {
        let (file, hunk) = self.current?;
        let file = &self.files.get(file)?.file;
        Some((file, file.hunks().get(hunk)?))
    }

    /// 文件 `path` 里最接近旧的（没有就用新的）第 `line` 行的那一行。
    fn row_near(&self, path: &Path, line: Option<usize>) -> Option<usize> {
        let file = self.files.iter().position(|read| read.file.path == path)?;
        let mut rows = self.rows.iter().enumerate();
        let mut rows = rows.by_ref().filter(|(_, row)| row.file() == Some(file));
        let header = rows.next()?.0;
        let Some(line) = line else {
            return Some(header);
        };
        let near = rows.find(|(_, row)| line_of(**row).is_some_and(|at| at >= line));
        Some(near.map_or(header, |(index, _)| index))
    }

    /// 文件 `path` 里从旧的第 `old` 行往后的第一处改动；后面没有了就是最后一处，
    /// 这个文件也没有了就是下一个文件的第一处。
    fn hunk_near(&self, path: &Path, old: usize) -> Option<(usize, usize)> {
        let file = self.files.partition_point(|read| *read.file.path < *path);
        let hunks = match self.files.get(file) {
            Some(read) if read.file.path == path => read.file.hunks(),
            _ => &[],
        };
        let hunk = hunks.partition_point(|hunk| hunk.old.start < old);
        match hunks.len().checked_sub(1) {
            Some(last) => Some((file, hunk.min(last))),
            None => {
                let mut hunks = self.rows.iter().filter_map(|row| row.hunk());
                let next = hunks.clone().find(|(at, _)| *at >= file);
                next.or_else(|| hunks.next_back())
            }
        }
    }

    fn max_top(&self) -> usize {
        self.rows.len().saturating_sub(self.height)
    }

    /// 滚动，返回画面有没有变。正在看的那处滚出屏幕时，换成屏幕上的第一处。
    pub(in crate::app::workbench) fn scroll_by(&mut self, lines: isize) -> bool {
        let top = self.top.saturating_add_signed(lines).min(self.max_top());
        let moved = std::mem::replace(&mut self.top, top) != top;
        let end = (self.top + self.height).min(self.rows.len());
        // 最上面一行被文件名盖着。
        let visible = &self.rows[(self.top + 1).min(end)..end];
        let mut visible = visible.iter().filter_map(|row| row.hunk());
        if self
            .current
            .is_none_or(|at| !visible.clone().any(|hunk| hunk == at))
        {
            self.current = visible.next().or(self.current);
        }
        moved
    }

    pub(in crate::app::workbench) fn scroll_pages(&mut self, pages: isize) {
        self.scroll_by(pages * (self.height as isize - 2).max(1));
    }

    pub(in crate::app::workbench) fn scroll_sideways(&mut self, columns: isize) {
        self.skip = self.skip.saturating_add_signed(columns as i32);
    }

    /// 看这一处改动，不在屏幕上就滚过去。
    fn show_hunk(&mut self, at: (usize, usize)) {
        self.current = Some(at);
        let first = self.rows.iter().position(|row| row.hunk() == Some(at));
        let Some(first) = first else {
            return;
        };
        let len = self.rows[first..]
            .iter()
            .take_while(|row| row.hunk() == Some(at))
            .count();
        let fits = first > self.top && first + len <= self.top + self.height;
        if !fits {
            // 上面留几行，看得到它前面的代码。
            self.top = first.saturating_sub(self.height / 4).min(self.max_top());
        }
    }

    /// 下一处（`step` 为 1）或上一处（-1）改动，首尾相接。
    pub(in crate::app::workbench) fn step_hunk(&mut self, step: isize) {
        let mut hunks: Vec<_> = self.rows.iter().filter_map(|row| row.hunk()).collect();
        hunks.dedup();
        if hunks.is_empty() {
            return;
        }
        let next = self.current.map_or(0, |at| {
            let index = hunks.partition_point(|hunk| *hunk < at) as isize;
            // 正在看的那处收起来了，往后就是它后面的第一处。
            let is_hidden = hunks.get(index as usize) != Some(&at);
            index + step - isize::from(is_hidden && step > 0)
        });
        self.show_hunk(hunks[next.rem_euclid(hunks.len() as isize) as usize]);
    }

    /// 正在看的那处改动在收起来的文件里就展开它，返回是不是这样。
    pub(in crate::app::workbench) fn unfold_current(&mut self) -> bool {
        let Some(at) = self.current else {
            return false;
        };
        if self.current_hunk().is_none() || self.rows.iter().any(|row| row.hunk() == Some(at)) {
            return false;
        }
        let path = self.path_of(at.0);
        self.folds.closed.remove(&path);
        self.rebuild();
        self.show_hunk(at);
        true
    }

    pub(in crate::app::workbench) fn step_file(&mut self, step: isize) {
        let count = self.files.len() as isize;
        let current = self.current.map(|(file, _)| file).or(self.file_at_top());
        if let Some(current) = current {
            self.show_file((current as isize + step).rem_euclid(count) as usize);
        }
    }

    pub(in crate::app::workbench) fn show_file(&mut self, file: usize) {
        let header = self
            .rows
            .iter()
            .position(|row| *row == ReviewRow::File(file));
        self.top = header.unwrap_or(0).min(self.max_top());
        self.current = (!self.file(file).hunks().is_empty()).then_some((file, 0));
    }

    /// 滚到某个文件改动前的第 `old` 行，收起来的先展开。文件没有改动了就返回 `false`。
    pub(in crate::app::workbench) fn show_old_line(&mut self, path: &Path, old: usize) -> bool {
        let Some(file) = self.files.iter().position(|read| read.file.path == path) else {
            return false;
        };
        if self.folds.closed.remove(path) {
            self.rebuild();
        }
        // 没改过的行，新旧行号差着前面增减的行数。
        let mut hunks = self.file(file).hunks().iter();
        let above = hunks.rfind(|hunk| hunk.old.end <= old);
        let new = above.map_or(old, |hunk| hunk.new.end + (old - hunk.old.end));
        let hidden = self.rows.iter().find_map(|row| match *row {
            ReviewRow::Gap {
                file: at,
                line,
                len,
            } if at == file => (line..line + len).contains(&new).then_some(line),
            _ => None,
        });
        let is_here = |row: &ReviewRow| matches!(*row, ReviewRow::Line { file: at, old: Some(line), .. } if at == file && line == old);
        if let Some(line) = hidden.filter(|_| !self.rows.iter().any(is_here)) {
            self.expand(file, line);
        }
        let header = |row: &ReviewRow| *row == ReviewRow::File(file);
        let row = self.rows.iter().position(is_here);
        let Some(row) = row.or_else(|| self.rows.iter().position(header)) else {
            return false;
        };
        self.top = row.saturating_sub(self.height / 4).min(self.max_top());
        self.current = self.rows[row].hunk();
        self.scroll_by(0);
        true
    }

    /// 收起或展开一个文件。
    pub(in crate::app::workbench) fn toggle_file(&mut self, file: usize) {
        let path = self.path_of(file);
        if !self.folds.closed.remove(&path) {
            self.folds.closed.insert(path);
        }
        self.rebuild();
        if self.file_at_top() != Some(file) {
            let header = self
                .rows
                .iter()
                .position(|row| *row == ReviewRow::File(file));
            let is_visible = |row: &usize| (self.top..self.top + self.height).contains(row);
            self.top = match header {
                Some(row) if !is_visible(&row) => row,
                _ => self.top,
            };
        }
        self.scroll_by(0);
    }

    /// 展开或收起提交说明。展开了就滚到最上面去看它，收起时回到正在看的那处改动。
    pub(in crate::app::workbench) fn toggle_message(&mut self) {
        if !self.is_of_commit() {
            return;
        }
        self.folds.shows_message ^= true;
        self.rebuild();
        self.top = 0;
        if let Some(at) = self.current.filter(|_| !self.folds.shows_message) {
            self.show_hunk(at);
        }
    }

    /// 显示出一段没改过的地方。
    pub(in crate::app::workbench) fn expand(&mut self, file: usize, line: usize) {
        self.folds.expanded.insert((self.path_of(file), line));
        self.rebuild();
    }

    pub(in crate::app::workbench) fn revert_of_current(&self) -> Option<Revert> {
        let (file, hunk) = self.current_hunk()?;
        let diff = file.diff.as_ref()?;
        let ends_with_crlf = diff.new.line(0).to_string().ends_with("\r\n");
        let line_break = if ends_with_crlf { "\r\n" } else { "\n" };
        Some(Revert {
            path: file.path.clone(),
            expected: diff.new.clone(),
            edit: hunk.revert(&diff.old, &diff.new, line_break),
        })
    }
}

/// 用来在内容变了之后找回原处的行号。
fn line_of(row: ReviewRow) -> Option<usize> {
    match row {
        ReviewRow::Line { old, new, .. } => new.or(old),
        ReviewRow::Gap { line, .. } => Some(line),
        ReviewRow::Blank | ReviewRow::About(_) | ReviewRow::File(_) | ReviewRow::Note(_) => None,
    }
}

/// 读出所有改过的文件；和 `known` 里一样的直接用。
fn read_files(
    repo: &GitRepo,
    head: HeadStamp,
    workspace: &Path,
    open: Vec<OpenText>,
    known: &[Arc<ReadFile>],
) -> Vec<Arc<ReadFile>> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let open: FxHashMap<PathBuf, OpenText> = open
        .into_iter()
        .map(|open| (real(&open.path), open))
        .collect();
    let mut changed = repo.changed_files();
    // 改了还没保存的，git 不知道。
    for (path, _) in open.iter().filter(|(_, open)| open.is_unsaved) {
        if path.starts_with(&repo.root) && !changed.iter().any(|file| file.path == *path) {
            changed.push(ChangedFile {
                path: path.clone(),
                change: FileChange::Modified,
                old_path: Some(path.clone()),
                was_executable: false,
                is_link: false,
            });
        }
    }
    changed.sort_by(|a, b| a.path.cmp(&b.path));
    changed.truncate(MAX_REVIEWED_FILES);

    // git 给出的路径不含符号链接，换成工作区里的写法，才认得出是同一个文件。
    let real_workspace = real(workspace);
    let read = |changed: &ChangedFile| {
        let path = match changed.path.strip_prefix(&real_workspace) {
            Ok(inside) => workspace.join(inside),
            Err(_) => changed.path.clone(),
        };
        let open = open.get(&changed.path);
        let source = match open {
            Some(open) => Source::Tab(open.tab, open.version),
            None => {
                let meta = std::fs::symlink_metadata(&changed.path).ok();
                Source::Disk(meta.and_then(|meta| Some((meta.modified().ok()?, meta.len()))))
            }
        };
        let change = changed.change;
        let stamp = Some(Stamp {
            head,
            change,
            source,
        });
        let same = known
            .iter()
            .find(|known| known.file.path == path && known.stamp == stamp);
        if let Some(same) = same {
            return Some(same.clone());
        }

        let old = changed.old_path.as_deref();
        let old = old.map(|old| repo.committed_text(old).map(|text| Rope::from_str(&text)));
        let new = match open {
            Some(open) => Some(Some(open.text.clone())),
            None if change == FileChange::Deleted => None,
            None => Some(text_on_disk(&changed.path).map(|text| Rope::from_str(&text))),
        };
        let diff = match (old, new) {
            _ if changed.is_link => None,
            (Some(None), _) | (_, Some(None)) => None,
            (old, new) => Some(ReviewDiff::new(&path, old.flatten(), new.flatten())),
        };
        let label = |path: &Path| {
            let inside = path.strip_prefix(&repo.root).unwrap_or(path);
            inside.to_string_lossy().into_owned()
        };
        let is_renamed = change == FileChange::Renamed;
        let old_path = changed.old_path.as_deref().filter(|_| is_renamed);
        let file = ReviewFile {
            path,
            label: label(&changed.path),
            old_label: old_path.map(label),
            change,
            was_executable: changed.was_executable,
            is_unsaved: open.is_some_and(|open| open.is_unsaved),
            diff,
        };
        // 编辑器里已经改回去了，只是还没保存或者刚保存。
        let is_back = open.is_some() && change == FileChange::Modified && file.diff.is_some();
        if is_back && file.hunks().is_empty() {
            return None;
        }
        Some(Arc::new(ReadFile { stamp, file }))
    };
    read_each(&changed, read)
}

/// 几个线程分着读，顺序不变。
fn read_each<T: Sync>(
    changed: &[T],
    read: impl Fn(&T) -> Option<Arc<ReadFile>> + Sync,
) -> Vec<Arc<ReadFile>> {
    std::thread::scope(|scope| {
        let share = changed.len().div_ceil(READERS).max(1);
        let read = &read;
        let readers: Vec<_> = changed
            .chunks(share)
            .map(|files| scope.spawn(move || files.iter().filter_map(read).collect::<Vec<_>>()))
            .collect();
        let read = readers.into_iter().filter_map(|reader| reader.join().ok());
        read.flatten().collect()
    })
}

/// 读出这次提交改过的所有文件。
fn read_commit(snapshot: &Snapshot) -> Vec<Arc<ReadFile>> {
    let read = |changed: &CommittedChange| {
        let path = snapshot.root.join(&changed.path);
        let text = |blob: &Blob| {
            let text = snapshot.repo.text_of(blob);
            text.map(|text| Rope::from_str(&text))
        };
        let old = changed.before.as_ref().map(text);
        let new = changed.after.as_ref().map(text);
        let diff = match (old, new) {
            (Some(None), _) | (_, Some(None)) => None,
            (old, new) => Some(ReviewDiff::new(&path, old.flatten(), new.flatten())),
        };
        let label = |path: &PathBuf| path.to_string_lossy().into_owned();
        let file = ReviewFile {
            path,
            label: label(&changed.path),
            old_label: changed.old_path.as_ref().map(label),
            change: changed.change,
            was_executable: changed.before.as_ref().is_some_and(Blob::is_executable),
            is_unsaved: false,
            diff,
        };
        Some(Arc::new(ReadFile { stamp: None, file }))
    };
    let shown = snapshot.changes.len().min(MAX_REVIEWED_FILES);
    read_each(&snapshot.changes[..shown], read)
}
