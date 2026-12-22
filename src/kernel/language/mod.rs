use std::path::Path;

use crate::kernel::services::ports::LspServerKind;

mod editing;

pub use editing::EditingRules;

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
    Cuda,
    Java,
    Json,
    Yaml,
    Html,
    Xml,
    Css,
    Toml,
    Sql,
    Bash,
    CMake,
    Make,
    Dockerfile,
    Lua,
    Markdown,
}

/// 一级缩进是几个 Tab，或者几个空格。Tab 显示多宽由 `tab_size` 决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentUnit {
    Tabs(u8),
    Spaces(u8),
}

impl IndentUnit {
    pub fn text(self) -> String {
        match self {
            Self::Tabs(count) => "\t".repeat(count.into()),
            Self::Spaces(count) => " ".repeat(count.into()),
        }
    }
}

impl LanguageId {
    /// CUDA 是加了东西的 C++，高亮、补全和打字规则都一样。
    pub fn is_c_family(self) -> bool {
        matches!(self, Self::C | Self::Cpp | Self::Cuda)
    }

    /// 文件里还没有缩进时用的缩进。
    pub fn default_indent(self) -> IndentUnit {
        match self {
            // PEP 8 和 rustfmt 的写法。
            Self::Python | Self::Rust => IndentUnit::Spaces(4),
            // YAML 不允许用 Tab 缩进。
            Self::Yaml => IndentUnit::Spaces(2),
            _ => IndentUnit::Tabs(1),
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
            | Self::Cuda
            | Self::Java => Some(("//", "")),
            Self::Python
            | Self::Yaml
            | Self::Toml
            | Self::Bash
            | Self::CMake
            | Self::Make
            | Self::Dockerfile => Some(("#", "")),
            Self::Sql | Self::Lua => Some(("--", "")),
            Self::Html | Self::Xml | Self::Markdown => Some(("<!--", "-->")),
            Self::Css => Some(("/*", "*/")),
            Self::Json => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        Self::from_file_name(name).or_else(|| Self::from_extension(name.rsplit_once('.')?.1))
    }

    /// 靠整个文件名认出来的，多半没有后缀。
    fn from_file_name(name: &str) -> Option<Self> {
        match name {
            "CMakeLists.txt" => Some(Self::CMake),
            "Makefile" | "makefile" | "GNUmakefile" => Some(Self::Make),
            "Dockerfile" | "Containerfile" => Some(Self::Dockerfile),
            "Cargo.lock" | "uv.lock" | "poetry.lock" => Some(Self::Toml),
            ".clangd" | ".clang-format" | ".clang-tidy" => Some(Self::Yaml),
            ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | ".zprofile" | ".zshenv" => {
                Some(Self::Bash)
            }
            // 同一个项目里常有好几个：`Dockerfile.dev`、`Makefile.gpu`。
            _ if name.starts_with("Dockerfile.") => Some(Self::Dockerfile),
            _ if name.starts_with("Makefile.") => Some(Self::Make),
            _ => None,
        }
    }

    fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "rs" => Some(Self::Rust),
            "go" => Some(Self::Go),
            "py" | "pyi" => Some(Self::Python),
            "js" | "mjs" | "cjs" => Some(Self::JavaScript),
            "jsx" => Some(Self::Jsx),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "c" => Some(Self::C),
            "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "h" | "inl" | "ipp"
            | "tpp" => Some(Self::Cpp),
            "cu" | "cuh" => Some(Self::Cuda),
            "java" => Some(Self::Java),
            "json" | "jsonl" | "ipynb" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            "html" | "htm" => Some(Self::Html),
            "xml" | "xsl" | "xslt" | "svg" => Some(Self::Xml),
            "css" => Some(Self::Css),
            "toml" => Some(Self::Toml),
            "sql" => Some(Self::Sql),
            "sh" | "bash" | "zsh" => Some(Self::Bash),
            "cmake" => Some(Self::CMake),
            "mk" | "mak" => Some(Self::Make),
            "dockerfile" => Some(Self::Dockerfile),
            "lua" => Some(Self::Lua),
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
            "cuda" | "cu" => Some(Self::Cuda),
            "java" => Some(Self::Java),
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            "html" | "htm" => Some(Self::Html),
            "xml" => Some(Self::Xml),
            "css" => Some(Self::Css),
            "toml" => Some(Self::Toml),
            "sql" => Some(Self::Sql),
            "bash" | "sh" | "shell" | "zsh" => Some(Self::Bash),
            "cmake" => Some(Self::CMake),
            "makefile" | "make" => Some(Self::Make),
            "dockerfile" | "docker" => Some(Self::Dockerfile),
            "lua" => Some(Self::Lua),
            "markdown" | "md" => Some(Self::Markdown),
            _ => None,
        }
    }

    /// 写在代码围栏后面的名字。
    pub fn code_fence(self) -> String {
        self.display_name().to_ascii_lowercase()
    }

    pub fn server_kind(self) -> Option<LspServerKind> {
        match self {
            Self::Rust => Some(LspServerKind::RustAnalyzer),
            Self::Go => Some(LspServerKind::Gopls),
            Self::Python => Some(LspServerKind::Pyright),
            Self::JavaScript | Self::TypeScript | Self::Jsx | Self::Tsx => {
                Some(LspServerKind::TypeScriptLanguageServer)
            }
            Self::C | Self::Cpp | Self::Cuda => Some(LspServerKind::Clangd),
            Self::Java => Some(LspServerKind::Jdtls),
            Self::Json
            | Self::Yaml
            | Self::Html
            | Self::Xml
            | Self::Css
            | Self::Toml
            | Self::Sql
            | Self::Bash
            | Self::CMake
            | Self::Make
            | Self::Dockerfile
            | Self::Lua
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
            Self::Cuda => "cuda",
            Self::Java => "java",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Html => "html",
            Self::Xml => "xml",
            Self::Css => "css",
            Self::Toml => "toml",
            Self::Sql => "sql",
            Self::Bash => "shellscript",
            Self::CMake => "cmake",
            Self::Make => "makefile",
            Self::Dockerfile => "dockerfile",
            Self::Lua => "lua",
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
            Self::C | Self::Cpp | Self::Cuda => &[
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
            | Self::CMake
            | Self::Make
            | Self::Dockerfile
            | Self::Lua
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
            Self::Cuda => "CUDA",
            Self::Java => "Java",
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Html => "HTML",
            Self::Xml => "XML",
            Self::Css => "CSS",
            Self::Toml => "TOML",
            Self::Sql => "SQL",
            Self::Bash => "Bash",
            Self::CMake => "CMake",
            Self::Make => "Makefile",
            Self::Dockerfile => "Dockerfile",
            Self::Lua => "Lua",
            Self::Markdown => "Markdown",
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/language.rs"]
mod tests;
