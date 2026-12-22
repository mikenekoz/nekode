//! 文件树数据模型

use rustc_hash::FxHashSet;
use slotmap::{new_key_type, SlotMap};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

new_key_type! { pub struct NodeId; }

impl NodeId {
    pub fn to_raw(self) -> u64 {
        use slotmap::Key;
        self.data().as_ffi()
    }

    pub fn from_raw(raw: u64) -> Self {
        slotmap::KeyData::from_ffi(raw).into()
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    File,
    Dir,
}

/// 目录的内容读出来没有。
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LoadState {
    NotLoaded,
    Loading,
    /// 正在读，读的时候又变了：读完还要再读一次。
    LoadingStale,
    Loaded,
}

#[derive(Debug)]
struct Node {
    name: OsString,
    parent: Option<NodeId>,
    /// 目录里的内容，按名字排序；文件没有。
    children: Option<BTreeMap<OsString, NodeId>>,
    load_state: LoadState,
}

/// 工作区里的文件和目录。根目录本身是一个节点，但不显示成一行。
pub struct FileTree {
    arena: SlotMap<NodeId, Node>,
    root: NodeId,
    expanded: FxHashSet<NodeId>,
    selected: Option<NodeId>,
    absolute_root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct FileTreeRow {
    pub id: NodeId,
    pub depth: u16,
    pub name: OsString,
    pub is_dir: bool,
    pub is_expanded: bool,
    pub load_state: LoadState,
}

impl FileTree {
    pub fn new(absolute_root: PathBuf) -> Self {
        let mut arena = SlotMap::with_key();
        let root = arena.insert(Node {
            name: OsString::new(),
            parent: None,
            children: Some(BTreeMap::new()),
            load_state: LoadState::Loaded,
        });
        Self {
            arena,
            root,
            expanded: FxHashSet::from_iter([root]),
            selected: Some(root),
            absolute_root,
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn selected(&self) -> Option<NodeId> {
        self.selected
    }

    pub fn set_selected(&mut self, id: Option<NodeId>) {
        self.selected = id;
    }

    pub fn absolute_root(&self) -> &Path {
        &self.absolute_root
    }

    pub fn load_state(&self, id: NodeId) -> Option<LoadState> {
        self.arena.get(id).map(|node| node.load_state)
    }

    pub fn set_load_state(&mut self, id: NodeId, state: LoadState) {
        if let Some(node) = self.arena.get_mut(id) {
            node.load_state = state;
        }
    }

    pub fn is_dir(&self, id: NodeId) -> bool {
        self.children(id).is_some()
    }

    pub fn is_expanded(&self, id: NodeId) -> bool {
        self.expanded.contains(&id)
    }

    pub fn expand(&mut self, id: NodeId) {
        if self.is_dir(id) {
            self.expanded.insert(id);
        }
    }

    pub fn collapse(&mut self, id: NodeId) {
        self.expanded.remove(&id);
    }

    fn children(&self, id: NodeId) -> Option<&BTreeMap<OsString, NodeId>> {
        self.arena.get(id)?.children.as_ref()
    }

    fn children_mut(&mut self, id: NodeId) -> Option<&mut BTreeMap<OsString, NodeId>> {
        self.arena.get_mut(id)?.children.as_mut()
    }

    /// `parent` 不是目录，或者里面已经有同名的，就不加。
    pub fn insert_child(
        &mut self,
        parent: NodeId,
        name: OsString,
        kind: NodeKind,
    ) -> Option<NodeId> {
        if self.children(parent)?.contains_key(&name) {
            return None;
        }
        let id = self.arena.insert(Node {
            name: name.clone(),
            parent: Some(parent),
            children: (kind == NodeKind::Dir).then(BTreeMap::new),
            load_state: LoadState::NotLoaded,
        });
        self.children_mut(parent)?.insert(name, id);
        Some(id)
    }

    /// 把节点移到 `new_parent` 下面，名字改成 `name`。目标目录不变时就是重命名。
    /// 目标已经有同名的，或者要把目录移进它自己里面时，返回 `false`，树保持原样。
    pub fn move_to(&mut self, id: NodeId, new_parent: NodeId, name: OsString) -> bool {
        let into_itself = self.ancestors(new_parent).any(|ancestor| ancestor == id);
        let Some(siblings) = self.children(new_parent).filter(|_| !into_itself) else {
            return false;
        };
        if siblings.get(&name).is_some_and(|other| *other != id) || !self.detach(id) {
            return false;
        }
        if let Some(children) = self.children_mut(new_parent) {
            children.insert(name.clone(), id);
        }
        let node = &mut self.arena[id];
        node.parent = Some(new_parent);
        node.name = name;
        true
    }

    /// 删掉节点和它里面的一切。
    pub fn delete(&mut self, id: NodeId) -> bool {
        let parent = self.arena.get(id).and_then(|node| node.parent);
        if !self.detach(id) {
            return false;
        }
        let mut removed = vec![id];
        while let Some(id) = removed.pop() {
            self.expanded.remove(&id);
            if self.selected == Some(id) {
                self.selected = parent;
            }
            if let Some(node) = self.arena.remove(id) {
                removed.extend(node.children.unwrap_or_default().into_values());
            }
        }
        true
    }

    /// 从上级目录里摘下来；根目录和已经不在的节点摘不了。
    fn detach(&mut self, id: NodeId) -> bool {
        let Some(node) = self.arena.get(id) else {
            return false;
        };
        let (parent, name) = (node.parent, node.name.clone());
        parent
            .and_then(|parent| self.children_mut(parent))
            .is_some_and(|children| children.remove(&name).is_some())
    }

    /// 目录里除了 `names` 之外的都删掉。
    pub fn retain_children(&mut self, dir: NodeId, names: impl Fn(&OsString) -> bool) {
        let gone: Vec<NodeId> = self
            .children(dir)
            .into_iter()
            .flatten()
            .filter(|(name, _)| !names(name))
            .map(|(_, id)| *id)
            .collect();
        for id in gone {
            self.delete(id);
        }
    }

    /// 节点自己、它的上级，一直到根目录。
    fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(id), |id| self.arena.get(*id)?.parent)
    }

