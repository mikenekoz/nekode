use std::path::Path;

use crate::kernel::services::ports::LspServerKind;

pub mod adapter;

pub use adapter::{
    CompletionContext, CompletionEntry, CompletionNormalizationSnapshot, CompletionRecord,
    CompletionResolveState, DefinitionPreviewContext, HoverModel, HoverSectionModel,
    LanguageAdapter, LanguageEditingPolicy, LanguageRuntimeContext, LspLaunchContext,
    LspLaunchPlan, SignatureHelpModel,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LanguageId {
    Rust,
    Go,
    Python,
    JavaScript,
    TypeScript,
    Jsx,
    Tsx,
    C,
    Cpp,
    Java,
    Json,
    Yaml,
    Html,
    Xml,
    Css,
    Toml,
    Sql,
    Bash,
    Markdown,
}

/// 一个缩进层级对应的硬 Tab 数量。缩进统一用 `\t`，显示宽度由 tab_size 在显示层决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentUnit {
    OneTab,
    TwoTabs,
}

impl IndentUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            IndentUnit::OneTab => "\t",
            IndentUnit::TwoTabs => "\t\t",
        }
    }
}

impl LanguageId {
    /// 每种语言一个缩进层级用几个硬 Tab。缩进单位用于 Tab 键、换行自动缩进、
    /// 空括号对展开，保证同一文件缩进自洽。
    pub fn indent_unit(self) -> IndentUnit {
        match self {
            // C/C++/CUDA（.cu/.cuh 在 from_path 已归到 Cpp）：两个 Tab 一级。
            Self::C | Self::Cpp => IndentUnit::TwoTabs,
            // 其余语言：一个 Tab 一级。
            _ => IndentUnit::OneTab,
        }
    }

