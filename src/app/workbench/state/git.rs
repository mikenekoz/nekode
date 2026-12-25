//! 打开的文件在上次提交里是什么样：在后台读，提交或切换分支之后重新读。
//! 看历史提交时，比的是那次提交之前，读一遍就够了。

use super::Background;
use crate::core::wakeup::WakeupSender;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::services::adapters::{GitRepo, HeadStamp, Snapshot};
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Handle;

/// 隔多久看一眼上次提交换了没有。
const CHECK_INTERVAL: Duration = Duration::from_secs(2);

enum Found {
    Repo(Option<(GitRepo, HeadStamp)>),
    Head(HeadStamp),
    Committed(TabId, Option<Rope>),
}

/// 和哪个时候比。
#[derive(Clone)]
enum Past {
    /// 上次提交。
    Head(GitRepo),
    /// 正在看的那次提交之前。
    Parent(Arc<Snapshot>),
}

impl Past {
    fn text(&self, path: &Path) -> Option<String> {
        match self {
            Self::Head(repo) => repo.committed_text(path),
            Self::Parent(snapshot) => snapshot.text_before(path),
        }
    }
}

pub(in crate::app::workbench) struct GitState {
    /// 工作区不在仓库里时没有。
    repo: Option<(GitRepo, HeadStamp)>,
    /// 正在看的历史提交，这时不管 `repo`。
    snapshot: Option<Arc<Snapshot>>,
    /// 各个标签页读的是哪个文件、哪次提交。
    read: FxHashMap<TabId, (PathBuf, HeadStamp)>,
    checked_at: Instant,
    background: Background<Found>,
}

impl GitState {
    pub(in crate::app::workbench) fn new(
        workspace: &Path,
        executor: Handle,
        wakeup: Option<WakeupSender>,
    ) -> Self {
        let background = Background::new(executor, wakeup);
        let workspace = workspace.to_path_buf();
        background.spawn(move || {
            let repo = GitRepo::containing(&workspace);
            Found::Repo(repo.map(|repo| {
                let head = repo.head_stamp();
                (repo, head)
            }))
        });
        Self {
            repo: None,
            snapshot: None,
            read: FxHashMap::default(),
            checked_at: Instant::now(),
            background,
        }
    }

    pub(in crate::app::workbench) fn of_commit(
        snapshot: Arc<Snapshot>,
        executor: Handle,
        wakeup: Option<WakeupSender>,
    ) -> Self {
        Self {
            repo: None,
            snapshot: Some(snapshot),
            read: FxHashMap::default(),
            checked_at: Instant::now(),
            background: Background::new(executor, wakeup),
        }
    }

    /// 工作区所在的仓库，以及现在的提交。
    pub(in crate::app::workbench) fn repo(&self) -> Option<&(GitRepo, HeadStamp)> {
        self.repo.as_ref()
    }

    /// 给还没读过的标签页读旧内容。
    pub(in crate::app::workbench) fn follow<'a>(
        &mut self,
        tabs: impl Iterator<Item = &'a EditorTabState> + Clone,
    ) {
        let (past, head) = match (&self.snapshot, &self.repo) {
            (Some(snapshot), _) => (Past::Parent(snapshot.clone()), HeadStamp::default()),
            (None, Some((repo, head))) => (Past::Head(repo.clone()), *head),
            (None, None) => return,
        };
        self.read
            .retain(|id, _| tabs.clone().any(|tab| tab.id == *id));
        for tab in tabs {
            let Some(path) = &tab.path else {
                continue;
            };
            let read = self.read.get(&tab.id);
            if read.is_some_and(|(read, at)| read == path && *at == head) {
                continue;
            }
            self.read.insert(tab.id, (path.clone(), head));
            let (past, path, id) = (past.clone(), path.clone(), tab.id);
            self.background.detach(move |found| {
                let text = past.text(&path);
                let text = text.as_deref().map(Rope::from_str);
                found.send(Found::Committed(id, text));
            });
        }
        if let Past::Head(repo) = past {
            if self.checked_at.elapsed() > CHECK_INTERVAL {
                self.checked_at = Instant::now();
                self.background
                    .spawn(move || Found::Head(repo.head_stamp()));
            }
        }
    }

    /// 读好的旧内容。
    pub(in crate::app::workbench) fn poll(&mut self) -> Vec<(TabId, Option<Rope>)> {
        let mut texts = Vec::new();
        for found in self.background.finished() {
            match (found, &mut self.repo) {
                (Found::Repo(repo), known) => *known = repo,
                (Found::Head(now), Some((_, head))) => *head = now,
                (Found::Head(_), None) => {}
                (Found::Committed(tab, text), _) => texts.push((tab, text)),
            }
        }
        texts
    }
}