    pub fn full_path(&self, id: NodeId) -> Option<PathBuf> {
        self.arena.get(id)?;
        let mut names: Vec<&OsString> = self
            .ancestors(id)
            .filter(|id| *id != self.root)
            .map(|id| &self.arena[id].name)
            .collect();
        names.reverse();
        let mut path = self.absolute_root.clone();
        path.extend(names);
        Some(path)
    }

    pub fn find_node_by_path(&self, path: &Path) -> Option<NodeId> {
        let relative = path.strip_prefix(&self.absolute_root).ok()?;
        relative.components().try_fold(self.root, |dir, name| {
            self.children(dir)?.get(name.as_os_str()).copied()
        })
    }

    /// 展开的部分从上到下的每一行；同一目录里目录在前、文件在后。
    pub fn flatten_for_view(&self) -> Vec<FileTreeRow> {
        let mut rows = Vec::new();
        self.push_rows(self.root, 0, &mut rows);
        rows
    }

    fn push_rows(&self, dir: NodeId, depth: u16, rows: &mut Vec<FileTreeRow>) {
        for want_dir in [true, false] {
            for &id in self.children(dir).into_iter().flat_map(BTreeMap::values) {
                let node = &self.arena[id];
                let is_dir = node.children.is_some();
                if is_dir != want_dir {
                    continue;
                }
                let is_expanded = self.is_expanded(id);
                rows.push(FileTreeRow {
                    id,
                    depth,
                    name: node.name.clone(),
                    is_dir,
                    is_expanded,
                    load_state: node.load_state,
                });
                if is_expanded {
                    self.push_rows(id, depth + 1, rows);
                }
            }
        }
    }
}

pub fn should_ignore(name: &str) -> bool {
    matches!(
        name,
        ".DS_Store"
            | ".Spotlight-V100"
            | ".Trashes"
            | ".fseventsd"
            | ".TemporaryItems"
            | "Thumbs.db"
            | "desktop.ini"
            | ".claude"
            | "node_modules"
    )
}

/// 只读第一层；里面的目录等展开时再读。
pub fn build_file_tree(root_path: &Path) -> io::Result<FileTree> {
    let absolute_root = root_path
        .canonicalize()
        .unwrap_or_else(|_| root_path.to_path_buf());
    let mut tree = FileTree::new(absolute_root);
    for entry in std::fs::read_dir(tree.absolute_root())? {
        let entry = entry?;
        let name = entry.file_name();
        if should_ignore(&name.to_string_lossy()) {
            continue;
        }
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let kind = if is_dir {
            NodeKind::Dir
        } else {
            NodeKind::File
        };
        tree.insert_child(tree.root, name, kind);
    }
    Ok(tree)
}

#[cfg(test)]
#[path = "../../tests/unit/models/file_tree.rs"]
mod tests;
