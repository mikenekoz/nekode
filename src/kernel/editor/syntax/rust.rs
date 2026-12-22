use super::util::{node_is_field, NodePath};
use super::HighlightKind;
use ropey::Rope;

pub(super) fn classify(node: NodePath<'_, '_>, rope: &Rope) -> Option<HighlightKind> {
    let parent = node.parent().map_or("", |parent| parent.kind());
    match node.kind() {
        // 只有名字和感叹号是宏的颜色，括号里是普通代码。
        "identifier" | "scoped_identifier" | "!" if parent == "macro_invocation" => {
            Some(HighlightKind::Macro)
        }
        "identifier" if parent == "token_tree" => classify_macro_token(node, rope),
        "!" if parent == "token_tree" => {
            let after_name = byte_before(node, rope, 1).is_some_and(is_name_byte);
            after_name.then_some(HighlightKind::Macro)
        }
        "if" | "else" | "for" | "while" | "loop" | "match" | "return" | "break" | "continue" => {
            Some(HighlightKind::KeywordControl)
        }
        "identifier" => classify_rust_identifier(node),
        "field_identifier" => classify_rust_field_identifier(node),
        _ => None,
    }
}

/// 宏的参数没有解析成语法，只是一串记号，靠紧挨着的字符看出是什么。
fn classify_macro_token(node: NodePath<'_, '_>, rope: &Rope) -> Option<HighlightKind> {
    let after = |offset| rope.get_byte(node.end_byte() + offset);
    let is_field =
        byte_before(node, rope, 1) == Some(b'.') && byte_before(node, rope, 2) != Some(b'.');
    match after(0) {
        Some(b'!') if after(1) != Some(b'=') => Some(HighlightKind::Macro),
        Some(b'(') if is_field => Some(HighlightKind::Method),
        Some(b'(') => Some(HighlightKind::Function),
        _ => is_field.then_some(HighlightKind::Property),
    }
}

fn byte_before(node: NodePath<'_, '_>, rope: &Rope, count: usize) -> Option<u8> {
    rope.get_byte(node.start_byte().checked_sub(count)?)
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn classify_rust_identifier(node: NodePath<'_, '_>) -> Option<HighlightKind> {
    let parent = node.parent()?;
    match parent.kind() {
        "function_item" | "function_signature_item" if node_is_field(parent, "name", node) => {
            Some(HighlightKind::Function)
        }
        "call_expression" if node_is_field(parent, "function", node) => {
            Some(HighlightKind::Function)
        }
        "const_item" | "static_item" if node_is_field(parent, "name", node) => {
            Some(HighlightKind::Constant)
        }
        "let_declaration" if node_is_field(parent, "pattern", node) => {
            Some(HighlightKind::Variable)
        }
        "parameter" | "closure_parameters" => Some(HighlightKind::Parameter),
        "scoped_identifier" => {
            if parent.parent().is_some_and(|grand| {
                grand.kind() == "call_expression" && node_is_field(grand, "function", parent)
            }) {
                // In `HashMap::new()`, only the `name` part (`new`) is Function;
                // the `path` part (`HashMap`) is Type.
                if node_is_field(parent, "name", node) {
                    Some(HighlightKind::Function)
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

fn classify_rust_field_identifier(node: NodePath<'_, '_>) -> Option<HighlightKind> {
    let parent = node.parent()?;
    if parent.kind() == "field_expression" {
        if parent.parent().is_some_and(|grand| {
            grand.kind() == "call_expression" && node_is_field(grand, "function", parent)
        }) {
            return Some(HighlightKind::Method);
        }
        return Some(HighlightKind::Property);
    }
    if parent.kind() == "field_declaration" {
        return Some(HighlightKind::Property);
    }
    None
}

pub(super) fn is_keyword(kind: &str) -> bool {
    matches!(
        kind,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
    )
}
