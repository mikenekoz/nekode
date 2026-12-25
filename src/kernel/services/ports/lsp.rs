//! LSP data contracts used across kernel + adapters.

use ropey::{Rope, RopeSlice};
use serde_json::Value;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LspServerKind {
    RustAnalyzer,
    Gopls,
    /// ty，没装时是 pyright，见 `launch_plan`。
    Python,
    TypeScriptLanguageServer,
    Clangd,
    Jdtls,
}

impl LspServerKind {
    /// 悬停时把定义整理成说明，见 [`crate::kernel::symbol_card`]。别的服务器还只是照抄定义。
    pub fn explains_symbols(self) -> bool {
        matches!(
            self,
            Self::RustAnalyzer | Self::Gopls | Self::Clangd | Self::Python
        )
    }

    pub const ALL: [Self; 6] = [
        Self::RustAnalyzer,
        Self::Gopls,
        Self::Python,
        Self::TypeScriptLanguageServer,
        Self::Clangd,
        Self::Jdtls,
    ];

    /// 界面上显示的短名。Python 的要看实际启动的是哪个，见 [`Self::name_of_command`]。
    pub fn name(self) -> &'static str {
        match self {
            Self::RustAnalyzer => "rust-analyzer",
            Self::Gopls => "gopls",
            Self::Python => "ty",
            Self::TypeScriptLanguageServer => "tsls",
            Self::Clangd => "clangd",
            Self::Jdtls => "jdtls",
        }
    }

    /// 用 `command` 启动的服务器叫什么。
    pub fn name_of_command(self, command: &str) -> &'static str {
        let program = Path::new(command).file_stem().unwrap_or_default();
        match self {
            Self::Python if program.to_string_lossy().contains("pyright") => "pyright",
            _ => self.name(),
        }
    }

    pub fn from_settings_key(key: &str) -> Option<Self> {
        let key = key.trim().to_ascii_lowercase();
        match key.as_str() {
            // Rust
            "rust-analyzer" | "rust_analyzer" | "ra" | "rust" => Some(Self::RustAnalyzer),
            // Go
            "gopls" | "go" => Some(Self::Gopls),
            // Python
            "ty" | "pyright" | "pyright-langserver" | "python" => Some(Self::Python),
            // JS/TS
            "typescript-language-server"
            | "typescript_language_server"
            | "tsls"
            | "typescript"
            | "javascript"
            | "js"
            | "ts" => Some(Self::TypeScriptLanguageServer),
            // C/C++
            "clangd" | "c" | "cpp" | "c++" => Some(Self::Clangd),
            // Java
            "jdtls" | "java" => Some(Self::Jdtls),
            _ => None,
        }
    }
}

/// Identifies one LSP client (and its capability set) by `(server kind, root)`.
///
/// `root` is part of the key so a monorepo with multiple project roots gets one
/// client per root rather than all files sharing a single server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LspClientKey {
    pub server: LspServerKind,
    pub root: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LspPositionEncoding {
    Utf8,
    #[default]
    Utf16,
    Utf32,
}

impl LspPositionEncoding {
    /// 一个字符占几个编码单元。
    pub fn units(self, ch: char) -> u32 {
        match self {
            Self::Utf8 => ch.len_utf8() as u32,
            Self::Utf16 => ch.len_utf16() as u32,
            Self::Utf32 => 1,
        }
    }
}

// 行内位置 ↔ LSP 列的纯换算。只依赖 ropey + `LspPositionEncoding`，无任何策略，
// 故安置在 ports 层供 adapter / store / app 三侧共消费，杜绝逐字节复制各自漂移。

/// 一行（不含行尾 `\n` / `\r\n`）的字符数。
pub fn line_len_chars(line: RopeSlice<'_>) -> usize {
    let mut len = 0usize;
    let mut it = line.chars().peekable();
    while let Some(ch) = it.next() {
        if ch == '\n' {
            break;
        }
        if ch == '\r' && matches!(it.peek(), Some('\n')) {
            break;
        }
        len += 1;
    }
    len
}

