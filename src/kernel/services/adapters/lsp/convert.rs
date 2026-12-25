//! 协议里的类型和编辑器自己的类型互相转换。

use super::DocVersions;
use crate::kernel::language::LanguageId;
use crate::kernel::panel::locations::LocationItem;
use crate::kernel::panel::problems::{ProblemItem, ProblemRange, ProblemSeverity};
use crate::kernel::panel::symbols::SymbolItem;
use crate::kernel::services::ports::{
    LspCodeAction, LspCommand, LspCompletionItem, LspFoldingRange, LspHoverBlock, LspInlayHint,
    LspInsertTextFormat, LspMarkup, LspParameterLabel, LspPosition, LspPositionEncoding, LspRange,
    LspResolvedCompletion, LspResourceOp, LspServerCapabilities, LspSignatureHelpPayload,
    LspSignatureInfo, LspTextChange, LspTextEdit, LspWorkspaceEdit, LspWorkspaceFileEdit,
};
use lsp_types::PositionEncodingKind;
use rustc_hash::FxHashMap;
use serde::Serialize;
use std::path::{Path, PathBuf};

pub(super) fn position_from_lsp(position: lsp_types::Position) -> LspPosition {
    LspPosition {
        line: position.line,
        character: position.character,
    }
}

pub(super) fn position_to_lsp(position: LspPosition) -> lsp_types::Position {
    lsp_types::Position::new(position.line, position.character)
}

pub(super) fn range_from_lsp(range: lsp_types::Range) -> LspRange {
    LspRange {
        start: position_from_lsp(range.start),
        end: position_from_lsp(range.end),
    }
}

pub(super) fn range_to_lsp(range: LspRange) -> lsp_types::Range {
    lsp_types::Range::new(position_to_lsp(range.start), position_to_lsp(range.end))
}

pub(super) fn server_capabilities_from_lsp(
    caps: &lsp_types::ServerCapabilities,
) -> LspServerCapabilities {
    fn one_of_bool<T>(v: &Option<lsp_types::OneOf<bool, T>>) -> bool {
        match v {
            Some(lsp_types::OneOf::Left(enabled)) => *enabled,
            Some(lsp_types::OneOf::Right(_)) => true,
            None => false,
        }
    }

    fn hover(v: &Option<lsp_types::HoverProviderCapability>) -> bool {
        match v {
            Some(lsp_types::HoverProviderCapability::Simple(enabled)) => *enabled,
            Some(lsp_types::HoverProviderCapability::Options(_)) => true,
            None => false,
        }
    }

    fn code_action(v: &Option<lsp_types::CodeActionProviderCapability>) -> bool {
        match v {
            Some(lsp_types::CodeActionProviderCapability::Simple(enabled)) => *enabled,
            Some(lsp_types::CodeActionProviderCapability::Options(_)) => true,
            None => false,
        }
    }

    fn folding(v: &Option<lsp_types::FoldingRangeProviderCapability>) -> bool {
        match v {
            Some(lsp_types::FoldingRangeProviderCapability::Simple(enabled)) => *enabled,
            Some(_) => true,
            None => false,
        }
    }

    fn triggers(texts: Option<&Vec<String>>) -> Vec<char> {
        let single_char = |text: &String| {
            let mut chars = text.chars();
            chars.next().filter(|_| chars.next().is_none())
        };
        let mut triggers: Vec<char> = texts
            .into_iter()
            .flatten()
            .filter_map(single_char)
            .collect();
        triggers.sort_unstable();
        triggers.dedup();
        triggers
    }

    let encoding = match &caps.position_encoding {
        Some(kind) if *kind == PositionEncodingKind::UTF8 => LspPositionEncoding::Utf8,
        Some(kind) if *kind == PositionEncodingKind::UTF32 => LspPositionEncoding::Utf32,
        _ => LspPositionEncoding::Utf16,
    };
    let completion = caps.completion_provider.as_ref();
    let signature_help = caps.signature_help_provider.as_ref();

    LspServerCapabilities {
        position_encoding: encoding,
        hover: hover(&caps.hover_provider),
        definition: one_of_bool(&caps.definition_provider),
        references: one_of_bool(&caps.references_provider),
        document_symbols: one_of_bool(&caps.document_symbol_provider),
        workspace_symbols: one_of_bool(&caps.workspace_symbol_provider),
        code_action: code_action(&caps.code_action_provider),
        completion: completion.is_some(),
        signature_help: signature_help.is_some(),
        rename: one_of_bool(&caps.rename_provider),
        format: one_of_bool(&caps.document_formatting_provider),
        range_format: one_of_bool(&caps.document_range_formatting_provider),
        inlay_hints: one_of_bool(&caps.inlay_hint_provider),
        folding_range: folding(&caps.folding_range_provider),
        completion_resolve: completion.and_then(|c| c.resolve_provider) == Some(true),
        completion_triggers: triggers(completion.and_then(|c| c.trigger_characters.as_ref())),
        signature_help_triggers: triggers(
            signature_help.and_then(|help| help.trigger_characters.as_ref()),
        ),
    }
}

