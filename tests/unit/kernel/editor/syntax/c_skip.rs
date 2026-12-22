use super::*;

/// 跳过了哪些文字。
fn skips(code: &str) -> Vec<&str> {
    skipped(code).into_iter().map(|skip| &code[skip]).collect()
}

#[test]
fn pragmas_are_skipped_with_their_continuation_but_not_the_comment() {
    let code = "for (;;)\n  #pragma unroll // why\n  for (;;) {}\n#pragma omp parallel \\\n    for\nint a;\n";
    assert_eq!(
        skips(code),
        ["#pragma unroll", "#pragma omp parallel \\\n    for"]
    );
}

#[test]
fn other_directives_are_left_alone() {
    assert_eq!(skips("#define ALIGN __align__(16)\n"), [""; 0]);
    assert_eq!(skips("#define F(x) \\\n  unsigned(x)\n"), [""; 0]);
}

#[test]
fn cuda_attributes_the_grammar_does_not_know_are_skipped() {
    assert_eq!(
        skips("struct __align__((8)) A { int x; };"),
        ["__align__((8))"]
    );
    assert_eq!(
        skips("__global__ void __cluster_dims__(2, 1, 1) run() {}"),
        ["__cluster_dims__(2, 1, 1)"]
    );
}

#[test]
fn only_casts_lose_their_integer_type() {
    assert_eq!(skips("if (unsigned(h) < n) {}"), ["unsigned"]);
    assert_eq!(skips("unsigned(*callback)(int);"), [""; 0]);
    assert_eq!(skips("unsigned x = (unsigned)y;"), [""; 0]);
}

#[test]
fn assembly_operands_are_skipped() {
    let code = r#"asm volatile("mov {%0}, 1; // :" PCT64 "}" : R64("=r", d, 0) :: "memory"); f(a ? b : c);"#;
    assert_eq!(skips(code), [r#": R64("=r", d, 0) :: "memory""#]);
    assert_eq!(skips(r#"asm("nop"); f(a ? b : c);"#), [""; 0]);
}

#[test]
fn export_macros_are_skipped_only_in_front_of_a_whole_signature() {
    let macros = [
        ("API int32_t run(int x);", "API"),
        ("static DEV unsigned* find(int x) {", "DEV"),
        ("template <int M> DEV void feed(int x) {", "DEV"),
        ("EXPORT std::vector<int, A> ns::list(int x) {", "EXPORT"),
        ("_ABI _Ptr operator()(int x) {", "_ABI"),
        ("struct TORCH_API Tensor {", "TORCH_API"),
        ("class API Tensor final : Base {", "API"),
    ];
    for (code, expected) in macros {
        assert_eq!(skips(code), [expected], "{code}");
    }

    // 大写的词自己就是类型，或者是一次调用。
    let types = [
        "HRESULT create(int x);",
        "HRESULT device::create(int x);",
        "DWORD WINAPI thread(void* x);",
        "T get(int x);",
        "CHECK(int x);",
        "FILE *file = open(x);",
        "struct TAG name;",
        "struct TAG name = {0};",
    ];
    for code in types {
        assert_eq!(skips(code), [""; 0], "{code}");
    }
}

#[test]
fn comments_and_strings_are_not_code() {
    let code = "// unsigned(a)\n/* asm(\"\" : x) */ \"unsigned(b)\" R\"x(unsigned(c)\")x\" 'u'";
    assert_eq!(skips(code), [""; 0]);
}

#[test]
fn unfinished_and_non_ascii_code_is_fine() {
    for code in [
        "asm(\"x\" :",
        "__align__(",
        "template <",
        "/* 中文",
        "R\"(",
        "'",
        "#pragma",
        "中文(变量);",
        "API",
        "",
    ] {
        skips(code);
    }
}
