//! 打字时的规则：成对符号和换行后的缩进。

use super::LanguageId;

#[derive(Debug, Clone, Copy)]
pub struct EditingRules {
    /// 打了左边，自动补上右边。
    pub pairs: &'static [(char, char)],
    /// 光标夹在这样一对中间时按回车，右边那个另起一行。
    pub blocks: &'static [(char, char)],
    /// 行尾是它时，下一行多缩进一级。
    pub block_start: Option<char>,
}

const PAIRS: &[(char, char)] = &[('{', '}'), ('(', ')'), ('[', ']'), ('"', '"'), ('\'', '\'')];

impl EditingRules {
    pub fn of(language: Option<LanguageId>) -> Self {
        let blocks: &[_] = match language {
            Some(LanguageId::Rust) => &[('{', '}'), ('(', ')'), ('[', ']')],
            Some(LanguageId::Go) => &[('{', '}'), ('(', ')')],
            Some(
                LanguageId::JavaScript
                | LanguageId::TypeScript
                | LanguageId::Jsx
                | LanguageId::Tsx
                | LanguageId::C
                | LanguageId::Cpp
                | LanguageId::Cuda
                | LanguageId::Java,
            ) => &[('{', '}')],
            Some(LanguageId::Python) => {
                return Self {
                    pairs: PAIRS,
                    blocks: &[],
                    block_start: Some(':'),
                }
            }
            _ => {
                return Self {
                    pairs: &[],
                    blocks: &[],
                    block_start: None,
                }
            }
        };
        Self {
            pairs: PAIRS,
            blocks,
            block_start: Some('{'),
        }
    }
}