    /// 注释的开头和结尾，结尾为空表示到行尾为止。没有注释语法时返回 `None`。
    pub fn comment_markers(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Rust
            | Self::Go
            | Self::JavaScript
            | Self::TypeScript
            | Self::Jsx
            | Self::Tsx
            | Self::C
            | Self::Cpp
            | Self::Java => Some(("//", "")),
            Self::Python | Self::Yaml | Self::Toml | Self::Bash => Some(("#", "")),
            Self::Sql => Some(("--", "")),
            Self::Html | Self::Xml | Self::Markdown => Some(("<!--", "-->")),
            Self::Css => Some(("/*", "*/")),
            Self::Json => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension().and_then(|s| s.to_str())? {
            "rs" => Some(Self::Rust),
            "go" => Some(Self::Go),
            "py" | "pyi" => Some(Self::Python),
            "js" | "mjs" | "cjs" => Some(Self::JavaScript),
            "jsx" => Some(Self::Jsx),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "c" => Some(Self::C),
            // CUDA (.cu/.cuh) is a C++ superset: clangd recognizes the .cu path as CUDA
            // and tree-sitter-cpp parses it, so route it through Cpp instead of a
            // dedicated variant that would alias C++ behavior everywhere.
            "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "h" | "cu" | "cuh" => {
                Some(Self::Cpp)
            }
            "java" => Some(Self::Java),
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            "html" | "htm" => Some(Self::Html),
            "xml" | "xsl" | "xslt" | "svg" => Some(Self::Xml),
            "css" => Some(Self::Css),
            "toml" => Some(Self::Toml),
            "sql" => Some(Self::Sql),
            "sh" | "bash" | "zsh" => Some(Self::Bash),
            "md" | "markdown" | "mdx" => Some(Self::Markdown),
            _ => None,
        }
    }

    /// 代码围栏语言标识 → `LanguageId` 的唯一规范映射。别名取 view（markdown 渲染）与
    /// adapter（hover code block）两表的并集，杜绝两份别名表漂移。
    pub fn from_code_fence(lang: &str) -> Option<Self> {
        match lang.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" => Some(Self::Rust),
            "go" => Some(Self::Go),
            "python" | "py" => Some(Self::Python),
            "javascript" | "js" => Some(Self::JavaScript),
            "typescript" | "ts" => Some(Self::TypeScript),
            "jsx" | "javascriptreact" => Some(Self::Jsx),
            "tsx" | "typescriptreact" => Some(Self::Tsx),
            "c" => Some(Self::C),
            "cpp" | "c++" | "cc" | "cxx" => Some(Self::Cpp),
            "java" => Some(Self::Java),
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            "html" | "htm" => Some(Self::Html),
            "xml" => Some(Self::Xml),
            "css" => Some(Self::Css),
            "toml" => Some(Self::Toml),
            "sql" => Some(Self::Sql),
            "bash" | "sh" | "shell" | "zsh" => Some(Self::Bash),
            "markdown" | "md" => Some(Self::Markdown),
            _ => None,
        }
    }

    pub fn server_kind(self) -> Option<LspServerKind> {
        match self {
            Self::Rust => Some(LspServerKind::RustAnalyzer),
            Self::Go => Some(LspServerKind::Gopls),
            Self::Python => Some(LspServerKind::Pyright),
            Self::JavaScript | Self::TypeScript | Self::Jsx | Self::Tsx => {
                Some(LspServerKind::TypeScriptLanguageServer)
            }
            Self::C | Self::Cpp => Some(LspServerKind::Clangd),
            Self::Java => Some(LspServerKind::Jdtls),
            Self::Json
            | Self::Yaml
            | Self::Html
            | Self::Xml
            | Self::Css
            | Self::Toml
            | Self::Sql
            | Self::Bash
            | Self::Markdown => None,
        }
    }

    pub fn language_id(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Go => "go",
            Self::Python => "python",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Jsx => "javascriptreact",
            Self::Tsx => "typescriptreact",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Java => "java",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Html => "html",
            Self::Xml => "xml",
            Self::Css => "css",
            Self::Toml => "toml",
            Self::Sql => "sql",
            Self::Bash => "shellscript",
            Self::Markdown => "markdown",
        }
    }

    pub fn markers(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["Cargo.toml", "rust-project.json"],
            Self::Go => &["go.work", "go.mod"],
            Self::Python => &[
                "pyproject.toml",
                "pyrightconfig.json",
                "setup.py",
                "setup.cfg",
                "requirements.txt",
            ],
            Self::JavaScript | Self::TypeScript | Self::Jsx | Self::Tsx => {
                &["tsconfig.json", "jsconfig.json", "package.json"]
            }
            Self::C | Self::Cpp => &[
                "compile_commands.json",
                "compile_flags.txt",
                "CMakeLists.txt",
                "meson.build",
                "Makefile",
            ],
            Self::Java => &[
                "pom.xml",
                "build.gradle",
                "build.gradle.kts",
                "settings.gradle",
                "settings.gradle.kts",
                "gradlew",
                ".project",
            ],
            Self::Json
            | Self::Yaml
            | Self::Html
            | Self::Xml
            | Self::Css
            | Self::Toml
            | Self::Sql
            | Self::Bash
            | Self::Markdown => &[],
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Go => "Go",
            Self::Python => "Python",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Jsx => "JSX",
            Self::Tsx => "TSX",
            Self::C => "C",
            Self::Cpp => "C++",
            Self::Java => "Java",
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Html => "HTML",
            Self::Xml => "XML",
            Self::Css => "CSS",
            Self::Toml => "TOML",
            Self::Sql => "SQL",
            Self::Bash => "Bash",
            Self::Markdown => "Markdown",
        }
    }
}

pub fn adapter_for(language: Option<LanguageId>) -> &'static dyn adapter::LanguageAdapter {
    adapter::adapter_for(language)
}

pub fn adapter_for_path(path: &Path) -> &'static dyn adapter::LanguageAdapter {
    adapter::adapter_for_path(path)
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/language.rs"]
mod tests;
