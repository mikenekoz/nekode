//! 签名提示：什么时候显示，显示什么。

use crate::kernel::completion::CodeContext;
use crate::kernel::services::ports::{LspMarkup, LspParameterLabel, LspSignatureHelpPayload};
use std::ops::Range;

/// 往前找左括号时最多看这么多字符。
const MAX_CALL_CHARS: usize = 4096;

/// 刚打的 `ch` 会触发签名提示。`triggers` 是服务器列出的触发字符。
pub(in crate::kernel::store) fn triggers_signature_help(ch: char, triggers: &[char]) -> bool {
    triggers.contains(&ch) || (triggers.is_empty() && matches!(ch, '(' | ','))
}

/// 光标在一对还没闭合的圆括号里。
pub(in crate::kernel::store) fn is_in_call(at: &CodeContext<'_>) -> bool {
    if at.in_string_or_comment {
        return false;
    }
    let rope = at.tab.buffer.rope();
    let before = rope.chars_at(at.cursor).reversed();
    let mut literals = at.tab.literals();
    let parens = before
        .take(MAX_CALL_CHARS)
        .enumerate()
        .filter(|(_, ch)| matches!(ch, '(' | ')'))
        .filter(|(back, _)| !literals.contains(rope.char_to_byte(at.cursor - back - 1)));
    let mut closed = 0usize;
    for (_, ch) in parens {
        if ch == ')' {
            closed += 1;
        } else if closed == 0 {
            return true;
        } else {
            closed -= 1;
        }
    }
    false
}

/// 当前签名，正在填的参数用方括号标出来，后面接说明。
pub(in crate::kernel::store) fn signature_text(help: &LspSignatureHelpPayload) -> Option<String> {
    let active = help.active_signature.unwrap_or(0) as usize;
    let signature = help.signatures.get(active)?;
    let label = &signature.label;
    let parameter = help.active_parameter.unwrap_or(0) as usize;
    let parameter = signature
        .parameters
        .get(parameter)
        .and_then(|parameter| parameter_range(label, parameter));
    let mut text = match parameter {
        Some(Range { start, end }) => {
            format!(
                "{}[{}]{}",
                &label[..start],
                &label[start..end],
                &label[end..]
            )
        }
        None => label.clone(),
    };
    if help.signatures.len() > 1 {
        text.push_str(&format!(" ({})", help.signatures.len()));
    }
    if let Some(LspMarkup::Markdown(doc) | LspMarkup::PlainText(doc)) = &signature.documentation {
        text = format!("{text}\n{}", doc.trim());
    }
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// 参数在签名里的字节范围。
fn parameter_range(label: &str, parameter: &LspParameterLabel) -> Option<Range<usize>> {
    let range = match parameter {
        LspParameterLabel::Simple(text) => {
            let start = label.find(text)?;
            start..start + text.len()
        }
        LspParameterLabel::Offsets { start, end } => {
            utf16_offset_to_byte(label, *start)..utf16_offset_to_byte(label, *end)
        }
    };
    (!range.is_empty()).then_some(range)
}

fn utf16_offset_to_byte(text: &str, offset: u32) -> usize {
    let mut units = 0;
    let past_offset = |(_, ch): &(usize, char)| {
        units += ch.len_utf16() as u32;
        units > offset
    };
    let byte = text.char_indices().find(past_offset).map(|(byte, _)| byte);
    byte.unwrap_or(text.len())
}