/// 协议里的“种类”都是从 1 开始的编号，库没有提供取出编号的办法。
fn kind_number(kind: impl Serialize) -> Option<u32> {
    let number = serde_json::to_value(kind).ok()?.as_u64()?;
    u32::try_from(number).ok()
}

pub(super) fn inlay_hints_from_lsp(hints: Vec<lsp_types::InlayHint>) -> Vec<LspInlayHint> {
    let hints = hints.into_iter().take(512).filter_map(|hint| {
        // 提示都画在行尾，参数名离开了参数就看不懂。
        if hint.kind == Some(lsp_types::InlayHintKind::PARAMETER) {
            return None;
        }
        let label = match hint.label {
            lsp_types::InlayHintLabel::String(text) => text,
            lsp_types::InlayHintLabel::LabelParts(parts) => {
                parts.into_iter().map(|part| part.value).collect()
            }
        };
        Some(LspInlayHint {
            position: position_from_lsp(hint.position),
            label: non_blank(label)?.trim().to_string(),
        })
    });
    hints.collect()
}

pub(super) fn folding_ranges(ranges: Vec<lsp_types::FoldingRange>) -> Vec<LspFoldingRange> {
    let mut ranges: Vec<_> = ranges
        .into_iter()
        .take(2048)
        .filter(|range| range.start_line < range.end_line)
        .map(|range| LspFoldingRange {
            start_line: range.start_line,
            end_line: range.end_line,
        })
        .collect();
    ranges.sort_by_key(|range| (range.start_line, range.end_line));
    ranges.dedup();
    ranges
}

pub(super) fn locations_from_lsp(locations: Vec<lsp_types::Location>) -> Vec<LocationItem> {
    let items = locations.into_iter().filter_map(|location| {
        Some(LocationItem {
            path: location.uri.to_file_path().ok()?,
            line: location.range.start.line,
            column: location.range.start.character,
        })
    });
    items.collect()
}

/// `path` 的符号；嵌套的按出现顺序摊平，层级记在 `level` 里。
pub(super) fn document_symbols(
    path: &Path,
    symbols: lsp_types::DocumentSymbolResponse,
) -> Vec<SymbolItem> {
    fn flatten(
        path: &Path,
        symbols: Vec<lsp_types::DocumentSymbol>,
        level: usize,
        items: &mut Vec<SymbolItem>,
    ) {
        for symbol in symbols {
            items.push(SymbolItem {
                name: symbol.name,
                detail: symbol.detail,
                kind: kind_number(symbol.kind).unwrap_or_default(),
                level,
                path: path.to_path_buf(),
                line: symbol.selection_range.start.line,
                column: symbol.selection_range.start.character,
            });
            flatten(path, symbol.children.unwrap_or_default(), level + 1, items);
        }
    }

    match symbols {
        lsp_types::DocumentSymbolResponse::Nested(symbols) => {
            let mut items = Vec::new();
            flatten(path, symbols, 0, &mut items);
            items
        }
        lsp_types::DocumentSymbolResponse::Flat(symbols) => symbols_from_lsp(symbols),
    }
}