/// 把 LSP 列（按 `encoding` 计的编码单元数）换算成行内字符偏移。
pub fn lsp_col_to_char_offset_in_line(
    line: RopeSlice<'_>,
    col: u32,
    encoding: LspPositionEncoding,
) -> usize {
    let mut units = 0u32;
    let mut chars = 0usize;
    let mut it = line.chars().peekable();
    while let Some(ch) = it.next() {
        if ch == '\n' {
            break;
        }
        if ch == '\r' && matches!(it.peek(), Some('\n')) {
            break;
        }
        let next = units + encoding.units(ch);
        if next > col {
            break;
        }
        units = next;
        chars += 1;
    }
    chars
}

/// 把行内字符偏移换算成 LSP 列（按 `encoding` 计的编码单元数），即上者的逆。
pub fn column_for_chars(
    line: RopeSlice<'_>,
    col_chars: usize,
    encoding: LspPositionEncoding,
) -> u32 {
    line.chars()
        .take(col_chars)
        .map(|ch| encoding.units(ch))
        .sum()
}

/// 文档里第 `char_offset` 个字符的 LSP 位置。
pub fn position_at_char(
    rope: &Rope,
    char_offset: usize,
    encoding: LspPositionEncoding,
) -> LspPosition {
    let char_offset = char_offset.min(rope.len_chars());
    let line = rope.char_to_line(char_offset);
    let col_chars = char_offset - rope.line_to_char(line);
    LspPosition {
        line: line as u32,
        character: column_for_chars(rope.line(line), col_chars, encoding),
    }
}

/// 上者的逆。列超出时落到行尾，行超出时落到文档末尾（服务器常用“最后一行的下一行”表示末尾）。
pub fn char_at_position(
    rope: &Rope,
    position: LspPosition,
    encoding: LspPositionEncoding,
) -> usize {
    let line = position.line as usize;
    if line >= rope.len_lines() {
        return rope.len_chars();
    }
    rope.line_to_char(line)
        + lsp_col_to_char_offset_in_line(rope.line(line), position.character, encoding)
}

