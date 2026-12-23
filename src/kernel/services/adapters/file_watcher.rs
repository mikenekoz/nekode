use crate::kernel::lsp_registry::matters_to_server;
use crate::kernel::services::ports::LspServerKind;
use crate::models::should_ignore;
use notify::event::{CreateKind, ModifyKind, RenameMode};
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

const WATCHER_POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileWatchEvent {
    EditorModified(PathBuf),
    EditorRemoved(PathBuf),
    WorkspaceCreated {
        path: PathBuf,
        is_dir: bool,
    },
    WorkspaceDeleted {
        path: PathBuf,
    },
    WorkspaceRenamed {
        from: PathBuf,
        to: PathBuf,
    },
    WorkspaceDirChanged {
        path: PathBuf,
    },
    /// 工作区里有这些文件变了，打不打开着都算，编辑器自己写的也算。
    OnDisk(Vec<(PathBuf, DiskChange)>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiskChange {
    Created,
    Changed,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FsDelta {
    Created {
        path: PathBuf,
        /// 没有就是还不知道。
        is_dir: Option<bool>,
    },
    Deleted {
        path: PathBuf,
    },
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    Modified {
        path: PathBuf,
        /// 可能不只是内容变了，文件夹里的名字也变了。
        names: bool,
    },
}

/// 用长度和修改时间认出文件有没有变。
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

/// 某个时候磁盘上的样子；没有就是当时还没有这个文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenVersion(Option<FileFingerprint>);

impl SeenVersion {
    pub fn now(path: &Path) -> Self {
        Self(file_fingerprint(path))
    }

    /// 现在写 `path` 会不会盖掉别的程序写的内容。文件没了不算，写回去就是。
    pub fn is_outdated(&self, path: &Path) -> bool {
        file_fingerprint(path).is_some_and(|now| self.0.as_ref() != Some(&now))
    }
}

/// 存盘前磁盘上应该是什么样子，不是就不写。
#[derive(Debug, Clone)]
pub enum Expected {
    /// 什么样子都行，直接盖掉。
    Anything,
    /// 编辑器上次知道的样子。
    Seen(SeenVersion),
    /// 前一次存盘还没写完，应该是它留下的样子。
    LastWrite,
}

#[derive(Default)]
struct DrainBuckets {
    workspace_renamed: FxHashSet<(PathBuf, PathBuf)>,
    workspace_deleted: FxHashSet<PathBuf>,
    workspace_created: FxHashMap<PathBuf, bool>,
    workspace_dirs_changed: FxHashSet<PathBuf>,
    editor_removed: FxHashSet<PathBuf>,
    editor_modified: FxHashSet<PathBuf>,
    /// 有动静的路径，以及是不是新建的。
    touched: FxHashMap<PathBuf, bool>,
}

pub struct FileWatcherService {
    watcher: RecommendedWatcher,
    raw_event_rx: mpsc::Receiver<notify::Event>,
    workspace_root: PathBuf,
    open_files: FxHashSet<PathBuf>,
    open_file_keys: FxHashMap<PathBuf, FxHashSet<PathBuf>>,
    open_file_fingerprints: FxHashMap<PathBuf, FileFingerprint>,
    /// 编辑器自己正在写的文件，以及还有几次没写完。
    own_writes: FxHashMap<PathBuf, usize>,
    /// 工作区外面打开着的文件各在哪个文件夹，只看这一层。
    outside_dirs: FxHashSet<PathBuf>,
    /// 可能漏掉了变化，打开着的文件都要再看一眼。
    missed_some: bool,
}

impl FileWatcherService {
    pub fn new(workspace_root: &Path) -> Result<Self, notify::Error> {
        let workspace_root = workspace_root
            .canonicalize()
            .unwrap_or_else(|_| workspace_root.to_path_buf());
        let (tx, rx) = mpsc::channel();
        let mut watcher = RecommendedWatcher::new(
            move |res: Result<notify::Event, notify::Error>| {
                let Ok(event) = res else { return };
                let _ = tx.send(event);
            },
            Config::default().with_poll_interval(WATCHER_POLL_INTERVAL),
        )?;
        watcher.watch(&workspace_root, RecursiveMode::Recursive)?;
        Ok(Self {
            watcher,
            raw_event_rx: rx,
            workspace_root,
            open_files: FxHashSet::default(),
            open_file_keys: FxHashMap::default(),
            open_file_fingerprints: FxHashMap::default(),
            own_writes: FxHashMap::default(),
            outside_dirs: FxHashSet::default(),
            missed_some: false,
        })
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self, path: &Path) -> bool {
        self.open_files.contains(path)
    }

    pub fn sync_open_files<'a, I>(&mut self, paths: I)
    where
        I: IntoIterator<Item = &'a Path>,
    {
        let mut open_files = FxHashSet::default();
        let mut open_file_keys: FxHashMap<PathBuf, FxHashSet<PathBuf>> = FxHashMap::default();
        let mut open_file_fingerprints: FxHashMap<PathBuf, FileFingerprint> = FxHashMap::default();

        for path in paths {
            let path = path.to_path_buf();
            if !open_files.insert(path.clone()) {
                continue;
            }

            for key in path_identity_keys(path.as_path(), self.workspace_root.as_path()) {
                open_file_keys.entry(key).or_default().insert(path.clone());
            }

            if let Some(existing) = self.open_file_fingerprints.get(&path).cloned() {
                open_file_fingerprints.insert(path.clone(), existing);
            } else if let Some(fingerprint) = file_fingerprint(path.as_path()) {
                open_file_fingerprints.insert(path, fingerprint);
            }
        }

        self.open_files = open_files;
        self.open_file_keys = open_file_keys;
        self.open_file_fingerprints = open_file_fingerprints;
        self.watch_outside_dirs();
    }

    fn watch_outside_dirs(&mut self) {
        let dirs = self.open_files.iter().filter_map(|path| path.parent());
        let is_outside = |dir: &&Path| {
            let real = dir.canonicalize();
            !real.is_ok_and(|real| real.starts_with(&self.workspace_root))
        };
        let dirs = dirs.filter(is_outside).map(Path::to_path_buf);
        let dirs: FxHashSet<PathBuf> = dirs.collect();
        if dirs == self.outside_dirs {
            return;
        }
        for dir in self.outside_dirs.difference(&dirs) {
            let _ = self.watcher.unwatch(dir);
        }
        let mut watched = FxHashSet::default();
        for dir in dirs {
            let is_watched = self.outside_dirs.contains(&dir)
                || self
                    .watcher
                    .watch(&dir, RecursiveMode::NonRecursive)
                    .is_ok();
            if is_watched {
                watched.insert(dir);
            }
        }
        self.outside_dirs = watched;
        // macOS 上换监听的范围要重新开始，这中间的变化收不到。
        self.missed_some = true;
    }

    /// 现在要存 `path`，磁盘上应该是什么样子。要在 `begin_write` 之前问。
    pub fn expected(&self, path: &Path) -> Expected {
        if !self.open_files.contains(path) {
            Expected::Anything
        } else if self.own_writes.contains_key(path) {
            Expected::LastWrite
        } else {
            let seen = self.open_file_fingerprints.get(path).cloned();
            Expected::Seen(SeenVersion(seen))
        }
    }

    /// 编辑器自己要写这个文件了，写完之前它的变化不算外部修改。
    pub fn begin_write(&mut self, path: &Path) {
        *self.own_writes.entry(path.to_path_buf()).or_default() += 1;
    }

    /// 写完了，不管成没成功。`left` 是写完时磁盘上的样子，和现在不一样就是别的程序又写了。
    pub fn finish_write(&mut self, path: &Path, left: SeenVersion) {
        if let Some(left) = self.own_writes.get_mut(path) {
            *left -= 1;
            if *left == 0 {
                self.own_writes.remove(path);
            }
        }
        self.missed_some |= left != SeenVersion::now(path);
        for tab_path in self.match_open_paths(path) {
            match left.0.clone() {
                Some(left) => self.open_file_fingerprints.insert(tab_path, left),
                None => self.open_file_fingerprints.remove(&tab_path),
            };
        }
    }

    pub fn drain_events(&mut self) -> Vec<FileWatchEvent> {
        let _watcher_guard = &self.watcher;

        let mut buckets = DrainBuckets::default();

        while let Ok(event) = self.raw_event_rx.try_recv() {
            if event.need_rescan() {
                self.missed_some = true;
                buckets
                    .workspace_dirs_changed
                    .insert(self.workspace_root.clone());
            }
            for delta in normalize_notify_event(event) {
                self.route_delta(delta, &mut buckets);
            }
        }
        if std::mem::take(&mut self.missed_some) {
            for path in self.open_files.clone() {
                self.check_open_file(path, &mut buckets);
            }
        }

        let mut events = Vec::new();

        let DrainBuckets {
            workspace_renamed,
            workspace_deleted,
            workspace_created,
            workspace_dirs_changed,
            editor_removed,
            editor_modified,
            touched,
        } = buckets;

        let mut renamed = workspace_renamed.into_iter().collect::<Vec<_>>();
        renamed.sort_unstable_by(|(a_from, a_to), (b_from, b_to)| {
            a_from.cmp(b_from).then_with(|| a_to.cmp(b_to))
        });
        for (from, to) in renamed {
            events.push(FileWatchEvent::WorkspaceRenamed { from, to });
        }

        let mut deleted = workspace_deleted.into_iter().collect::<Vec<_>>();
        deleted.sort_unstable();
        for path in deleted {
            events.push(FileWatchEvent::WorkspaceDeleted { path });
        }

        let mut editor_removed_paths = editor_removed.into_iter().collect::<Vec<_>>();
        editor_removed_paths.sort_unstable();
        for path in editor_removed_paths {
            events.push(FileWatchEvent::EditorRemoved(path));
        }

        let mut created = workspace_created.into_iter().collect::<Vec<_>>();
        created.sort_unstable_by(|(a_path, _), (b_path, _)| a_path.cmp(b_path));
        for (path, is_dir) in created {
            events.push(FileWatchEvent::WorkspaceCreated { path, is_dir });
        }

        let mut changed_dirs = workspace_dirs_changed.into_iter().collect::<Vec<_>>();
        changed_dirs.sort_unstable();
        for path in changed_dirs {
            events.push(FileWatchEvent::WorkspaceDirChanged { path });
        }

        let mut editor_modified_paths = editor_modified.into_iter().collect::<Vec<_>>();
        editor_modified_paths.sort_unstable();
        for path in editor_modified_paths {
            events.push(FileWatchEvent::EditorModified(path));
        }

        if !touched.is_empty() {
            let changes = touched.into_iter().map(|(path, is_new)| {
                let change = match path.symlink_metadata() {
                    Err(_) => DiskChange::Deleted,
                    Ok(_) if is_new => DiskChange::Created,
                    Ok(_) => DiskChange::Changed,
                };
                (path, change)
            });
            let mut changes: Vec<_> = changes.collect();
            changes.sort_unstable();
            events.push(FileWatchEvent::OnDisk(changes));
        }

        events
    }

    fn route_delta(&mut self, delta: FsDelta, buckets: &mut DrainBuckets) {
        // macOS 上改名和移走也只说「变了」，要看它还在不在。
        let delta = match delta {
            FsDelta::Modified { path, names: true } if path.symlink_metadata().is_err() => {
                FsDelta::Deleted { path }
            }
            delta => delta,
        };
        self.mark_touched(&delta, buckets);
        match delta {
            FsDelta::Modified { path, names } => {
                let matched_open_paths = self.match_open_paths(path.as_path());
                if matched_open_paths.is_empty() {
                    if names {
                        self.maybe_mark_workspace_dir_changed(
                            path.as_path(),
                            &mut buckets.workspace_dirs_changed,
                        );
                    }
                    return;
                }
                for tab_path in matched_open_paths {
                    self.check_open_file(tab_path, buckets);
                }
            }
            FsDelta::Deleted { path } => {
                self.mark_removed(&path, buckets);
                if let Some(path) = self.to_workspace_path(path.as_path()) {
                    buckets.workspace_deleted.insert(path);
                }
            }
            FsDelta::Created { path, is_dir } => {
                for tab_path in self.match_open_paths(path.as_path()) {
                    self.check_open_file(tab_path, buckets);
                }
                let shown = self.to_workspace_path(path.as_path());
                if let Some(path) = shown.filter(|path| path.exists()) {
                    let is_dir = is_dir.unwrap_or_else(|| path.is_dir());
                    merge_created(&mut buckets.workspace_created, path, is_dir);
                }
            }
            FsDelta::Renamed { from, to } => {
                self.mark_removed(&from, buckets);
                for tab_path in self.match_open_paths(to.as_path()) {
                    let _ = self.refresh_open_file_fingerprint(tab_path.as_path());
                    buckets.editor_modified.insert(tab_path);
                }

                let from_in_workspace = self.to_workspace_path(from.as_path());
                let to_in_workspace = self.to_workspace_path(to.as_path());
                let to_exists = to.exists();

                match (from_in_workspace, to_in_workspace) {
                    (Some(from), Some(to)) => {
                        buckets.workspace_renamed.insert((from, to));
                    }
                    (Some(from), None) => {
                        buckets.workspace_deleted.insert(from);
                    }
                    (None, Some(to)) => {
                        if to_exists {
                            let is_dir = to.is_dir();
                            merge_created(&mut buckets.workspace_created, to, is_dir);
                        }
                    }
                    (None, None) => {}
                }
            }
        }
    }

    fn mark_touched(&self, delta: &FsDelta, buckets: &mut DrainBuckets) {
        let (path, is_new) = match delta {
            FsDelta::Created { path, .. } => (path, true),
            FsDelta::Modified { path, .. } | FsDelta::Deleted { path } => (path, false),
            FsDelta::Renamed { from, to } => {
                let from = self.to_source_path(from);
                buckets.touched.extend(from.map(|path| (path, false)));
                (to, true)
            }
        };
        if let Some(path) = self.to_source_path(path) {
            *buckets.touched.entry(path).or_default() |= is_new;
        }
    }

    /// 语言服务器可能用得到的；编译出来的东西很多，不值得一个个记。
    fn to_source_path(&self, path: &Path) -> Option<PathBuf> {
        let mut servers = LspServerKind::ALL.into_iter();
        let matters = servers.any(|server| matters_to_server(server, path));
        matters.then(|| self.to_workspace_path(path)).flatten()
    }

    /// 打开着的 `path` 和上次知道的不一样，就告诉编辑器。
    fn check_open_file(&mut self, path: PathBuf, buckets: &mut DrainBuckets) {
        if self.own_writes.contains_key(&path) {
            return;
        }
        if path.symlink_metadata().is_err() {
            if self.open_file_fingerprints.remove(&path).is_some() {
                buckets.editor_removed.insert(path);
            }
        } else if self.refresh_open_file_fingerprint(&path) {
            buckets.editor_modified.insert(path);
        }
    }

    /// `path` 没了；是文件夹时，里面打开着的文件也都没了。
    fn mark_removed(&mut self, path: &Path, buckets: &mut DrainBuckets) {
        let raw = raw_absolute_path(path, self.workspace_root.as_path());
        let inside = self.open_file_keys.iter();
        let inside = inside.filter(|(key, _)| key.starts_with(&raw));
        let gone: FxHashSet<PathBuf> = inside.flat_map(|(_, paths)| paths).cloned().collect();
        for tab_path in gone {
            if !self.own_writes.contains_key(&tab_path) {
                self.open_file_fingerprints.remove(&tab_path);
                buckets.editor_removed.insert(tab_path);
            }
        }
    }

    fn maybe_mark_workspace_dir_changed(
        &self,
        path: &Path,
        workspace_dirs_changed: &mut FxHashSet<PathBuf>,
    ) {
        let raw = raw_absolute_path(path, self.workspace_root.as_path());
        if contains_ignored_component(&raw, self.workspace_root.as_path()) {
            return;
        }
        let candidate_dir = match std::fs::metadata(&raw) {
            Ok(meta) if meta.is_dir() => Some(raw.as_path()),
            _ => raw.parent(),
        };

        let Some(dir) = candidate_dir.and_then(|p| self.to_workspace_path(p)) else {
            return;
        };

        workspace_dirs_changed.insert(dir);
    }

    fn refresh_open_file_fingerprint(&mut self, path: &Path) -> bool {
        let new_fingerprint = file_fingerprint(path);
        match new_fingerprint {
            Some(new_fingerprint) => {
                if let Some(previous) = self
                    .open_file_fingerprints
                    .insert(path.to_path_buf(), new_fingerprint.clone())
                {
                    previous != new_fingerprint
                } else {
                    true
                }
            }
            None => self.open_file_fingerprints.remove(path).is_some(),
        }
    }

    fn to_workspace_path(&self, path: &Path) -> Option<PathBuf> {
        let raw = raw_absolute_path(path, self.workspace_root.as_path());
        let workspace = self.workspace_root.as_path();

        let resolved = if raw.starts_with(workspace) {
            Some(raw)
        } else {
            raw.canonicalize()
                .ok()
                .filter(|canonical| canonical.starts_with(workspace))
        }?;

        if contains_ignored_component(resolved.as_path(), workspace) {
            return None;
        }
        Some(resolved)
    }

    fn match_open_paths(&self, path: &Path) -> FxHashSet<PathBuf> {
        let raw = raw_absolute_path(path, self.workspace_root.as_path());
        if let Some(paths) = self.open_file_keys.get(&raw) {
            return paths.clone();
        }
        let mut matched = FxHashSet::default();
        // 往 node_modules 里装东西时一下子来几万个，不值得每个都去问磁盘。
        if contains_ignored_component(&raw, self.workspace_root.as_path()) {
            return matched;
        }
        for key in path_identity_keys(path, self.workspace_root.as_path()) {
            if let Some(paths) = self.open_file_keys.get(&key) {
                matched.extend(paths.iter().cloned());
            }
        }
        matched
    }
}

fn merge_created(target: &mut FxHashMap<PathBuf, bool>, path: PathBuf, is_dir: bool) {
    if let Some(existing) = target.get_mut(&path) {
        *existing |= is_dir;
    } else {
        target.insert(path, is_dir);
    }
}

fn raw_absolute_path(path: &Path, workspace_root: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace_root.join(path)
    }
}

fn path_identity_keys(path: &Path, workspace_root: &Path) -> Vec<PathBuf> {
    let raw = raw_absolute_path(path, workspace_root);
    let mut keys = vec![raw.clone()];
    if let Ok(canonical) = raw.canonicalize() {
        if canonical != raw {
            keys.push(canonical);
        }
    }
    keys
}

fn contains_ignored_component(path: &Path, workspace_root: &Path) -> bool {
    let relative = path.strip_prefix(workspace_root).unwrap_or(path);
    relative.components().any(|component| {
        if let Component::Normal(name) = component {
            should_ignore(&name.to_string_lossy())
        } else {
            false
        }
    })
}

fn file_fingerprint(path: &Path) -> Option<FileFingerprint> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }

    Some(FileFingerprint {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn normalize_notify_event(event: notify::Event) -> Vec<FsDelta> {
    let modified = |path, names| FsDelta::Modified { path, names };
    let deltas = |paths: Vec<PathBuf>, delta: &dyn Fn(PathBuf) -> FsDelta| {
        paths.into_iter().map(delta).collect::<Vec<_>>()
    };
    let paths = event.paths;
    match event.kind {
        EventKind::Create(kind) => {
            let is_dir = match kind {
                CreateKind::Folder => Some(true),
                CreateKind::File => Some(false),
                _ => None,
            };
            deltas(paths, &|path| FsDelta::Created { path, is_dir })
        }
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
            deltas(paths, &|path| FsDelta::Deleted { path })
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
            deltas(paths, &|path| FsDelta::Created { path, is_dir: None })
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if paths.len() >= 2 => {
            vec![FsDelta::Renamed {
                from: paths[0].clone(),
                to: paths[1].clone(),
            }]
        }
        EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_)) => {
            deltas(paths, &|path| modified(path, false))
        }
        EventKind::Modify(_) => deltas(paths, &|path| modified(path, true)),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_service_with_raw_channel(
        workspace_root: &Path,
    ) -> (FileWatcherService, std::sync::mpsc::Sender<notify::Event>) {
        let (tx, rx) = mpsc::channel();
        let watcher = RecommendedWatcher::new(
            |_| {},
            Config::default().with_poll_interval(WATCHER_POLL_INTERVAL),
        )
        .expect("create watcher");
        (
            FileWatcherService {
                watcher,
                raw_event_rx: rx,
                workspace_root: workspace_root.to_path_buf(),
                open_files: FxHashSet::default(),
                open_file_keys: FxHashMap::default(),
                open_file_fingerprints: FxHashMap::default(),
                own_writes: FxHashMap::default(),
                outside_dirs: FxHashSet::default(),
                missed_some: false,
            },
            tx,
        )
    }

    #[test]
    fn modify_name_events_are_normalized_as_modified() {
        let path = PathBuf::from("/tmp/nekode-file-watcher-name-modified.rs");
        let event = notify::Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
            paths: vec![path.clone()],
            attrs: Default::default(),
        };

        let deltas = normalize_notify_event(event);
        assert_eq!(deltas, vec![FsDelta::Modified { path, names: true }]);
    }

    #[test]
    fn atomic_save_rename_like_event_routes_to_editor_modified_target() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let workspace_root = dir.path().to_path_buf();
        let target_path = workspace_root.join("a.rs");
        std::fs::write(&target_path, "fn main() {}\n").expect("write target");
        let tmp_path = workspace_root.join(".a.rs.tmp");
        std::fs::write(&tmp_path, "fn main() { println!(\"x\"); }\n").expect("write tmp");

        let (mut service, tx) = create_service_with_raw_channel(workspace_root.as_path());
        service.sync_open_files([target_path.as_path()]);

        tx.send(notify::Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            paths: vec![tmp_path.clone(), target_path.clone()],
            attrs: Default::default(),
        })
        .expect("send event");

        let events = service.drain_events();
        assert!(
            events.contains(&FileWatchEvent::EditorModified(target_path)),
            "atomic-save rename target should trigger editor modified"
        );
        assert!(
            events.contains(&FileWatchEvent::WorkspaceRenamed {
                from: tmp_path,
                to: workspace_root.join("a.rs"),
            }),
            "rename event should be routed for workspace tree"
        );
    }

    #[test]
    fn rename_from_to_incomplete_info_should_degrade_to_delete_and_create() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let workspace_root = dir.path().to_path_buf();
        let from = workspace_root.join("old.rs");
        let to = workspace_root.join("new.rs");
        std::fs::write(&from, "old").expect("write old");
        std::fs::write(&to, "new").expect("write new");

        let (mut service, tx) = create_service_with_raw_channel(workspace_root.as_path());

        tx.send(notify::Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            paths: vec![from.clone()],
            attrs: Default::default(),
        })
        .expect("send from");
        tx.send(notify::Event {
            kind: EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            paths: vec![to.clone()],
            attrs: Default::default(),
        })
        .expect("send to");

        let events = service.drain_events();
        assert!(events.contains(&FileWatchEvent::WorkspaceDeleted { path: from }));
        assert!(events.contains(&FileWatchEvent::WorkspaceCreated {
            path: to,
            is_dir: false,
        }));
    }

    #[test]
    fn raw_and_canonical_keys_should_both_match_open_file_identity() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let workspace_root = dir.path().to_path_buf();
        let real_path = workspace_root.join("real.rs");
        std::fs::write(&real_path, "fn main() {}\n").expect("write real");
        let alias_path = workspace_root.join("real_alias.rs");
        std::os::unix::fs::symlink(&real_path, &alias_path).expect("create symlink");

        let canonical = real_path.canonicalize().expect("canonicalize");
        let (mut service, tx) = create_service_with_raw_channel(workspace_root.as_path());
        service.sync_open_files([alias_path.as_path()]);
        std::fs::write(&real_path, "fn main() { println!(\"changed\"); }\n").expect("rewrite real");

        tx.send(notify::Event {
            kind: EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Content)),
            paths: vec![canonical],
            attrs: Default::default(),
        })
        .expect("send event");

        let events = service.drain_events();
        assert!(events.contains(&FileWatchEvent::EditorModified(alias_path)));
    }

    #[test]
    fn metadata_only_modified_event_with_unchanged_fingerprint_should_not_emit_editor_modified() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let workspace_root = dir.path().to_path_buf();
        let path = workspace_root.join("a.rs");
        std::fs::write(&path, "fn main() {}\n").expect("write file");

        let (mut service, tx) = create_service_with_raw_channel(workspace_root.as_path());
        service.sync_open_files([path.as_path()]);

        tx.send(notify::Event {
            kind: EventKind::Modify(ModifyKind::Metadata(
                notify::event::MetadataKind::AccessTime,
            )),
            paths: vec![path.clone()],
            attrs: Default::default(),
        })
        .expect("send metadata event");

        let events = service.drain_events();
        assert!(
            !events.contains(&FileWatchEvent::EditorModified(path)),
            "metadata-only noise should not trigger editor reload"
        );
    }

    #[test]
    fn own_writes_are_not_external_changes_even_before_they_are_reported_done() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("a.rs");
        std::fs::write(&path, "one").expect("write file");
        let (mut service, tx) = create_service_with_raw_channel(dir.path());
        service.sync_open_files([path.as_path()]);
        let write = |service: &mut FileWatcherService, text: &str| {
            std::fs::write(&path, text).expect("rewrite file");
            tx.send(notify::Event {
                kind: EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Content)),
                paths: vec![path.clone()],
                attrs: Default::default(),
            })
            .expect("send content event");
            let events = service.drain_events();
            events.contains(&FileWatchEvent::EditorModified(path.clone()))
        };

        service.begin_write(&path);
        service.begin_write(&path);
        assert!(!write(&mut service, "first save"));
        service.finish_write(&path, SeenVersion::now(&path));
        assert!(!write(&mut service, "the second save"));
        service.finish_write(&path, SeenVersion::now(&path));
        assert!(write(&mut service, "saved by another program"));
    }

    #[test]
    fn a_change_right_after_our_own_write_is_noticed() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("a.rs");
        std::fs::write(&path, "one").expect("write file");
        let (mut service, _tx) = create_service_with_raw_channel(dir.path());
        service.sync_open_files([path.as_path()]);
        service.drain_events();

        let modified = FileWatchEvent::EditorModified(path.clone());
        service.begin_write(&path);
        std::fs::write(&path, "ours").expect("save");
        let left = SeenVersion::now(&path);
        service.finish_write(&path, left.clone());
        assert!(!service.drain_events().contains(&modified));

        service.begin_write(&path);
        std::fs::write(&path, "from another program").expect("rewrite file");
        service.finish_write(&path, left);
        assert!(service.drain_events().contains(&modified));
    }

    #[test]
    fn directory_modify_event_should_emit_workspace_dir_changed_for_parent() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let workspace_root = dir.path().to_path_buf();
        let docs_dir = workspace_root.join("docs");
        std::fs::create_dir_all(&docs_dir).expect("create docs dir");

        let (mut service, tx) = create_service_with_raw_channel(workspace_root.as_path());
        tx.send(notify::Event {
            kind: EventKind::Modify(ModifyKind::Any),
            paths: vec![docs_dir.clone()],
            attrs: Default::default(),
        })
        .expect("send modify event");

        let events = service.drain_events();
        assert!(
            events.contains(&FileWatchEvent::WorkspaceDirChanged { path: docs_dir }),
            "directory modify should request dir reload"
        );
    }

    #[test]
    fn modify_event_for_open_file_should_not_emit_workspace_dir_changed() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let workspace_root = dir.path().to_path_buf();
        let path = workspace_root.join("a.rs");
        std::fs::write(&path, "fn main() {}\n").expect("write file");

        let (mut service, tx) = create_service_with_raw_channel(workspace_root.as_path());
        service.sync_open_files([path.as_path()]);

        tx.send(notify::Event {
            kind: EventKind::Modify(ModifyKind::Any),
            paths: vec![path.clone()],
            attrs: Default::default(),
        })
        .expect("send modify event");

        let events = service.drain_events();
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, FileWatchEvent::WorkspaceDirChanged { .. })),
            "open file modifications should not force explorer reload"
        );
    }

    fn event(kind: EventKind, path: &Path) -> notify::Event {
        notify::Event {
            kind,
            paths: vec![path.to_path_buf()],
            attrs: Default::default(),
        }
    }

    const RENAMED: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
    const MOVED_IN: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::To));

    #[test]
    fn a_file_moved_over_an_open_one_is_a_change() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("a.rs");
        std::fs::write(&path, "one").expect("write file");
        let (mut service, tx) = create_service_with_raw_channel(dir.path());
        service.sync_open_files([path.as_path()]);
        service.drain_events();

        std::fs::write(&path, "from another program").expect("rewrite file");
        tx.send(event(MOVED_IN, &path)).expect("send event");
        let modified = FileWatchEvent::EditorModified(path);
        assert!(service.drain_events().contains(&modified));
    }

    #[test]
    fn open_files_are_checked_again_after_events_were_lost() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("a.rs");
        std::fs::write(&path, "one").expect("write file");
        let (mut service, tx) = create_service_with_raw_channel(dir.path());
        service.sync_open_files([path.as_path()]);
        service.drain_events();

        std::fs::write(&path, "from another program").expect("rewrite file");
        let lost = notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan);
        tx.send(lost).expect("send event");
        let events = service.drain_events();
        assert!(events.contains(&FileWatchEvent::EditorModified(path)));
        let root = dir.path().to_path_buf();
        assert!(events.contains(&FileWatchEvent::WorkspaceDirChanged { path: root }));
    }

    #[test]
    fn a_vanished_file_is_removed_even_when_the_event_only_says_it_changed() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("a.rs");
        let inner = dir.path().join("d/b.rs");
        std::fs::create_dir(dir.path().join("d")).expect("create dir");
        std::fs::write(&path, "one").expect("write file");
        std::fs::write(&inner, "two").expect("write file");
        let (mut service, tx) = create_service_with_raw_channel(dir.path());
        service.sync_open_files([path.as_path(), inner.as_path()]);
        service.drain_events();

        std::fs::remove_file(&path).expect("remove file");
        std::fs::rename(dir.path().join("d"), dir.path().join("e")).expect("rename dir");
        tx.send(event(RENAMED, &path)).expect("send event");
        tx.send(event(RENAMED, &dir.path().join("d")))
            .expect("send event");
        let events = service.drain_events();
        for gone in [&path, &inner] {
            assert!(events.contains(&FileWatchEvent::EditorRemoved(gone.clone())));
            assert!(!events.contains(&FileWatchEvent::EditorModified(gone.clone())));
        }
        assert!(events.contains(&FileWatchEvent::WorkspaceDeleted { path }));
    }

    #[test]
    fn saving_over_another_programs_change_is_noticed_without_any_event() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let (path, new) = (dir.path().join("a.rs"), dir.path().join("new.rs"));
        std::fs::write(&path, "one").expect("write file");
        let (mut service, _tx) = create_service_with_raw_channel(dir.path());
        service.sync_open_files([path.as_path(), new.as_path()]);
        let is_outdated = |service: &FileWatcherService, path: &Path| match service.expected(path) {
            Expected::Seen(seen) => seen.is_outdated(path),
            expected => panic!("{expected:?}"),
        };
        assert!(!is_outdated(&service, &path) && !is_outdated(&service, &new));

        std::fs::write(&path, "from another program").expect("rewrite file");
        std::fs::write(&new, "from another program").expect("write file");
        assert!(is_outdated(&service, &path) && is_outdated(&service, &new));
        // 删掉了就没有东西可以盖掉。
        std::fs::remove_file(&path).expect("remove file");
        assert!(!is_outdated(&service, &path));
        // 前一次还没写完，以它留下的为准。
        service.begin_write(&new);
        assert!(matches!(service.expected(&new), Expected::LastWrite));
        let closed = service.expected(&dir.path().join("closed.rs"));
        assert!(matches!(closed, Expected::Anything));
    }

    #[test]
    fn open_files_outside_the_workspace_are_watched_too() {
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = outside.path().join("setting.json");
        std::fs::write(&path, "one").expect("write file");
        let mut service = FileWatcherService::new(dir.path()).expect("create watcher");
        service.sync_open_files([path.as_path()]);
        service.drain_events();
        std::fs::write(&path, "from another program").expect("rewrite file");
        let modified = FileWatchEvent::EditorModified(path);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !service.drain_events().contains(&modified) {
            assert!(std::time::Instant::now() < deadline, "never noticed");
            std::thread::sleep(Duration::from_millis(20));
        }
        service.sync_open_files([]);
        assert!(service.outside_dirs.is_empty());
    }

    #[test]
    fn writing_to_a_closed_file_does_not_reload_its_folder() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("build.log");
        std::fs::write(&path, "one").expect("write file");
        let (mut service, tx) = create_service_with_raw_channel(dir.path());
        let written = EventKind::Modify(ModifyKind::Data(notify::event::DataChange::Content));
        tx.send(event(written, &path)).expect("send event");
        assert!(service.drain_events().is_empty());
    }
}
