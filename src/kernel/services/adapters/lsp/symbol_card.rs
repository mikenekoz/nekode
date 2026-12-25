//! 服务器只说定义和引用在哪里；这里去读那里的源码，整理成悬浮窗里的说明。

use super::convert::DefinitionTarget;
use super::lock;
use crate::kernel::editor::{
    outline_ancestors_at, OutlineItem, OutlineKind, SourceFile, Symbol, SymbolKind, TypeDetail,
};
use crate::kernel::services::ports::lsp::{char_at_position, position_at_char};
use crate::kernel::services::ports::{LspPosition, LspPositionEncoding, LspServerKind};
use crate::kernel::symbol_card::{SymbolCard, SymbolQuestions, TypeNote, UsageRow, Usages};
use crate::kernel::LocationItem;
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 用到的地方不超过这么多时，一处一行。
const FEW_USAGES: usize = 5;
const MAX_USAGE_ROWS: usize = 50;
const MAX_PATH_CHARS: usize = 36;
/// 读用到的那些文件最多花这么久，读不完的只报个数：读的时候别的答复都在等。
const MAX_READING: Duration = Duration::from_millis(150);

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
    pub server: LspServerKind,
    /// 自己的代码都在这个文件夹里。
    pub project: PathBuf,
    /// 用户正在看的文件，位置都相对它写。
    pub home: PathBuf,
    /// 问的是哪个文件里的哪个地方。在说明里点了类型名，就不是正在看的文件了。
    pub path: PathBuf,
    pub position: LspPosition,
    pub unsaved: UnsavedFiles,
    pub files: SourceFiles,
}

