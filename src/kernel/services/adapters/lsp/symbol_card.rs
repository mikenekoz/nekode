//! 服务器只说定义和引用在哪里；这里去读那里的源码，整理成悬浮窗里的说明。

use super::convert::DefinitionTarget;
use super::lock;
use crate::kernel::editor::{
    outline_ancestors_at, CodeLine, OutlineItem, OutlineKind, SourceFile, Symbol, SymbolKind,
};
use crate::kernel::services::ports::lsp::{char_at_position, position_at_char};
use crate::kernel::services::ports::{LspPosition, LspPositionEncoding};
use crate::kernel::symbol_card::{SymbolCard, SymbolQuestions, TypeNote, UsageRow, Usages};
use crate::kernel::LocationItem;
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_USAGE_ROWS: usize = 5;

/// 打开着、改过还没保存的文件：服务器说的行号照着它们算，不是磁盘上的。
#[derive(Clone, Default)]
pub struct UnsavedFiles(FxHashMap<PathBuf, Rope>);

impl FromIterator<(PathBuf, Rope)> for UnsavedFiles {
    fn from_iter<T: IntoIterator<Item = (PathBuf, Rope)>>(files: T) -> Self {
        Self(files.into_iter().collect())
    }
}

/// 一次悬停是从哪里问起的。
pub(super) struct HoverOrigin {
    pub session: i32,
    /// 工程的根目录，外面的都是别人的代码。
    pub root: PathBuf,
    pub path: PathBuf,
    pub position: LspPosition,
    pub unsaved: UnsavedFiles,
    /// 读过的文件。定义、类型和用到的地方常在同一个文件里，只解析一次。
    pub files: Mutex<FxHashMap<PathBuf, Option<Arc<SourceFile>>>>,
}

/// 日志里不要写出整个文件。
impl fmt::Debug for HoverOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("HoverOrigin");
        shown.field("session", &self.session);
        shown.field("path", &self.path);
        shown.finish_non_exhaustive()
    }
}

impl HoverOrigin {
    /// 符号的说明，以及接着要问的。
    pub(super) fn card(
        &self,
        target: &DefinitionTarget,
        encoding: LspPositionEncoding,
    ) -> (SymbolCard, SymbolQuestions) {
        let mut card = SymbolCard {
            place: self.place(&target.path, target.anchor.line),
            ..Default::default()
        };
        let mut questions = SymbolQuestions {
            path: target.path.clone(),
            ..Default::default()
        };
        if !self.is_own(&target.path) {
            return (card, questions);
        }
        let Some((file, symbol)) = self.symbol(target, encoding) else {
            return (card, questions);
        };
        questions.value_type = symbol.kind == SymbolKind::Local;
        questions.implementation = symbol.kind == SymbolKind::Abstract;
        questions.usages = symbol.kind != SymbolKind::Local;
        let position = |at: &usize| position_at_char(file.rope(), *at, encoding);
        questions.type_names = symbol.type_names.iter().map(position).collect();
        card.comment = symbol.comment;
        if symbol.kind != SymbolKind::Constant {
            card.signature = symbol.signature;
        }
        (card, questions)
    }

    /// 只要自己工程里的，而且说得出点什么：有注释，或者是别名。
    pub(super) fn type_note(
        &self,
        target: &DefinitionTarget,
        encoding: LspPositionEncoding,
    ) -> Option<TypeNote> {
        if !self.is_own(&target.path) {
            return None;
        }
        let (file, symbol) = self.symbol(target, encoding)?;
        let says_something = symbol.is_alias || !symbol.comment.is_empty();
        if symbol.kind != SymbolKind::Type || !says_something {
            return None;
        }
        let at = char_at_position(file.rope(), target.anchor, encoding);
        let name = file.rope().chars_at(at);
        Some(TypeNote {
            name: name
                .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
                .collect(),
            summary: symbol.summary,
            comment: symbol.comment,
        })
    }

    /// 当前文件的在前，测试只数个数。用得不多时一处一行，多了就一个函数一行。
    pub(super) fn usages(&self, found: Vec<LocationItem>) -> Usages {
        let mut usages = Usages {
            total: found.len(),
            ..Default::default()
        };
        let mut files: BTreeMap<(bool, PathBuf), Vec<u32>> = BTreeMap::new();
        for item in found {
            let is_elsewhere = item.path != self.path;
            let lines = files.entry((is_elsewhere, item.path)).or_default();
            lines.push(item.line);
        }
        let mut functions: Vec<Vec<UsageRow>> = Vec::new();
        for ((is_elsewhere, path), mut lines) in files {
            if is_elsewhere && self.is_test_file(&path) {
                usages.in_tests += lines.len();
                continue;
            }
            let is_full = functions.len() == MAX_USAGE_ROWS;
            let Some(file) = (!is_full).then(|| self.source(&path)).flatten() else {
                usages.more += lines.len();
                continue;
            };
            lines.sort_unstable();
            self.add_usages(&mut usages, &mut functions, &path, &file, &lines);
        }
        let listed: usize = functions.iter().map(Vec::len).sum();
        usages.rows = match listed <= MAX_USAGE_ROWS {
            true => functions.into_iter().flatten().collect(),
            false => {
                let rows = functions.into_iter().filter_map(|rows| {
                    let count = rows.len();
                    let first = rows.into_iter().next()?;
                    Some(UsageRow { count, ..first })
                });
                rows.collect()
            }
        };
        usages
    }

