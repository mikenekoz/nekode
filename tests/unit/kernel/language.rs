use crate::kernel::language::LanguageId;
use std::path::Path;

#[test]
fn from_path_maps_all_supported_extensions() {
    let cases = [
        ("a.rs", Some(LanguageId::Rust)),
        ("a.go", Some(LanguageId::Go)),
        ("a.py", Some(LanguageId::Python)),
        ("a.pyi", Some(LanguageId::Python)),
        ("a.js", Some(LanguageId::JavaScript)),
        ("a.mjs", Some(LanguageId::JavaScript)),
        ("a.cjs", Some(LanguageId::JavaScript)),
        ("a.jsx", Some(LanguageId::Jsx)),
        ("a.ts", Some(LanguageId::TypeScript)),
        ("a.mts", Some(LanguageId::TypeScript)),
        ("a.cts", Some(LanguageId::TypeScript)),
        ("a.tsx", Some(LanguageId::Tsx)),
        ("a.c", Some(LanguageId::C)),
        ("a.cpp", Some(LanguageId::Cpp)),
        ("a.cc", Some(LanguageId::Cpp)),
        ("a.cxx", Some(LanguageId::Cpp)),
        ("a.hpp", Some(LanguageId::Cpp)),
        ("a.hh", Some(LanguageId::Cpp)),
        ("a.hxx", Some(LanguageId::Cpp)),
        ("a.h", Some(LanguageId::Cpp)),
        ("a.inl", Some(LanguageId::Cpp)),
        ("a.cu", Some(LanguageId::Cuda)),
        ("a.cuh", Some(LanguageId::Cuda)),
        ("a.java", Some(LanguageId::Java)),
        ("a.json", Some(LanguageId::Json)),
        ("a.yaml", Some(LanguageId::Yaml)),
        ("a.yml", Some(LanguageId::Yaml)),
        ("a.html", Some(LanguageId::Html)),
        ("a.htm", Some(LanguageId::Html)),
        ("a.xml", Some(LanguageId::Xml)),
        ("a.xsl", Some(LanguageId::Xml)),
        ("a.svg", Some(LanguageId::Xml)),
        ("a.css", Some(LanguageId::Css)),
        ("a.toml", Some(LanguageId::Toml)),
        ("a.sql", Some(LanguageId::Sql)),
        ("a.sh", Some(LanguageId::Bash)),
        ("a.bash", Some(LanguageId::Bash)),
        ("a.zsh", Some(LanguageId::Bash)),
        ("a.ipynb", Some(LanguageId::Json)),
        ("a.lua", Some(LanguageId::Lua)),
        ("a.cmake", Some(LanguageId::CMake)),
        ("src/CMakeLists.txt", Some(LanguageId::CMake)),
        ("a.mk", Some(LanguageId::Make)),
        ("src/Makefile", Some(LanguageId::Make)),
        ("Makefile.gpu", Some(LanguageId::Make)),
        ("Dockerfile", Some(LanguageId::Dockerfile)),
        ("Dockerfile.dev", Some(LanguageId::Dockerfile)),
        ("gpu.dockerfile", Some(LanguageId::Dockerfile)),
        ("Cargo.lock", Some(LanguageId::Toml)),
        (".clang-format", Some(LanguageId::Yaml)),
        (".zshrc", Some(LanguageId::Bash)),
        ("a.txt", None),
        ("a.lock", None),
        ("LICENSE", None),
    ];

    for (path, expected) in cases {
        assert_eq!(LanguageId::from_path(Path::new(path)), expected);
    }
}

#[test]
fn code_fences_accept_names_and_aliases() {
    let cases = [
        ("rust", Some(LanguageId::Rust)),
        ("rs", Some(LanguageId::Rust)),
        ("python", Some(LanguageId::Python)),
        ("cpp", Some(LanguageId::Cpp)),
        ("c++", Some(LanguageId::Cpp)),
        ("cuda", Some(LanguageId::Cuda)),
        ("docker", Some(LanguageId::Dockerfile)),
        ("make", Some(LanguageId::Make)),
        ("htm", Some(LanguageId::Html)),
        ("javascriptreact", Some(LanguageId::Jsx)),
        ("typescriptreact", Some(LanguageId::Tsx)),
        ("zsh", Some(LanguageId::Bash)),
        ("sql", Some(LanguageId::Sql)),
        ("markdown", Some(LanguageId::Markdown)),
        ("md", Some(LanguageId::Markdown)),
        ("  RuSt  ", Some(LanguageId::Rust)),
        ("nonsense", None),
        ("", None),
    ];
    for (fence, expected) in cases {
        assert_eq!(
            LanguageId::from_code_fence(fence),
            expected,
            "fence {fence:?}"
        );
    }
}

#[test]
fn code_fence_names_are_understood_when_read_back() {
    use LanguageId::*;
    let all = [
        Rust, Go, Python, JavaScript, TypeScript, Jsx, Tsx, C, Cpp, Cuda, Java, Json, Yaml, Html,
        Xml, Css, Toml, Sql, Bash, CMake, Make, Dockerfile, Lua, Markdown,
    ];
    for language in all {
        let name = language.code_fence();
        assert_eq!(LanguageId::from_code_fence(&name), Some(language), "{name}");
    }
}

#[test]
fn only_languages_with_a_server_have_project_markers() {
    use LanguageId::*;
    let with_server = [
        Rust, Go, Python, JavaScript, TypeScript, Jsx, Tsx, C, Cpp, Cuda, Java,
    ];
    let without = [
        Json, Yaml, Html, Xml, Css, Toml, Sql, Bash, CMake, Make, Dockerfile, Lua, Markdown,
    ];
    for language in with_server {
        assert!(language.server_kind().is_some(), "{language:?}");
        assert!(!language.markers().is_empty(), "{language:?}");
    }
    for language in without {
        assert_eq!(language.server_kind(), None, "{language:?}");
        assert!(language.markers().is_empty(), "{language:?}");
    }
}