pub(super) fn workspace_symbols(symbols: lsp_types::WorkspaceSymbolResponse) -> Vec<SymbolItem> {
    let symbols = match symbols {
        lsp_types::WorkspaceSymbolResponse::Flat(symbols) => return symbols_from_lsp(symbols),
        lsp_types::WorkspaceSymbolResponse::Nested(symbols) => symbols,
    };
    let items = symbols.into_iter().filter_map(|symbol| {
        let (uri, start) = match symbol.location {
            lsp_types::OneOf::Left(location) => (location.uri, location.range.start),
            lsp_types::OneOf::Right(file) => (file.uri, Default::default()),
        };
        symbol_item(symbol.name, symbol.container_name, symbol.kind, uri, start)
    });
    items.collect()
}

fn symbols_from_lsp(symbols: Vec<lsp_types::SymbolInformation>) -> Vec<SymbolItem> {
    let items = symbols.into_iter().filter_map(|symbol| {
        let lsp_types::Location { uri, range } = symbol.location;
        let container = symbol.container_name;
        symbol_item(symbol.name, container, symbol.kind, uri, range.start)
    });
    items.collect()
}

fn symbol_item(
    name: String,
    container: Option<String>,
    kind: lsp_types::SymbolKind,
    uri: lsp_types::Url,
    start: lsp_types::Position,
) -> Option<SymbolItem> {
    Some(SymbolItem {
        name,
        detail: container,
        kind: kind_number(kind).unwrap_or_default(),
        level: 0,
        path: uri.to_file_path().ok()?,
        line: start.line,
        column: start.character,
    })
}

pub(super) fn hover_blocks(hover: lsp_types::Hover) -> Vec<LspHoverBlock> {
    fn marked(value: lsp_types::MarkedString) -> LspHoverBlock {
        match value {
            lsp_types::MarkedString::String(text) => LspHoverBlock::Markdown(text),
            lsp_types::MarkedString::LanguageString(code) => LspHoverBlock::Code {
                language: non_blank(code.language),
                code: code.value,
            },
        }
    }

    match hover.contents {
        lsp_types::HoverContents::Scalar(value) => vec![marked(value)],
        lsp_types::HoverContents::Array(values) => values.into_iter().map(marked).collect(),
        lsp_types::HoverContents::Markup(markup) => vec![match markup.kind {
            lsp_types::MarkupKind::Markdown => LspHoverBlock::Markdown(markup.value),
            lsp_types::MarkupKind::PlainText => LspHoverBlock::PlainText(markup.value),
        }],
    }
}

pub(super) fn signature_help_payload(help: lsp_types::SignatureHelp) -> LspSignatureHelpPayload {
    let parameter = |parameter: lsp_types::ParameterInformation| match parameter.label {
        lsp_types::ParameterLabel::Simple(text) => LspParameterLabel::Simple(text),
        lsp_types::ParameterLabel::LabelOffsets([start, end]) => {
            LspParameterLabel::Offsets { start, end }
        }
    };
    let signature = |signature: lsp_types::SignatureInformation| LspSignatureInfo {
        label: signature.label,
        documentation: signature.documentation.and_then(markup_from_lsp),
        parameters: signature
            .parameters
            .into_iter()
            .flatten()
            .map(parameter)
            .collect(),
    };
    LspSignatureHelpPayload {
        signatures: help.signatures.into_iter().map(signature).collect(),
        active_signature: help.active_signature,
        active_parameter: help.active_parameter,
    }
}

fn markup_from_lsp(documentation: lsp_types::Documentation) -> Option<LspMarkup> {
    match documentation {
        lsp_types::Documentation::String(text) => non_blank(text).map(LspMarkup::PlainText),
        lsp_types::Documentation::MarkupContent(markup) => {
            let text = non_blank(markup.value)?;
            Some(match markup.kind {
                lsp_types::MarkupKind::Markdown => LspMarkup::Markdown(text),
                lsp_types::MarkupKind::PlainText => LspMarkup::PlainText(text),
            })
        }
    }
}

fn documentation_text(documentation: lsp_types::Documentation) -> Option<String> {
    let (LspMarkup::Markdown(text) | LspMarkup::PlainText(text)) = markup_from_lsp(documentation)?;
    Some(text.trim().to_string())
}

fn non_blank(text: String) -> Option<String> {
    (!text.trim().is_empty()).then_some(text)
}