/// 读过的文件，在说明里一层层点下去也接着用。定义、类型和用到的地方常在同一个文件里，
/// 只解析一次。
pub(super) type SourceFiles = Arc<Mutex<FxHashMap<PathBuf, Option<Arc<SourceFile>>>>>;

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
    /// 停在哪个词上。
    pub(super) fn word(&self, encoding: LspPositionEncoding) -> String {
        let file = self.source(&self.path);
        file.map_or(String::new(), |file| {
            file.word_around(char_at_position(file.rope(), self.position, encoding))
        })
    }

    /// 符号的说明，以及接着要问的。
    pub(super) fn card(
        &self,
        target: &DefinitionTarget,
        encoding: LspPositionEncoding,
    ) -> (SymbolCard, SymbolQuestions) {
        let mut card = SymbolCard {
            path: target.path.clone(),
            place: self.place(&target.path, target.anchor.line),
            ..Default::default()
        };
        let mut questions = SymbolQuestions {
            path: target.path.clone(),
            line: target.anchor.line,
            ..Default::default()
        };
        if !self.is_own(&target.path) {
            return (card, questions);
        }
        let Some((file, symbol)) = self.symbol(target, encoding) else {
            return (card, questions);
        };
        questions.value_type =
            symbol.kind == SymbolKind::Local || (symbol.is_untyped && symbol.type_names.is_empty());
        card.is_untyped = symbol.is_untyped;
        questions.implementation = symbol.kind == SymbolKind::Abstract;
        card.name = symbol.name;
        card.is_function = matches!(symbol.kind, SymbolKind::Function | SymbolKind::Abstract);
        questions.usages = symbol.kind != SymbolKind::Local;
        let position = |at: &usize| position_at_char(file.rope(), *at, encoding);
        questions.type_names = symbol.type_names.iter().map(position).collect();
        card.comment = symbol.comment;
        if symbol.kind != SymbolKind::Constant {
            card.signature = symbol.signature;
        }
        (card, questions)
    }

    /// 只要自己工程里的，而且说得出点什么：有注释，或者看得到里面有什么。
    pub(super) fn type_note(
        &self,
        target: &DefinitionTarget,
        encoding: LspPositionEncoding,
    ) -> Option<TypeNote> {
        if !self.is_own(&target.path) {
            return None;
        }
        let (_, symbol) = self.symbol(target, encoding)?;
        let says_something = symbol.detail != TypeDetail::NameOnly || !symbol.comment.is_empty();
        if symbol.kind != SymbolKind::Type || !says_something {
            return None;
        }
        Some(TypeNote {
            name: symbol.name,
            path: target.path.clone(),
            summary: symbol.summary,
            comment: symbol.comment,
            members: match symbol.detail {
                TypeDetail::HasMembers => symbol.signature,
                _ => Vec::new(),
            },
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
            let is_elsewhere = item.path != self.home;
            let lines = files.entry((is_elsewhere, item.path)).or_default();
            lines.push(item.line);
        }
        let started = Instant::now();
        let mut functions: Vec<Vec<UsageRow>> = Vec::new();
        for ((is_elsewhere, path), mut lines) in files {
            if is_elsewhere && self.is_test_file(&path) {
                usages.in_tests += lines.len();
                continue;
            }
            let is_full = functions.len() == MAX_USAGE_ROWS || started.elapsed() > MAX_READING;
            let Some(file) = (!is_full).then(|| self.source(&path)).flatten() else {
                usages.more += lines.len();
                continue;
            };
            lines.sort_unstable();
            self.add_usages(&mut usages, &mut functions, &path, &file, &lines);
        }
        let listed: usize = functions.iter().map(Vec::len).sum();
        usages.rows = match listed <= FEW_USAGES {
            true => functions.into_iter().flatten().collect(),
            false => {
                let rows = functions.into_iter().filter_map(|rows| {
                    let count = rows.iter().map(|row| row.count).sum();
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
            let is_left_out = functions.len() == MAX_USAGE_ROWS || file.is_mention(line as usize);
            if known.is_none() && is_left_out {
                usages.more += 1;
                continue;
            }
            let row = UsageRow {
                place: match path == self.home {
                    true => (line + 1).to_string(),
                    false => self.place(path, line),
                },
                function: owner.map_or(String::new(), |index| outline[index].name.clone()),
                // 同一个函数里的后几处和第一处一样。
                declared: match known {
                    Some(function) => functions[function][0].declared.clone(),
                    None => owner
                        .and_then(|index| file.name_of(&outline[index]))
                        .map(|at| (path.to_path_buf(), at)),
                },
                count: 1,
                code,
            };
            match known {
                // 一行里用到好几次的，只写一行。
                Some(function) => match functions[function].last_mut() {
                    Some(last) if last.place == row.place => last.count += 1,
                    _ => functions[function].push(row),
                },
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

    pub(super) fn source(&self, path: &Path) -> Option<Arc<SourceFile>> {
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

    /// 点开头的文件夹里是装来的，例如 `.venv`；直接打开主目录时还有 `.cargo`。
    pub(super) fn is_own(&self, path: &Path) -> bool {
        let is_hidden = |name: &OsStr| name.as_encoded_bytes().starts_with(b".");
        let inside = path.strip_prefix(&self.project);
        inside.is_ok_and(|inside| !inside.iter().any(is_hidden))
    }

    /// 从当前文件夹写起；不在里面的从打开的文件夹写起。外面的、太长的只写最后两层。
    pub(super) fn place(&self, path: &Path, line: u32) -> String {
        let here = self.home.parent().unwrap_or(&self.project);
        let inside = path.strip_prefix(here);
        let inside = inside.or_else(|_| path.strip_prefix(&self.project));
        let inside = inside.map(|inside| inside.display().to_string()).ok();
        let shown = inside.filter(|inside| inside.chars().count() <= MAX_PATH_CHARS);
        let shown = shown.unwrap_or_else(|| {
            let name = path.file_name().unwrap_or_default();
            let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
            format!("…/{}/{}", folder.display(), name.display())
        });
        format!("{shown}:{}", line + 1)
    }

    fn is_test_file(&self, path: &Path) -> bool {
        let inside = path.strip_prefix(&self.project).unwrap_or(path);
        let is_test_folder = |name: &OsStr| name == "tests" || name == "test" || name == "testdata";
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        inside.iter().any(is_test_folder)
            || matches!(&*stem, "tests" | "test")
            || stem.ends_with("_test")
            || stem.ends_with("_tests")
            || stem.starts_with("test_")
            || stem.starts_with("test-")
            || stem == "conftest"
    }
}

/// Rust 的 `mod tests`。
fn is_test_group(item: &OutlineItem) -> bool {
    item.kind == OutlineKind::Group && matches!(item.name.as_str(), "tests" | "test")
}
