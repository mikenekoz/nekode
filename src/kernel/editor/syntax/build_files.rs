//! CMake、Makefile 和 Dockerfile。

use super::util::{node_is_field, node_text, NodePath};
use super::HighlightKind;
use ropey::Rope;

pub(super) fn classify_cmake(node: NodePath<'_, '_>, rope: &Rope) -> Option<HighlightKind> {
    match node.kind() {
        "identifier" => Some(HighlightKind::Function),
        "variable_ref" => Some(HighlightKind::Variable),
        "unquoted_argument" => classify_cmake_word(&node_text(rope, *node)?),
        "if" | "elseif" | "else" | "endif" | "foreach" | "endforeach" | "while" | "endwhile" => {
            Some(HighlightKind::KeywordControl)
        }
        "function" | "endfunction" | "macro" | "endmacro" | "block" | "endblock" => {
            Some(HighlightKind::Keyword)
        }
        _ => None,
    }
}

fn classify_cmake_word(word: &str) -> Option<HighlightKind> {
    let is_operator = matches!(
        word,
        "NOT"
            | "AND"
            | "OR"
            | "DEFINED"
            | "EXISTS"
            | "TARGET"
            | "MATCHES"
            | "EQUAL"
            | "LESS"
            | "GREATER"
            | "IN_LIST"
    ) || word.starts_with("STR")
        || word.starts_with("VERSION_");
    if is_operator {
        return Some(HighlightKind::KeywordOperator);
    }
    let is_number = word
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.');
    let is_upper = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_';
    let is_option = word.bytes().all(is_upper);
    match word {
        "ON" | "OFF" | "TRUE" | "FALSE" => Some(HighlightKind::Boolean),
        _ if is_number => Some(HighlightKind::Number),
        _ if is_option => Some(HighlightKind::Constant),
        _ => None,
    }
}

pub(super) fn classify_make(node: NodePath<'_, '_>) -> Option<HighlightKind> {
    let parent = node.parent();
    let is = |field: &str| parent.is_some_and(|parent| node_is_field(parent, field, node));
    match node.kind() {
        "variable_reference" | "substitution_reference" | "automatic_variable" => {
            Some(HighlightKind::Variable)
        }
        "word" => match parent?.kind() {
            "targets" => Some(HighlightKind::Function),
            "variable_assignment" | "define_directive" if is("name") => {
                Some(HighlightKind::Variable)
            }
            _ => None,
        },
        "ifeq" | "ifneq" | "ifdef" | "ifndef" | "else" | "endif" => {
            Some(HighlightKind::KeywordControl)
        }
        "include" | "sinclude" | "-include" | "define" | "endef" | "export" | "unexport"
        | "override" | "undefine" | "private" | "vpath" => Some(HighlightKind::Keyword),
        _ if !node.is_named() && is("function") => Some(HighlightKind::Function),
        _ => None,
    }
}

pub(super) fn classify_dockerfile(node: NodePath<'_, '_>) -> Option<HighlightKind> {
    let parent = node.parent()?;
    match node.kind() {
        "image_name" | "image_alias" => Some(HighlightKind::Type),
        "expansion" => Some(HighlightKind::Variable),
        "param" | "mount_param" => Some(HighlightKind::Attribute),
        "expose_port" => Some(HighlightKind::Number),
        "unquoted_string" if node_is_field(parent, "name", node) => Some(HighlightKind::Variable),
        // 指令的名字：`FROM`、`RUN`。
        _ if !node.is_named() && parent.kind().ends_with("_instruction") => {
            let is_word = node.kind().bytes().all(|byte| byte.is_ascii_alphabetic());
            is_word.then_some(HighlightKind::Keyword)
        }
        _ => None,
    }
}