/// 换算成字符偏移，从前到后排列；同一处的多个插入保持服务器给出的顺序。
/// 重叠的没法两个都改，留下前面的。
pub fn char_edits(
    rope: &Rope,
    edits: &[LspTextEdit],
    encoding: LspPositionEncoding,
) -> Vec<(Range<usize>, String)> {
    let mut ordered: Vec<&LspTextEdit> = edits.iter().collect();
    ordered.sort_by_key(|edit| edit.range);
    let mut done = 0;
    let edits = ordered.into_iter().filter_map(|edit| {
        let start = char_at_position(rope, edit.range.start, encoding);
        let end = char_at_position(rope, edit.range.end, encoding).max(start);
        if start < done {
            return None;
        }
        done = end;
        Some((start..end, edit.new_text.clone()))
    });
    edits.collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LspPosition {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LspRange {
    pub start: LspPosition,
    pub end: LspPosition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspMarkup {
    Markdown(String),
    PlainText(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspParameterLabel {
    Simple(String),
    Offsets { start: u32, end: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspSignatureInfo {
    pub label: String,
    pub documentation: Option<LspMarkup>,
    pub parameters: Vec<LspParameterLabel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LspSignatureHelpPayload {
    pub signatures: Vec<LspSignatureInfo>,
    pub active_signature: Option<u32>,
    pub active_parameter: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspHoverBlock {
    Markdown(String),
    Code {
        language: Option<String>,
        code: String,
    },
    PlainText(String),
}

#[derive(Debug, Clone)]
pub struct LspTextChange {
    pub range: Option<LspRange>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LspTextEdit {
    pub range: LspRange,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LspWorkspaceFileEdit {
    pub path: PathBuf,
    /// 位置是照着打开着的哪个版本算的；没有就是不知道，或者当时没打开。
    pub version: Option<u64>,
    pub edits: Vec<LspTextEdit>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LspResourceOp {
    CreateFile {
        path: PathBuf,
        overwrite: bool,
        ignore_if_exists: bool,
    },
    RenameFile {
        old_path: PathBuf,
        new_path: PathBuf,
        overwrite: bool,
        ignore_if_exists: bool,
    },
    DeleteFile {
        path: PathBuf,
        recursive: bool,
        ignore_if_not_exists: bool,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LspWorkspaceEdit {
    pub changes: Vec<LspWorkspaceFileEdit>,
    pub resource_ops: Vec<LspResourceOp>,
    /// 给出这些改动的服务器怎么数列。
    pub encoding: LspPositionEncoding,
}

impl LspWorkspaceEdit {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.resource_ops.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct LspInlayHint {
    pub position: LspPosition,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LspFoldingRange {
    pub start_line: u32,
    pub end_line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LspInsertTextFormat {
    #[default]
    PlainText,
    Snippet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LspCompletionTriggerKind {
    #[default]
    Invoked,
    TriggerCharacter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LspCompletionTriggerContext {
    pub kind: LspCompletionTriggerKind,
    pub character: Option<char>,
}

impl LspCompletionTriggerContext {
    pub fn invoked() -> Self {
        Self {
            kind: LspCompletionTriggerKind::Invoked,
            character: None,
        }
    }

    pub fn trigger_character(character: char) -> Self {
        Self {
            kind: LspCompletionTriggerKind::TriggerCharacter,
            character: Some(character),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LspCompletionItem {
    pub id: u64,
    pub label: String,
    pub detail: Option<String>,
    pub kind: Option<u32>,
    pub documentation: Option<String>,
    pub insert_text: String,
    pub insert_text_format: LspInsertTextFormat,
    pub replace_range: Option<LspRange>,
    pub sort_text: Option<String>,
    pub filter_text: Option<String>,
    pub additional_text_edits: Vec<LspTextEdit>,
    pub command: Option<LspCommand>,
    pub data: Option<Value>,
}

/// 补全项的详情，要另外向服务器取。
#[derive(Debug, Clone, Default)]
pub struct LspResolvedCompletion {
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub insert_text: Option<String>,
    pub insert_text_format: Option<LspInsertTextFormat>,
    pub replace_range: Option<LspRange>,
    pub additional_text_edits: Vec<LspTextEdit>,
    pub command: Option<LspCommand>,
}

impl LspCompletionItem {
    /// 每一项的编号都不同，旧列表迟到的详情不会落到新列表的某一项上。
    pub fn next_id() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// 并入详情；没给的部分保持原样。
    pub fn apply_resolved(&mut self, resolved: LspResolvedCompletion) {
        // `data` 是取详情用的凭据，用过就不需要了。
        self.data = None;
        self.detail = resolved.detail.or(self.detail.take());
        self.documentation = resolved.documentation.or(self.documentation.take());
        if let Some(text) = resolved.insert_text {
            self.insert_text = text;
        }
        if let Some(format) = resolved.insert_text_format {
            self.insert_text_format = format;
        }
        self.replace_range = resolved.replace_range.or(self.replace_range);
        if self.additional_text_edits.is_empty() {
            self.additional_text_edits = resolved.additional_text_edits;
        }
        self.command = self.command.take().or(resolved.command);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LspCommand {
    pub command: String,
    pub arguments: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LspCodeAction {
    pub title: String,
    pub kind: Option<String>,
    pub is_preferred: bool,
    pub edit: Option<LspWorkspaceEdit>,
    pub command: Option<LspCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LspServerCapabilities {
    pub position_encoding: LspPositionEncoding,
    pub hover: bool,
    pub definition: bool,
    pub references: bool,
    pub document_symbols: bool,
    pub workspace_symbols: bool,
    pub code_action: bool,
    pub completion: bool,
    pub signature_help: bool,
    pub rename: bool,
    pub format: bool,
    pub range_format: bool,
    pub inlay_hints: bool,
    pub folding_range: bool,
    pub completion_resolve: bool,
    pub completion_triggers: Vec<char>,
    pub signature_help_triggers: Vec<char>,
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/ports/lsp.rs"]
mod tests;