    /// 一个文件里的 `lines` 各属于哪个函数，加到 `functions` 后面。
    fn add_usages(
        &self,
        usages: &mut Usages,
        functions: &mut Vec<Vec<UsageRow>>,
        path: &Path,
        file: &SourceFile,
        lines: &[u32],
    ) {
        let outline = file.outline();
        // 大纲里的第几项已经在 `functions` 里了。
        let mut listed: FxHashMap<Option<usize>, usize> = FxHashMap::default();
        for &line in lines {
            let around = outline_ancestors_at(&outline, line as usize);
            if around.iter().any(|index| is_test_group(&outline[*index])) {
                usages.in_tests += 1;
                continue;
            }
            let owner = around.last().copied();
            let code = file.line(line as usize);
            let known = listed.get(&owner).copied();
            let is_left_out = functions.len() == MAX_USAGE_ROWS || is_mention(&code);
            if known.is_none() && is_left_out {
                usages.more += 1;
                continue;
            }
            let row = UsageRow {
                place: match path == self.path {
                    true => (line + 1).to_string(),
                    false => self.place(path, line),
                },
                function: owner.map_or(String::new(), |index| outline[index].name.clone()),
                count: 1,
                code,
            };
            match known {
                Some(function) => functions[function].push(row),
                None => {
                    listed.insert(owner, functions.len());
                    functions.push(vec![row]);
                }
            }
        }
    }

    fn symbol(
        &self,
        target: &DefinitionTarget,
        encoding: LspPositionEncoding,
    ) -> Option<(Arc<SourceFile>, Symbol)> {
        let file = self.source(&target.path)?;
        let at = char_at_position(file.rope(), target.anchor, encoding);
        let symbol = file.symbol_at(at)?;
        Some((file, symbol))
    }

    fn source(&self, path: &Path) -> Option<Arc<SourceFile>> {
        let mut files = lock(&self.files);
        let file = files.entry(path.to_path_buf()).or_insert_with(|| {
            let rope = match self.unsaved.0.get(path) {
                Some(rope) => rope.clone(),
                None => Rope::from_str(&std::fs::read_to_string(path).ok()?),
            };
            SourceFile::parse(path, rope).map(Arc::new)
        });
        file.clone()
    }

    fn is_own(&self, path: &Path) -> bool {
        path.starts_with(&self.root)
    }

    /// 从当前文件夹写起；不在里面的从工程的根目录写起，工程外面的只写最后两层。
    pub(super) fn place(&self, path: &Path, line: u32) -> String {
        let here = self.path.parent().unwrap_or(&self.root);
        let inside = path.strip_prefix(here);
        let shown = match inside.or_else(|_| path.strip_prefix(&self.root)) {
            Ok(inside) => inside.display().to_string(),
            Err(_) => {
                let name = path.file_name().unwrap_or_default();
                let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
                format!("…/{}/{}", folder.display(), name.display())
            }
        };
        format!("{shown}:{}", line + 1)
    }

    fn is_test_file(&self, path: &Path) -> bool {
        let inside = path.strip_prefix(&self.root).unwrap_or(path);
        let is_test_folder = |name: &OsStr| name == "tests" || name == "test" || name == "testdata";
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        inside.iter().any(is_test_folder)
            || matches!(&*stem, "tests" | "test")
            || stem.ends_with("_test")
            || stem.ends_with("_tests")
            || stem.starts_with("test_")
            || stem.starts_with("test-")
    }
}

/// Rust 的 `mod tests`。
fn is_test_group(item: &OutlineItem) -> bool {
    item.kind == OutlineKind::Group && matches!(item.name.as_str(), "tests" | "test")
}

/// 引入一个名字、给它写 `impl`，都不算用到。
fn is_mention(line: &CodeLine) -> bool {
    let starts = [
        "use ",
        "pub use ",
        "pub(crate) use ",
        "impl ",
        "impl<",
        "import ",
        "#include",
    ];
    starts.iter().any(|start| line.text.starts_with(start))
}