/// 定义在哪：跳过去时光标的位置，和整段定义的范围。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DefinitionTarget {
    pub path: PathBuf,
    pub anchor: LspPosition,
    pub range: LspRange,
}

/// 有好几处定义时取第一处。
pub(super) fn definition_target(
    response: lsp_types::GotoDefinitionResponse,
) -> Option<DefinitionTarget> {
    definition_targets(response).into_iter().next()
}

pub(super) fn definition_targets(
    response: lsp_types::GotoDefinitionResponse,
) -> Vec<DefinitionTarget> {
    let target = |uri: lsp_types::Url, name: lsp_types::Range, whole: lsp_types::Range| {
        Some(DefinitionTarget {
            path: uri.to_file_path().ok()?,
            anchor: position_from_lsp(name.start),
            range: range_from_lsp(whole),
        })
    };
    let location = |at: lsp_types::Location| target(at.uri, at.range, at.range);
    match response {
        lsp_types::GotoDefinitionResponse::Scalar(at) => location(at).into_iter().collect(),
        lsp_types::GotoDefinitionResponse::Array(locations) => {
            locations.into_iter().filter_map(location).collect()
        }
        lsp_types::GotoDefinitionResponse::Link(links) => {
            let links = links.into_iter();
            let targets = links.filter_map(|link| {
                target(
                    link.target_uri,
                    link.target_selection_range,
                    link.target_range,
                )
            });
            targets.collect()
        }
    }
}

/// 补全的列表，和“列表不完整，接着打字要重新问”。
pub(super) fn completion_items(
    response: lsp_types::CompletionResponse,
) -> (Vec<LspCompletionItem>, bool) {
    let (items, is_incomplete) = match response {
        lsp_types::CompletionResponse::Array(items) => (items, false),
        lsp_types::CompletionResponse::List(list) => (list.items, list.is_incomplete),
    };
    // 有的服务器不看打了什么，全都给出来；这里不知道该留哪些，不能截断。
    let items = items.into_iter().filter_map(|mut item| {
        let label = non_blank(std::mem::take(&mut item.label))?
            .trim()
            .to_string();
        let kind = item.kind.and_then(kind_number);
        let sort_text = item.sort_text.take();
        let filter_text = item.filter_text.take();
        let data = item.data.take();
        let details = resolved_completion(item);
        Some(LspCompletionItem {
            id: LspCompletionItem::next_id(),
            kind,
            detail: details.detail,
            documentation: details.documentation,
            insert_text: details.insert_text.unwrap_or_else(|| label.clone()),
            insert_text_format: details.insert_text_format.unwrap_or_default(),
            replace_range: details.replace_range,
            sort_text,
            filter_text,
            additional_text_edits: details.additional_text_edits,
            command: details.command,
            data,
            label,
        })
    });
    (items.collect(), is_incomplete)
}

pub(super) fn resolved_completion(item: lsp_types::CompletionItem) -> LspResolvedCompletion {
    let (insert_text, replace_range) = match item.text_edit {
        Some(lsp_types::CompletionTextEdit::Edit(edit)) => (Some(edit.new_text), Some(edit.range)),
        Some(lsp_types::CompletionTextEdit::InsertAndReplace(edit)) => {
            (Some(edit.new_text), Some(edit.replace))
        }
        None => (item.insert_text, None),
    };
    let insert_text_format = match item.insert_text_format {
        Some(lsp_types::InsertTextFormat::SNIPPET) => LspInsertTextFormat::Snippet,
        _ => LspInsertTextFormat::PlainText,
    };
    LspResolvedCompletion {
        detail: item.detail.and_then(non_blank),
        documentation: item.documentation.and_then(documentation_text),
        // 没有给要插入的文字，格式也就不算数。
        insert_text_format: insert_text.is_some().then_some(insert_text_format),
        insert_text,
        replace_range: replace_range.map(range_from_lsp),
        additional_text_edits: text_edits_from_lsp(item.additional_text_edits.unwrap_or_default()),
        command: item.command.map(command_from_lsp),
    }
}

