//! 悬浮说明：把语言服务器给的内容拼成要显示的文字。

use crate::kernel::services::ports::LspHoverBlock;

/// 没有内容时返回 `None`。
pub(in crate::kernel::store) fn hover_text(blocks: &[LspHoverBlock]) -> Option<String> {
    let blocks = blocks.iter().filter_map(|block| match block {
        LspHoverBlock::Markdown(text) | LspHoverBlock::PlainText(text) => {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        }
        LspHoverBlock::Code { language, code } => {
            let language = language.as_deref().unwrap_or_default();
            let code = code.trim_end();
            (!code.is_empty()).then(|| format!("```{language}\n{code}\n```"))
        }
    });
    let blocks: Vec<String> = blocks.collect();
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}
