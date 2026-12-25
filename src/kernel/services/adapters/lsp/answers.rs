//! 服务器的答复变成要派发的动作。

use super::convert::{
    code_actions_from_lsp, completion_items, definition_target, definition_targets,
    document_symbols, edit_asked_at, folding_ranges, hover_blocks, inlay_hints_from_lsp,
    language_id_for_path, locations_from_lsp, resolved_completion, signature_help_payload,
    text_edits_from_lsp, workspace_symbols, DefinitionTarget,
};
use super::definition_preview::definition_window;
use super::description::tidy;
use super::reader::parse;
use super::requests::LspRequestKind;
use super::symbol_card::HoverOrigin;
use crate::core::Command;
use crate::kernel::services::ports::{
    LspHoverBlock, LspPositionEncoding, LspWorkspaceEdit, LspWorkspaceFileEdit,
};
use crate::kernel::state::HoverSection;
use crate::kernel::Action;
use serde_json::Value;

/// 请求出错时 `result` 是 `Null`，和“什么都没有”一样处理：该清空的清空，用户在等的说一声没有。
/// `encoding` 是这个服务器怎么数列。
pub(super) fn action_for(
    kind: LspRequestKind,
    result: Value,
    encoding: LspPositionEncoding,
) -> Option<Action> {
    let result = Some(result);
    Some(match kind {
        LspRequestKind::Hover { session, origin } => {
            let blocks = parse(result).map(hover_blocks).unwrap_or_default();
            Action::LspHover {
                session,
                section: HoverSection::Description,
                blocks: match origin {
                    Some(origin) => tidy(origin.server, &origin.word(encoding), blocks),
                    None => blocks,
                },
            }
        }
        LspRequestKind::HoverImplementation {
            session,
            max_lines,
            origin,
            defined,
        } => {
            let targets = parse(result).map(definition_targets).unwrap_or_default();
            let mut targets = targets.into_iter();
            let is_other = |target: &DefinitionTarget| {
                defined.as_ref() != Some(&(target.path.clone(), target.anchor.line))
            };
            let source = targets.find(is_other).and_then(|target| {
                source_preview("Implementation", target, max_lines, origin.as_deref())
            });
            Action::LspHover {
                session,
                section: HoverSection::Implementation,
                blocks: source.unwrap_or_default(),
            }
        }
        LspRequestKind::HoverDefinition { session, max_lines } => Action::LspHover {
            session,
            section: HoverSection::Definition,
            blocks: parse(result)
                .and_then(definition_target)
                .and_then(|target| source_preview("Definition", target, max_lines, None))
                .unwrap_or_default(),
        },
        LspRequestKind::HoverSymbol { origin } => {
            let target = parse(result).and_then(definition_target)?;
            let (card, questions) = origin.card(&target, encoding);
            Action::LspHoverCard {
                session: origin.session,
                path: origin.path.clone(),
                card,
                questions,
            }
        }
        LspRequestKind::HoverType { origin, order } => {
            let targets = parse(result).map(definition_targets).unwrap_or_default();
            let notes = targets.iter();
            let notes = notes.filter_map(|target| origin.type_note(target, encoding));
            Action::LspHoverTypes {
                session: origin.session,
                order,
                notes: notes.collect(),
            }
        }
        LspRequestKind::HoverUsages {
            origin, defined, ..
        } => {
            let mut found = parse(result).map(locations_from_lsp).unwrap_or_default();
            found.retain(|item| defined.as_ref() != Some(&(item.path.clone(), item.line)));
            Action::LspHoverUsages {
                session: origin.session,
                usages: origin.usages(found),
            }
        }
        LspRequestKind::Definition => match parse(result).and_then(definition_target) {
            Some(DefinitionTarget { path, anchor, .. }) => Action::LspDefinition {
                path,
                line: anchor.line,
                column: anchor.character,
            },
            None => notice("No definition found"),
        },
        LspRequestKind::References => Action::LspReferences {
            items: parse(result).map(locations_from_lsp).unwrap_or_default(),
        },
        LspRequestKind::DocumentSymbols { path } => Action::LspSymbols {
            items: parse(result)
                .map(|symbols| document_symbols(&path, symbols))
                .unwrap_or_default(),
        },
        LspRequestKind::WorkspaceSymbols => Action::LspWorkspaceSymbols {
            items: parse(result).map(workspace_symbols).unwrap_or_default(),
        },
        LspRequestKind::CodeAction { versions } => Action::LspCodeActions {
            items: parse(result)
                .map(|items| code_actions_from_lsp(items, encoding, &versions))
                .unwrap_or_default(),
        },
        LspRequestKind::Completion => {
            let (items, is_incomplete) = parse(result).map(completion_items).unwrap_or_default();
            Action::LspCompletion {
                items,
                is_incomplete,
            }
        }
        LspRequestKind::CompletionResolve { item_id } => Action::LspCompletionResolved {
            id: item_id,
            resolved: Box::new(resolved_completion(parse(result)?)),
        },
        LspRequestKind::InlayHints {
            path,
            version,
            range,
        } => Action::LspInlayHints {
            path,
            version,
            range,
            hints: inlay_hints_from_lsp(parse(result)?),
        },
        LspRequestKind::FoldingRange { path, version } => Action::LspFoldingRanges {
            path,
            version,
            ranges: parse(result).map(folding_ranges).unwrap_or_default(),
        },
        LspRequestKind::SignatureHelp => Action::LspSignatureHelp {
            payload: parse(result)
                .map(signature_help_payload)
                .unwrap_or_default(),
        },
        LspRequestKind::Rename { versions } => parse(result)
            .map(|edit| edit_asked_at(edit, encoding, &versions))
            .and_then(apply_edit)
            .unwrap_or_else(|| notice("Nothing to rename here")),
        LspRequestKind::Format { path, version } => {
            let edits = parse(result).map(text_edits_from_lsp).unwrap_or_default();
            let changes = match edits.is_empty() {
                true => Vec::new(),
                false => vec![LspWorkspaceFileEdit {
                    path,
                    version,
                    edits,
                }],
            };
            apply_edit(LspWorkspaceEdit {
                changes,
                encoding,
                ..Default::default()
            })
            .unwrap_or_else(|| notice("Nothing to format"))
        }
        LspRequestKind::ExecuteCommand | LspRequestKind::Shutdown => return None,
    })
}