/// 取补全项的详情时，要把它原样交还给服务器。
pub(super) fn completion_item_to_lsp(item: &LspCompletionItem) -> lsp_types::CompletionItem {
    let kind = item
        .kind
        .and_then(|kind| serde_json::from_value(kind.into()).ok());
    lsp_types::CompletionItem {
        label: item.label.clone(),
        detail: item.detail.clone(),
        kind,
        sort_text: item.sort_text.clone(),
        filter_text: item.filter_text.clone(),
        insert_text: Some(item.insert_text.clone()),
        insert_text_format: Some(match item.insert_text_format {
            LspInsertTextFormat::PlainText => lsp_types::InsertTextFormat::PLAIN_TEXT,
            LspInsertTextFormat::Snippet => lsp_types::InsertTextFormat::SNIPPET,
        }),
        text_edit: item.replace_range.map(|range| {
            lsp_types::CompletionTextEdit::Edit(lsp_types::TextEdit {
                range: range_to_lsp(range),
                new_text: item.insert_text.clone(),
            })
        }),
        data: item.data.clone(),
        ..Default::default()
    }
}

pub(super) fn code_actions_from_lsp(
    items: Vec<lsp_types::CodeActionOrCommand>,
    encoding: LspPositionEncoding,
    versions: &DocVersions,
) -> Vec<LspCodeAction> {
    let actions = items.into_iter().take(200).filter_map(|item| match item {
        lsp_types::CodeActionOrCommand::Command(command) => Some(LspCodeAction {
            title: command.title.clone(),
            kind: None,
            is_preferred: false,
            edit: None,
            command: Some(command_from_lsp(command)),
        }),
        lsp_types::CodeActionOrCommand::CodeAction(action) => {
            action.disabled.is_none().then(|| LspCodeAction {
                title: action.title,
                kind: action.kind.map(|kind| kind.as_str().to_string()),
                is_preferred: action.is_preferred.unwrap_or(false),
                edit: action
                    .edit
                    .map(|edit| edit_asked_at(edit, encoding, versions)),
                command: action.command.map(command_from_lsp),
            })
        }
    });
    actions.collect()
}

fn command_from_lsp(command: lsp_types::Command) -> LspCommand {
    LspCommand {
        command: command.command,
        arguments: command.arguments.unwrap_or_default(),
    }
}

pub(super) fn text_edits_from_lsp(edits: Vec<lsp_types::TextEdit>) -> Vec<LspTextEdit> {
    let edits = edits.into_iter().map(|edit| LspTextEdit {
        range: range_from_lsp(edit.range),
        new_text: edit.new_text,
    });
    edits.collect()
}

/// 我们问来的改动；`versions` 是问的时候各个文件的版本。
pub(super) fn edit_asked_at(
    edit: lsp_types::WorkspaceEdit,
    encoding: LspPositionEncoding,
    versions: &DocVersions,
) -> LspWorkspaceEdit {
    let mut edit = workspace_edit_from_lsp(edit, encoding);
    for change in &mut edit.changes {
        change.version = versions.get(&change.path).copied();
    }
    edit
}

pub(super) fn workspace_edit_from_lsp(
    edit: lsp_types::WorkspaceEdit,
    encoding: LspPositionEncoding,
) -> LspWorkspaceEdit {
    let mut by_path: FxHashMap<PathBuf, (Option<u64>, Vec<LspTextEdit>)> = FxHashMap::default();
    let mut add_edits = |uri: lsp_types::Url, version, edits: Vec<lsp_types::TextEdit>| {
        if let (Ok(path), false) = (uri.to_file_path(), edits.is_empty()) {
            let of_path = by_path.entry(path).or_insert((version, Vec::new()));
            of_path.1.extend(text_edits_from_lsp(edits));
        }
    };
    let mut add_document = |document: lsp_types::TextDocumentEdit| {
        let edits = document.edits.into_iter().map(|edit| match edit {
            lsp_types::OneOf::Left(edit) => edit,
            lsp_types::OneOf::Right(edit) => edit.text_edit,
        });
        let lsp_types::OptionalVersionedTextDocumentIdentifier { uri, version } =
            document.text_document;
        // 有的服务器不知道版本时填 0。
        let version = version.and_then(|version| u64::try_from(version).ok());
        add_edits(uri, version.filter(|version| *version > 0), edits.collect());
    };

    let mut resource_ops = Vec::new();
    match edit.document_changes {
        Some(lsp_types::DocumentChanges::Edits(documents)) => {
            documents.into_iter().for_each(&mut add_document);
        }
        Some(lsp_types::DocumentChanges::Operations(operations)) => {
            for operation in operations {
                match operation {
                    lsp_types::DocumentChangeOperation::Edit(document) => add_document(document),
                    lsp_types::DocumentChangeOperation::Op(op) => {
                        resource_ops.extend(resource_op_from_lsp(op));
                    }
                }
            }
        }
        // 两种写法只会用一种；都给了就以上面的为准，不然会改两遍。
        None => {
            for (uri, edits) in edit.changes.unwrap_or_default() {
                add_edits(uri, None, edits);
            }
        }
    }

    let changes = by_path
        .into_iter()
        .map(|(path, (version, edits))| LspWorkspaceFileEdit {
            path,
            version,
            edits,
        });
    LspWorkspaceEdit {
        changes: changes.collect(),
        resource_ops,
        encoding,
    }
}

