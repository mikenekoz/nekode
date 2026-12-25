//! 用 tree-sitter 解析，以及把编辑翻译成它要的形式。

use crate::kernel::language::LanguageId;
use crate::models::text_change::replay;
use crate::models::TextChange;
use ropey::Rope;
use std::iter;
use std::ops::{ControlFlow, Range};
use std::time::{Duration, Instant};
use tree_sitter::{
    InputEdit, Language as TsLanguage, ParseOptions, ParseState, Parser, Point, Tree,
};

use super::c_skip;
use super::highlight::visit_nodes;

/// 一个文件的语法树。嵌在里面的其他语言另有自己的树，例如 HTML 里的脚本，位置都相对整个文件。
#[derive(Debug, Clone)]
pub struct SyntaxTrees {
    pub main: Tree,
    pub(super) embedded: Vec<(LanguageId, Tree)>,
}

impl SyntaxTrees {
    /// `old` 是改动之前的树，并且已经用 [`Self::edit`] 告知过改动，有它就只解析变了的部分。
    /// 没有这种语言的语法，或者花的时间超过 `budget` 时返回 `None`。
    pub(in crate::kernel::editor) fn parse(
        language: LanguageId,
        rope: &Rope,
        old: Option<&Self>,
        budget: Option<Duration>,
    ) -> Option<Self> {
        let ranges = match language.is_c_family() {
            true => ranges_without(rope, &c_skip::skipped(&rope.to_string())),
            false => Vec::new(),
        };
        let main = parse_ranges(language, rope, &ranges, old.map(|old| &old.main), budget)?;
        let sources = match language {
            LanguageId::Html => html_sources(&main, rope),
            LanguageId::Dockerfile => vec![(LanguageId::Bash, shell_commands(&main, rope))],
            _ => Vec::new(),
        };
        let embedded = parse_embedded(sources, rope, old, budget)?;
        Some(Self { main, embedded })
    }

    pub(super) fn edit(&mut self, edit: &InputEdit) {
        self.main.edit(edit);
        for (_, tree) in &mut self.embedded {
            tree.edit(edit);
        }
    }
}

/// 除了 `skipped` 剩下的部分。没有要跳过的就是空的，表示全文。
fn ranges_without(rope: &Rope, skipped: &[Range<usize>]) -> Vec<tree_sitter::Range> {
    if skipped.is_empty() {
        return Vec::new();
    }
    let starts = iter::once(0).chain(skipped.iter().map(|skip| skip.end));
    let ends = skipped.iter().map(|skip| skip.start);
    let ends = ends.chain(iter::once(rope.len_bytes()));
    let kept = starts.zip(ends).filter(|(start, end)| start < end);
    kept.map(|(start, end)| range_at(rope, start..end))
        .collect()
}

fn range_at(rope: &Rope, bytes: Range<usize>) -> tree_sitter::Range {
    let point = |byte: usize| {
        let row = rope.byte_to_line(byte);
        Point::new(row, byte - rope.line_to_byte(row))
    };
    tree_sitter::Range {
        start_byte: bytes.start,
        end_byte: bytes.end,
        start_point: point(bytes.start),
        end_point: point(bytes.end),
    }
}

/// HTML 里的脚本和样式。
fn html_sources(html: &Tree, rope: &Rope) -> Vec<(LanguageId, Vec<tree_sitter::Range>)> {
    let mut scripts = Vec::new();
    let mut styles = Vec::new();
    visit_nodes(html, 0..rope.len_bytes(), |node| {
        let ranges = match node.kind() {
            "script_element" => &mut scripts,
            "style_element" => &mut styles,
            _ => return true,
        };
        let mut cursor = node.walk();
        let mut children = node.children(&mut cursor);
        let text = children.find(|child| child.kind() == "raw_text");
        ranges.extend(text.map(|text| text.range()));
        false
    });
    vec![(LanguageId::JavaScript, scripts), (LanguageId::Css, styles)]
}

/// Dockerfile 里 `RUN` 后面的命令，连同行尾的换行，免得和下一条连在一起。
fn shell_commands(dockerfile: &Tree, rope: &Rope) -> Vec<tree_sitter::Range> {
    let mut commands = Vec::new();
    visit_nodes(dockerfile, 0..rope.len_bytes(), |node| {
        let is_command = node.kind() == "shell_command";
        if is_command {
            let line_end = rope.len_bytes().min(node.end_byte() + 1);
            commands.push(range_at(rope, node.start_byte()..line_end));
        }
        !is_command
    });
    commands
}

fn parse_embedded(
    sources: Vec<(LanguageId, Vec<tree_sitter::Range>)>,
    rope: &Rope,
    old: Option<&SyntaxTrees>,
    budget: Option<Duration>,
) -> Option<Vec<(LanguageId, Tree)>> {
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
    parser.set_language(&parser_language(language)?).ok()?;
    parser.set_included_ranges(ranges).ok()?;
    let deadline = budget.map(|budget| Instant::now() + budget);
    let mut stop_when_late = |_: &ParseState| match deadline {
        Some(deadline) if Instant::now() >= deadline => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    };
    let options = ParseOptions::new().progress_callback(&mut stop_when_late);
    let mut chunks = RopeChunkCache::new(rope);
    let mut read = |byte_offset, _| chunks.bytes_from(byte_offset);
    parser.parse_with_options(&mut read, old, Some(options))
}

fn parser_language(language: LanguageId) -> Option<TsLanguage> {
    let function = match language {
        LanguageId::Rust => tree_sitter_rust::LANGUAGE,
        LanguageId::Go => tree_sitter_go::LANGUAGE,
        LanguageId::Python => tree_sitter_python::LANGUAGE,
        LanguageId::C => tree_sitter_c::LANGUAGE,
        LanguageId::Cpp | LanguageId::Cuda => tree_sitter_cuda::LANGUAGE,
        LanguageId::Java => tree_sitter_java::LANGUAGE,
        LanguageId::JavaScript | LanguageId::Jsx => tree_sitter_javascript::LANGUAGE,
        LanguageId::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        LanguageId::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
        LanguageId::Json => tree_sitter_json::LANGUAGE,
        LanguageId::Yaml => tree_sitter_yaml::LANGUAGE,
        LanguageId::Html => tree_sitter_html::LANGUAGE,
        LanguageId::Xml => tree_sitter_xml::LANGUAGE_XML,
        LanguageId::Css => tree_sitter_css::LANGUAGE,
        LanguageId::Toml => tree_sitter_toml_ng::LANGUAGE,
        LanguageId::Sql => tree_sitter_sequel::LANGUAGE,
        LanguageId::Bash => tree_sitter_bash::LANGUAGE,
        LanguageId::CMake => tree_sitter_cmake::LANGUAGE,
        LanguageId::Make => tree_sitter_make::LANGUAGE,
        LanguageId::Dockerfile => tree_sitter_containerfile::LANGUAGE,
        LanguageId::Lua => tree_sitter_lua::LANGUAGE,
        LanguageId::Markdown => return None,
    };
    Some(function.into())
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
