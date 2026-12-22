//! 语法支持：解析、高亮、光标处的语法环境。

mod build_files;
mod c;
mod c_skip;
mod data;
mod go;
mod highlight;
mod js;
mod lua;
mod markup;
mod parse;
mod python;
mod rust;
mod sql;
mod util;

use crate::core::color::SyntaxColorGroup;
use crate::kernel::language::LanguageId;
use crate::models::TextChange;
use ropey::Rope;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tree_sitter::{InputEdit, Node, Tree};

pub use highlight::{highlight_lines, CodeSnippet};
use highlight::{visit_nodes, AbsHighlightSpan};
pub use parse::SyntaxTrees;
use parse::{input_edits, whole_text_edit};
pub(crate) use util::{is_comment_kind, is_string_kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightKind {
    Comment,
    String,
    Regex,
    Keyword,
    KeywordControl,
    KeywordOperator,
    Type,
    TypeBuiltin,
    Number,
    Boolean,
    Function,
    Method,
    Macro,
    Namespace,
    Variable,
    Parameter,
    Property,
    Constant,
    Attribute,
    Lifetime,
    Tag,
    TagAttribute,
}

impl HighlightKind {
    /// Tree traversal should skip the node's children when a highlight kind is a "leaf".
    pub const fn is_leaf(self) -> bool {
        matches!(
            self,
            Self::Comment | Self::String | Self::Regex | Self::Attribute
        )
    }

    pub const fn color_group(self) -> SyntaxColorGroup {
        match self {
            Self::Comment => SyntaxColorGroup::Comment,
            Self::String => SyntaxColorGroup::String,
            Self::Regex => SyntaxColorGroup::Regex,
            Self::Keyword => SyntaxColorGroup::Keyword,
            Self::KeywordControl => SyntaxColorGroup::KeywordControl,
            Self::KeywordOperator => SyntaxColorGroup::Keyword,
            Self::Type => SyntaxColorGroup::Type,
            Self::TypeBuiltin => SyntaxColorGroup::Type,
            Self::Number => SyntaxColorGroup::Number,
            Self::Boolean => SyntaxColorGroup::Keyword,
            Self::Attribute => SyntaxColorGroup::Attribute,
            Self::Lifetime => SyntaxColorGroup::Keyword,
            Self::Function => SyntaxColorGroup::Function,
            Self::Method => SyntaxColorGroup::Function,
            Self::Macro => SyntaxColorGroup::Macro,
            Self::Namespace => SyntaxColorGroup::Namespace,
            Self::Variable => SyntaxColorGroup::Variable,
            Self::Parameter => SyntaxColorGroup::Variable,
            Self::Property => SyntaxColorGroup::Variable,
            Self::Constant => SyntaxColorGroup::Constant,
            Self::Tag => SyntaxColorGroup::Tag,
            Self::TagAttribute => SyntaxColorGroup::Attribute,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighlightSpan {
    pub start: usize,
    pub end: usize,
    pub kind: HighlightKind,
}

/// 超过这么大就放到后台解析，输入时不等它；多数文件远小于此，当场解析只要不到一毫秒。
const BACKGROUND_PARSE_BYTES: usize = 128 * 1024;

/// 当场解析最多花这么久，超过也转到后台：打字打到一半语法不对时，解析可能慢上百倍。
/// 测试要的是确定的结果，不受机器忙不忙影响。
const PARSE_BUDGET: Duration = Duration::from_millis(if cfg!(test) { 60_000 } else { 8 });

/// 一个标签页的语法树，跟着编辑更新。
///
/// 在后台解析时，树可能暂时落后于文字：节点的位置随编辑移动，但新输入的部分还没重新归类。
pub struct SyntaxDocument {
    language: LanguageId,
    trees: SyntaxTrees,
    /// 树每变一次就换一个，不同文件之间也不会重复。
    revision: u64,
    /// 树还没跟上最近的编辑。
    is_stale: bool,
    /// 上一次解析超过了 [`PARSE_BUDGET`]，下一次直接交给后台。
    is_slow: bool,
    in_flight: Option<InFlightParse>,
}

struct InFlightParse {
    id: u64,
    /// 交给后台之后又发生的编辑，结果回来时要补上。
    edits_since: Vec<InputEdit>,
}

/// 交给后台线程的解析任务。
#[derive(Debug, Clone)]
pub struct ParseJob {
    id: u64,
    language: LanguageId,
    rope: Rope,
    old: SyntaxTrees,
}

#[derive(Debug, Clone)]
pub struct ParsedSyntax {
    id: u64,
    trees: SyntaxTrees,
    took: Duration,
}

impl ParseJob {
    pub fn run(self) -> Option<ParsedSyntax> {
        let started = Instant::now();
        let trees = SyntaxTrees::parse(self.language, &self.rope, Some(&self.old), None)?;
        Some(ParsedSyntax {
            id: self.id,
            trees,
            took: started.elapsed(),
        })
    }
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl SyntaxDocument {
    /// 没有对应的语法时返回 `None`。
    pub fn for_path(path: &Path, rope: &Rope) -> Option<Self> {
        let language = LanguageId::from_path(path)?;
        let is_small = rope.len_bytes() <= BACKGROUND_PARSE_BYTES;
        let parse = || SyntaxTrees::parse(language, rope, None, Some(PARSE_BUDGET));
        let parsed = is_small.then(parse).flatten();
        let is_stale = parsed.is_none();
        let trees = match parsed {
            Some(trees) => trees,
            None => {
                let mut trees = SyntaxTrees::parse(language, &Rope::new(), None, None)?;
                trees.edit(&whole_text_edit(rope));
                trees
            }
        };
        Some(Self {
            language,
            trees,
            revision: next_id(),
            is_stale,
            is_slow: is_stale,
            in_flight: None,
        })
    }

    pub fn language(&self) -> LanguageId {
        self.language
    }

    pub fn tree(&self) -> &Tree {
        &self.trees.main
    }

    pub fn trees(&self) -> &SyntaxTrees {
        &self.trees
    }

    /// 和编辑版本号一起判断高亮有没有变。
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 这些改动已经作用在 `rope` 上。
    pub fn apply_changes(&mut self, rope: &Rope, changes: &[TextChange]) {
        for edit in input_edits(rope, changes) {
            self.trees.edit(&edit);
            if let Some(in_flight) = &mut self.in_flight {
                in_flight.edits_since.push(edit);
            }
        }
        self.revision = next_id();
        self.is_stale = true;
        if self.is_slow || rope.len_bytes() > BACKGROUND_PARSE_BYTES {
            return;
        }
        let old = Some(&self.trees);
        match SyntaxTrees::parse(self.language, rope, old, Some(PARSE_BUDGET)) {
            Some(trees) => {
                self.trees = trees;
                self.is_stale = false;
                self.in_flight = None;
            }
            None => self.is_slow = true,
        }
    }

    /// 树落后了、后台又空着时，给出下一个任务。
    pub fn next_parse_job(&mut self, rope: &Rope) -> Option<ParseJob> {
        if !self.is_stale || self.in_flight.is_some() {
            return None;
        }
        let id = next_id();
        self.in_flight = Some(InFlightParse {
            id,
            edits_since: Vec::new(),
        });
        Some(ParseJob {
            id,
            language: self.language,
            rope: rope.clone(),
            old: self.trees.clone(),
        })
    }

    /// 收下后台的结果。不是在等的那一次就不要，返回 `false`。
    pub fn accept(&mut self, parsed: ParsedSyntax) -> bool {
        let is_expected = |in_flight: &mut InFlightParse| in_flight.id == parsed.id;
        let Some(in_flight) = self.in_flight.take_if(is_expected) else {
            return false;
        };
        self.trees = parsed.trees;
        for edit in &in_flight.edits_since {
            self.trees.edit(edit);
        }
        self.is_stale = !in_flight.edits_since.is_empty();
        self.is_slow = parsed.took > PARSE_BUDGET;
        self.revision = next_id();
        true
    }

    pub fn is_in_string_or_comment(&self, byte_offset: usize) -> bool {
        !self
            .strings_and_comments(byte_offset..byte_offset + 1)
            .is_empty()
    }

    /// `byte_offset` 处是不是一个字符串的最后一个字符，也就是右引号。
    pub fn is_string_end(&self, byte_offset: usize) -> bool {
        let mut found = false;
        visit_nodes(&self.trees.main, byte_offset..byte_offset + 1, |node| {
            let bytes = node.byte_range();
            // Python 把 `f"` 这样的开头也单独算一个节点。
            found |= is_string_kind(node.kind())
                && node.kind() != "string_start"
                && bytes.start < byte_offset
                && bytes.end == byte_offset + 1;
            !found
        });
        found
    }

    /// 和 `bytes` 有重叠的字符串和注释，按位置排好。
    fn strings_and_comments(&self, bytes: Range<usize>) -> Vec<Range<usize>> {
        let mut found: Vec<Range<usize>> = Vec::new();
        visit_nodes(&self.trees.main, bytes.clone(), |node| {
            // SQL 的语法把字符串和数字都叫 literal，这里不必分开。
            let is_match = is_comment_kind(node.kind())
                || is_string_kind(node.kind())
                || node.kind() == "literal";
            if !is_match {
                return true;
            }
            // 字符串自己的零件，已经算进去了。
            let whole = node.byte_range();
            let is_part = found
                .iter()
                .any(|found| found.start <= whole.start && whole.end <= found.end);
            if is_part {
                return false;
            }
            let mut start = whole.start;
            let holes = interpolations(*node);
            let has_holes = !holes.is_empty();
            for hole in holes {
                found.push(start..hole.start);
                start = hole.end;
            }
            found.push(start..whole.end);
            found.retain(|literal| literal.start < bytes.end && bytes.start < literal.end);
            has_holes
        });
        found.sort_unstable_by_key(|literal| literal.start);
        found
    }

    /// `byte_offset` 是不是紧跟在一条单行注释的末尾，接着打的字还算注释。
    pub fn is_at_end_of_line_comment(&self, rope: &Rope, byte_offset: usize) -> bool {
        // 有的语法把换行也算进注释，那时已经是下一行了。
        let Some(last) = byte_offset
            .checked_sub(1)
            .filter(|&last| rope.byte(last) != b'\n')
        else {
            return false;
        };
        let mut comment = None;
        visit_nodes(&self.trees.main, last..byte_offset, |node| {
            if is_comment_kind(node.kind()) {
                comment = Some(node.byte_range());
            }
            true
        });
        comment.is_some_and(|comment| {
            let opens_with = |mark: &str| {
                let text = rope.bytes_at(comment.start);
                text.take(mark.len()).eq(mark.bytes())
            };
            comment.end == byte_offset && !opens_with("/*") && !opens_with("<!--")
        })
    }
}

/// 字符串里嵌着的代码，例如 `${name}`；两头的 `${` 和 `}` 还算字符串。
fn interpolations(string: Node<'_>) -> Vec<Range<usize>> {
    let mut cursor = string.walk();
    let children = string.children(&mut cursor);
    let holes = children.filter_map(|child| {
        let opening = match child.kind() {
            "template_substitution" => "${".len(),
            "interpolation" => "{".len(),
            _ => return None,
        };
        let is_closed = child.child(child.child_count().checked_sub(1)?);
        let is_closed = is_closed.is_some_and(|last| last.kind() == "}" && !last.is_missing());
        Some(child.start_byte() + opening..child.end_byte() - usize::from(is_closed))
    });
    holes.collect()
}

/// 逐个字符地扫描时，判断它在不在字符串或注释里。一次查一小段，不必每个字符都从树根找起。
pub struct LiteralScan<'a> {
    syntax: Option<&'a SyntaxDocument>,
    checked: Range<usize>,
    literals: Vec<Range<usize>>,
}

impl<'a> LiteralScan<'a> {
    const STEP: usize = 1024;

    pub fn new(syntax: Option<&'a SyntaxDocument>) -> Self {
        Self {
            syntax,
            checked: 0..0,
            literals: Vec::new(),
        }
    }

    pub fn contains(&mut self, byte: usize) -> bool {
        let Some(syntax) = self.syntax else {
            return false;
        };
        if !self.checked.contains(&byte) {
            let start = byte / Self::STEP * Self::STEP;
            self.checked = start..start + Self::STEP;
            self.literals = syntax.strings_and_comments(self.checked.clone());
        }
        let next = self.literals.partition_point(|literal| literal.end <= byte);
        self.literals
            .get(next)
            .is_some_and(|literal| literal.start <= byte)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/editor/syntax.rs"]
mod tests;