fn resource_op_from_lsp(op: lsp_types::ResourceOp) -> Option<LspResourceOp> {
    Some(match op {
        lsp_types::ResourceOp::Create(create) => {
            let options = create.options;
            LspResourceOp::CreateFile {
                path: create.uri.to_file_path().ok()?,
                overwrite: options.as_ref().and_then(|o| o.overwrite) == Some(true),
                ignore_if_exists: options.and_then(|o| o.ignore_if_exists) == Some(true),
            }
        }
        lsp_types::ResourceOp::Rename(rename) => {
            let options = rename.options;
            LspResourceOp::RenameFile {
                old_path: rename.old_uri.to_file_path().ok()?,
                new_path: rename.new_uri.to_file_path().ok()?,
                overwrite: options.as_ref().and_then(|o| o.overwrite) == Some(true),
                ignore_if_exists: options.and_then(|o| o.ignore_if_exists) == Some(true),
            }
        }
        lsp_types::ResourceOp::Delete(delete) => {
            let options = delete.options;
            LspResourceOp::DeleteFile {
                path: delete.uri.to_file_path().ok()?,
                recursive: options.as_ref().and_then(|o| o.recursive) == Some(true),
                ignore_if_not_exists: options.and_then(|o| o.ignore_if_not_exists) == Some(true),
            }
        }
    })
}

pub(super) fn diagnostics_from_params(
    params: lsp_types::PublishDiagnosticsParams,
) -> Option<(PathBuf, Vec<ProblemItem>)> {
    let path = params.uri.to_file_path().ok()?;
    let items = params
        .diagnostics
        .into_iter()
        .map(|diagnostic| ProblemItem {
            path: path.clone(),
            range: ProblemRange {
                start_line: diagnostic.range.start.line,
                start_col: diagnostic.range.start.character,
                end_line: diagnostic.range.end.line,
                end_col: diagnostic.range.end.character,
            },
            severity: match diagnostic.severity {
                Some(lsp_types::DiagnosticSeverity::ERROR) => ProblemSeverity::Error,
                Some(lsp_types::DiagnosticSeverity::WARNING) => ProblemSeverity::Warning,
                Some(lsp_types::DiagnosticSeverity::HINT) => ProblemSeverity::Hint,
                _ => ProblemSeverity::Information,
            },
            message: diagnostic.message,
            source: diagnostic.source,
        });
    let items = items.collect();
    Some((path, items))
}

pub(super) fn text_change_event(
    change: LspTextChange,
) -> lsp_types::TextDocumentContentChangeEvent {
    lsp_types::TextDocumentContentChangeEvent {
        range: change.range.map(range_to_lsp),
        range_length: None,
        text: change.text,
    }
}

pub(super) fn lsp_version(version: u64) -> i32 {
    i32::try_from(version).unwrap_or(i32::MAX)
}

pub(super) fn path_to_url(path: &Path) -> Option<lsp_types::Url> {
    lsp_types::Url::from_file_path(path).ok()
}

pub(super) fn workspace_folder(root: &Path) -> Option<lsp_types::WorkspaceFolder> {
    let name = root.file_name().and_then(|name| name.to_str());
    Some(lsp_types::WorkspaceFolder {
        uri: path_to_url(root)?,
        name: name.unwrap_or("workspace").to_string(),
    })
}

