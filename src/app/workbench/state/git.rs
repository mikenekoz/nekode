//! 打开的文件在上次提交里是什么样：在后台读，提交或切换分支之后重新读。

use super::Background;
use crate::core::wakeup::WakeupSender;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::services::adapters::{GitRepo, HeadStamp};
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;

/// 隔多久看一眼上次提交换了没有。
const CHECK_INTERVAL: Duration = Duration::from_secs(2);

enum Found {
    Repo(Option<(GitRepo, HeadStamp)>),
    Head(HeadStamp),
    Committed(TabId, Option<Rope>),
}

pub(in crate::app::workbench) struct GitState {
    /// 工作区不在仓库里时没有。
    repo: Option<(GitRepo, HeadStamp)>,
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
            read: FxHashMap::default(),
            checked_at: Instant::now(),
            background,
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
        let Some((repo, head)) = &self.repo else {
            return;
        };
        self.read
            .retain(|id, _| tabs.clone().any(|tab| tab.id == *id));
        for tab in tabs {
            let Some(path) = &tab.path else {
                continue;
            };
            let read = self.read.get(&tab.id);
            if read.is_some_and(|(read, at)| read == path && at == head) {
                continue;
            }
            self.read.insert(tab.id, (path.clone(), *head));
            let (repo, path, id) = (repo.clone(), path.clone(), tab.id);
            self.background.spawn(move || {
                let text = repo.committed_text(&path);
                Found::Committed(id, text.as_deref().map(Rope::from_str))
            });
        }
        if self.checked_at.elapsed() > CHECK_INTERVAL {
            self.checked_at = Instant::now();
            let repo = repo.clone();
            self.background
                .spawn(move || Found::Head(repo.head_stamp()));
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