/// 问到一半文件又改了时，哪些问题要按新的内容再问一遍。
/// 行内提示和折叠范围不在内：文件一改就已经排着下一次了。
pub(super) fn command_to_ask_again(kind: &LspRequestKind) -> Option<Command> {
    match kind {
        LspRequestKind::Completion => Some(Command::LspCompletion),
        LspRequestKind::SignatureHelp => Some(Command::LspSignatureHelp),
        _ => None,
    }
}

/// 服务器还在加载工程，答不上来时，哪些问题要等它加载好了再问。
pub(super) fn command_to_ask_later(kind: &LspRequestKind) -> Option<Command> {
    match kind {
        LspRequestKind::Definition => Some(Command::LspDefinition),
        LspRequestKind::References => Some(Command::LspReferences),
        _ => None,
    }
}

fn notice(text: &str) -> Action {
    Action::ShowNotice(text.to_string())
}

fn apply_edit(edit: LspWorkspaceEdit) -> Option<Action> {
    (!edit.is_empty()).then_some(Action::LspApplyWorkspaceEdit { edit })
}

/// 标题和那段源码；读不到文件时为空。
fn source_preview(
    label: &str,
    target: DefinitionTarget,
    max_lines: usize,
    origin: Option<&HoverOrigin>,
) -> Option<Vec<LspHoverBlock>> {
    let content = std::fs::read_to_string(&target.path).ok()?;
    let lines = content.lines().collect::<Vec<_>>();
    let (start, end) = definition_window(&lines, target.range, max_lines)?;
    let code = lines[start..=end].join("\n").trim_end().to_string();
    if code.trim().is_empty() {
        return None;
    }
    let place = match origin {
        Some(origin) => origin.place(&target.path, start as u32),
        None => format!("{}:{}", target.path.display(), start + 1),
    };
    Some(vec![
        LspHoverBlock::PlainText(format!("{label}: {place}")),
        LspHoverBlock::Code {
            language: Some(language_id_for_path(&target.path).to_string()),
            code,
        },
    ])
}