pub(super) fn client_capabilities() -> lsp_types::ClientCapabilities {
    let hover = lsp_types::HoverClientCapabilities {
        dynamic_registration: Some(false),
        content_format: Some(vec![
            lsp_types::MarkupKind::Markdown,
            lsp_types::MarkupKind::PlainText,
        ]),
    };

    let completion = lsp_types::CompletionClientCapabilities {
        completion_item: Some(lsp_types::CompletionItemCapability {
            snippet_support: Some(true),
            // 说明和自动加的 import 可以晚点再给。`detail` 每一行都要显示，不能晚。
            resolve_support: Some(lsp_types::CompletionItemCapabilityResolveSupport {
                properties: vec!["documentation".into(), "additionalTextEdits".into()],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    // 不声明的话，服务器只会给命令，rust-analyzer 干脆什么都不给。
    let code_action = lsp_types::CodeActionClientCapabilities {
        code_action_literal_support: Some(lsp_types::CodeActionLiteralSupport {
            code_action_kind: lsp_types::CodeActionKindLiteralSupport {
                value_set: [
                    "quickfix",
                    "refactor",
                    "refactor.extract",
                    "refactor.inline",
                    "refactor.rewrite",
                    "source",
                    "source.organizeImports",
                ]
                .map(String::from)
                .to_vec(),
            },
        }),
        is_preferred_support: Some(true),
        ..Default::default()
    };
    let workspace_edit = lsp_types::WorkspaceEditClientCapabilities {
        document_changes: Some(true),
        resource_operations: Some(vec![
            lsp_types::ResourceOperationKind::Create,
            lsp_types::ResourceOperationKind::Rename,
            lsp_types::ResourceOperationKind::Delete,
        ]),
        ..Default::default()
    };

    let signature_help = lsp_types::SignatureHelpClientCapabilities {
        context_support: Some(true),
        ..Default::default()
    };
    let definition = lsp_types::GotoCapability {
        dynamic_registration: Some(false),
        link_support: Some(true),
    };
    let implementation = lsp_types::GotoCapability {
        dynamic_registration: Some(false),
        link_support: Some(true),
    };

    let document_symbol = lsp_types::DocumentSymbolClientCapabilities {
        hierarchical_document_symbol_support: Some(true),
        ..Default::default()
    };

    let workspace_symbol = lsp_types::WorkspaceSymbolClientCapabilities::default();
    let inlay_hint = lsp_types::InlayHintClientCapabilities {
        dynamic_registration: Some(false),
        resolve_support: None,
    };
    let general = lsp_types::GeneralClientCapabilities {
        position_encodings: Some(vec![
            lsp_types::PositionEncodingKind::UTF16,
            lsp_types::PositionEncodingKind::UTF8,
            lsp_types::PositionEncodingKind::UTF32,
        ]),
        ..Default::default()
    };

    lsp_types::ClientCapabilities {
        workspace: Some(lsp_types::WorkspaceClientCapabilities {
            apply_edit: Some(true),
            workspace_edit: Some(workspace_edit),
            configuration: Some(true),
            symbol: Some(workspace_symbol),
            ..Default::default()
        }),
        text_document: Some(lsp_types::TextDocumentClientCapabilities {
            hover: Some(hover),
            definition: Some(definition),
            implementation: Some(implementation),
            completion: Some(completion),
            code_action: Some(code_action),
            signature_help: Some(signature_help),
            document_symbol: Some(document_symbol),
            inlay_hint: Some(inlay_hint),
            ..Default::default()
        }),
        // 不声明的话，服务器不会上报索引、检查等后台任务的进度。
        window: Some(lsp_types::WindowClientCapabilities {
            work_done_progress: Some(true),
            ..Default::default()
        }),
        general: Some(general),
        // rust-analyzer 会说工程加载完了没有，没加载完时答“没有”不算数。
        experimental: Some(serde_json::json!({ "serverStatusNotification": true })),
    }
}

pub(super) fn language_id_for_path(path: &Path) -> &'static str {
    LanguageId::from_path(path)
        .map(LanguageId::language_id)
        .unwrap_or("plaintext")
}
