//! 服务器的悬停说明：分成代码和文字，去掉占地方又帮不上忙的内容。

use crate::kernel::editor::find_word;
use crate::kernel::services::ports::{LspHoverBlock, LspServerKind};

/// gopls 在类型的注释后面列出它的所有方法，从这里开始。
const GO_METHODS: &str = "```go\nfunc (";

/// 写法在前，文字在后，最后是 gopls 列出的方法。
/// `word` 是停在哪个词上。
pub(super) fn tidy(
    server: LspServerKind,
    word: &str,
    blocks: Vec<LspHoverBlock>,
) -> Vec<LspHoverBlock> {
    let blocks = blocks.into_iter().flat_map(|block| match block {
        LspHoverBlock::Markdown(text) => split(server, &text),
        other => vec![other],
    });
    let mut blocks: Vec<_> = blocks.collect();
    if let (LspServerKind::Python, Some(LspHoverBlock::Code { code, .. })) =
        (server, blocks.first_mut())
    {
        *code = named(word, code.trim());
    }
    // ty 把说明里的尖括号写成了网页的样子。
    if server == LspServerKind::Python {
        for block in &mut blocks {
            if let LspHoverBlock::Markdown(text) = block {
                *text = text.replace("&lt;", "<").replace("&gt;", ">");
            }
        }
    }
    blocks
}

/// ty 只说类型，不说名字；pyright 在前面用括号写着是变量还是函数。写成声明的样子。
fn named(word: &str, code: &str) -> String {
    let labelled = code
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(") "));
    let code = match labelled {
        Some((label, rest)) if label.chars().all(|ch| ch.is_lowercase() || ch == ' ') => rest,
        _ => code,
    };
    if code == word {
        format!("class {word}")
    } else if word.is_empty() || find_word(code, word).is_some() {
        code.to_string()
    } else {
        format!("{word}: {code}")
    }
}

fn split(server: LspServerKind, markdown: &str) -> Vec<LspHoverBlock> {
    let parts = parts(markdown);
    let mut blocks = Vec::new();
    let mut texts = Vec::new();
    let mut methods = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        // clangd 把写法放在最后，别的服务器放在最前面。说明文字里也可能有代码，那是例子。
        let is_signature = match server {
            LspServerKind::Clangd => index + 1 == parts.len(),
            _ => index == 0,
        };
        if is_signature && part.trim_start().starts_with("```") {
            blocks.extend(joined(fences(part)));
            continue;
        }
        if is_layout(part) {
            continue;
        }
        let text = match server {
            LspServerKind::Clangd => without_facts(part),
            LspServerKind::Gopls => match part.split_once(GO_METHODS) {
                Some((text, rest)) => {
                    let list = format!("{GO_METHODS}{rest}");
                    methods.extend(fences(&list));
                    text.trim().to_string()
                }
                None => part.trim().to_string(),
            },
            _ => part.trim().to_string(),
        };
        texts.push(text);
    }
    texts.retain(|text| !text.is_empty());
    if !texts.is_empty() {
        blocks.push(LspHoverBlock::Markdown(texts.join("\n\n")));
    }
    blocks.extend(methods);
    blocks
}

/// 按代码块外面的分隔线切开。
fn parts(markdown: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut in_code = false;
    for line in markdown.lines() {
        in_code ^= line.trim_start().starts_with("```");
        match parts.last_mut() {
            Some(part) if in_code || line.trim_end() != "---" => {
                part.push_str(line);
                part.push('\n');
            }
            _ => parts.push(String::new()),
        }
    }
    parts.retain(|part| !part.trim().is_empty());
    parts
}

fn fences(part: &str) -> Vec<LspHoverBlock> {
    let mut blocks = Vec::new();
    let mut open: Option<(String, String)> = None;
    for line in part.lines() {
        match (line.trim_start().strip_prefix("```"), &mut open) {
            (Some(_), Some(_)) => {
                let closed = open.take().filter(|(_, code)| !code.trim().is_empty());
                blocks.extend(closed.map(|(language, code)| LspHoverBlock::Code {
                    language: Some(language).filter(|language| !language.is_empty()),
                    code,
                }));
            }
            (Some(language), None) => open = Some((language.trim().to_string(), String::new())),
            (None, Some((_, code))) => {
                code.push_str(line);
                code.push('\n');
            }
            (None, None) => {}
        }
    }
    blocks
}

/// rust-analyzer 把所在的模块单独写成一块，和写法接在一起。
fn joined(blocks: Vec<LspHoverBlock>) -> Option<LspHoverBlock> {
    blocks
        .into_iter()
        .reduce(|first, next| match (first, next) {
            (LspHoverBlock::Code { language, code }, LspHoverBlock::Code { code: next, .. }) => {
                let code = code + &next;
                LspHoverBlock::Code { language, code }
            }
            (first, _) => first,
        })
}

/// rust-analyzer 说的内存布局：`size = 8, align = 0x8, no Drop`。
fn is_layout(part: &str) -> bool {
    let part = part.trim();
    let starts = ["size = ", "align = ", "offset = ", "no Drop", "needs Drop"];
    !part.contains('\n') && starts.iter().any(|start| part.starts_with(start))
}

/// clangd 在注释前面写的名字、头文件、类型、大小和参数，写法里都有。
fn without_facts(part: &str) -> String {
    let facts = [
        "### ",
        "provided by ",
        "Type: ",
        "→ ",
        "Parameters:",
        "Passed ",
        "Offset: ",
        "Size: ",
    ];
    let mut in_parameters = false;
    let lines = part.lines().filter(|line| {
        in_parameters = line.starts_with("Parameters:") || in_parameters && line.starts_with("- ");
        !in_parameters && !facts.iter().any(|fact| line.starts_with(fact))
    });
    let lines: Vec<&str> = lines.map(str::trim_end).collect();
    lines.join("\n").trim().to_string()
}
