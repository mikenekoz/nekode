//! 用 tree-sitter 解析，以及把编辑翻译成它要的形式。

use crate::kernel::language::LanguageId;
use crate::models::text_change::replay;
use crate::models::TextChange;
use ropey::Rope;
use std::time::Duration;
use tree_sitter::{InputEdit, Language as TsLanguage, Parser, Point, Tree};

use super::highlight::visit_nodes;

/// 一个文件的语法树。HTML 里的脚本和样式另有自己的树，位置都相对整个文件。
#[derive(Debug, Clone)]
pub struct SyntaxTrees {
    pub main: Tree,
    pub(super) embedded: Vec<(LanguageId, Tree)>,
}

impl SyntaxTrees {
    /// `old` 是改动之前的树，并且已经用 [`Self::edit`] 告知过改动，有它就只解析变了的部分。
    /// 没有这种语言的语法，或者花的时间超过 `budget` 时返回 `None`。
    pub(super) fn parse(
        language: LanguageId,
        rope: &Rope,
        old: Option<&Self>,
        budget: Option<Duration>,
    ) -> Option<Self> {
        let main = parse_ranges(language, rope, &[], old.map(|old| &old.main), budget)?;
        let embedded = match language {
            LanguageId::Html => parse_embedded(&main, rope, old, budget)?,
            _ => Vec::new(),
        };
        Some(Self { main, embedded })
    }

    pub(super) fn edit(&mut self, edit: &InputEdit) {
        self.main.edit(edit);
        for (_, tree) in &mut self.embedded {
            tree.edit(edit);
        }
    }
}

fn parse_embedded(
    html: &Tree,
    rope: &Rope,
    old: Option<&SyntaxTrees>,
    budget: Option<Duration>,
) -> Option<Vec<(LanguageId, Tree)>> {
    let mut scripts = Vec::new();
    let mut styles = Vec::new();
    visit_nodes(html, 0..rope.len_bytes(), |node| {
        let ranges = match node.kind() {
            "script_element" => &mut scripts,
            "style_element" => &mut styles,
            _ => return true,
        };
        let mut children = (0..node.child_count()).filter_map(|index| node.child(index));
        ranges.extend(
            children
                .find(|child| child.kind() == "raw_text")
                .map(|text| text.range()),
        );
        false
    });

    let sources = [(LanguageId::JavaScript, scripts), (LanguageId::Css, styles)];
    let sources = sources.into_iter().filter(|(_, ranges)| !ranges.is_empty());
    let parse = |(language, ranges): (LanguageId, Vec<tree_sitter::Range>)| {
        let mut old = old.into_iter().flat_map(|old| &old.embedded);
        let old = old.find(|(old, _)| *old == language).map(|(_, tree)| tree);
        let tree = parse_ranges(language, rope, &ranges, old, budget)?;
        Some((language, tree))
    };
    sources.map(parse).collect()
}

/// `ranges` 为空时解析全文。
fn parse_ranges(
    language: LanguageId,
    rope: &Rope,
    ranges: &[tree_sitter::Range],
    old: Option<&Tree>,
    budget: Option<Duration>,
) -> Option<Tree> {
    let mut parser = Parser::new();
    if let Some(budget) = budget {
        parser.set_timeout_micros(budget.as_micros() as u64);
    }
    parser.set_language(parser_language(language)?).ok()?;
    parser.set_included_ranges(ranges).ok()?;
    let mut chunks = RopeChunkCache::new(rope);
    parser.parse_with(&mut |byte_offset, _| chunks.bytes_from(byte_offset), old)
}

fn parser_language(language: LanguageId) -> Option<TsLanguage> {
    match language {
        LanguageId::Rust => Some(tree_sitter_rust::language()),
        LanguageId::Go => Some(tree_sitter_go::language()),
        LanguageId::Python => Some(tree_sitter_python::language()),
        LanguageId::C => Some(tree_sitter_c::language()),
        LanguageId::Cpp => Some(tree_sitter_cpp::language()),
        LanguageId::Java => Some(tree_sitter_java::language()),
        LanguageId::JavaScript | LanguageId::Jsx => Some(tree_sitter_javascript::language()),
        LanguageId::TypeScript => Some(tree_sitter_typescript::language_typescript()),
        LanguageId::Tsx => Some(tree_sitter_typescript::language_tsx()),
        LanguageId::Json => Some(tree_sitter_json::language()),
        LanguageId::Yaml => Some(tree_sitter_yaml::language()),
        LanguageId::Html => Some(tree_sitter_html::language()),
        LanguageId::Xml => Some(tree_sitter_xml::language_xml()),
        LanguageId::Css => Some(tree_sitter_css::language()),
        LanguageId::Toml => Some(tree_sitter_toml::language()),
        LanguageId::Sql => Some(db3_sqlparser::language()),
        LanguageId::Bash => Some(tree_sitter_bash::language()),
        LanguageId::Markdown => None,
    }
}

struct RopeChunkCache<'a> {
    rope: &'a Rope,
    chunk: &'a str,
    start: usize,
    end: usize,
}

impl<'a> RopeChunkCache<'a> {
    fn new(rope: &'a Rope) -> Self {
        Self {
            rope,
            chunk: "",
            start: 0,
            end: 0,
        }
    }

    fn bytes_from(&mut self, byte_offset: usize) -> &'a [u8] {
        if byte_offset >= self.rope.len_bytes() {
            return &[];
        }

        if byte_offset < self.start || byte_offset >= self.end {
            let (chunk, chunk_start, _, _) = self.rope.chunk_at_byte(byte_offset);
            self.chunk = chunk;
            self.start = chunk_start;
            self.end = chunk_start + chunk.len();
        }

        let rel = byte_offset.saturating_sub(self.start);
        &self.chunk.as_bytes()[rel..]
    }
}

/// 从空文件变成 `rope`。
pub(super) fn whole_text_edit(rope: &Rope) -> InputEdit {
    let last_row = rope.len_lines() - 1;
    InputEdit {
        start_byte: 0,
        old_end_byte: 0,
        new_end_byte: rope.len_bytes(),
        start_position: Point::new(0, 0),
        old_end_position: Point::new(0, 0),
        new_end_position: Point::new(last_row, rope.len_bytes() - rope.line_to_byte(last_row)),
    }
}

/// 这些改动已经作用在 `rope` 上；依次给出每一处。
pub(super) fn input_edits(rope: &Rope, changes: &[TextChange]) -> Vec<InputEdit> {
    let mut edits = Vec::with_capacity(changes.len());
    replay(rope, changes, |rope, change| {
        edits.push(input_edit(
            rope,
            change.start,
            &change.deleted,
            &change.inserted,
        ));
    });
    edits
}

/// `rope` 在 `start_char` 之前的内容必须和改动时一致，之后的不要紧。
fn input_edit(rope: &Rope, start_char: usize, old: &str, new: &str) -> InputEdit {
    let start_byte = rope.char_to_byte(start_char);
    let row = rope.char_to_line(start_char);
    let start_position = Point {
        row,
        column: start_byte - rope.line_to_byte(row),
    };
    InputEdit {
        start_byte,
        old_end_byte: start_byte + old.len(),
        new_end_byte: start_byte + new.len(),
        start_position,
        old_end_position: advance(start_position, old),
        new_end_position: advance(start_position, new),
    }
}

fn advance(start: Point, text: &str) -> Point {
    match text.rfind('\n') {
        Some(last_break) => Point {
            row: start.row + text.matches('\n').count(),
            column: text.len() - last_break - 1,
        },
        None => Point {
            row: start.row,
            column: start.column + text.len(),
        },
    }
}
