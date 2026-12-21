use super::*;
use crate::kernel::language::adapter::adapter_for;
use crate::kernel::language::{LanguageId, LspLaunchContext, LspLaunchPlan};
use crate::kernel::services::KernelServiceHost;
#[cfg(unix)]
use crate::test_support::{write_executable, TestEnv};
use lsp_server::Message;
#[cfg(unix)]
use std::collections::VecDeque;
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;

/// 找语言服务器用的临时工作区。查找范围全部限制在其中，不受本机装了什么影响。
#[cfg(unix)]
struct LaunchFixture {
    dir: tempfile::TempDir,
    env: TestEnv,
}

#[cfg(unix)]
impl LaunchFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut env = TestEnv::lock();
        for name in ["GOPATH", "GOBIN"] {
            env.remove(name);
        }
        env.set("PATH", "");
        env.set("HOME", dir.path().join("home"));
        env.set("CARGO_HOME", dir.path().join("cargo"));
        Self { dir, env }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn install(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        write_executable(&path, "#!/bin/sh\n");
        path
    }

    fn plan(&self, language: LanguageId, language_root: &str) -> LspLaunchPlan {
        let adapter = adapter_for(Some(language));
        adapter.lsp_launch().default_launch_plan(&LspLaunchContext {
            workspace_root: self.dir.path(),
            language_root: &self.path(language_root),
            language,
            server: adapter.features().lsp_server.unwrap(),
        })
    }

    /// `main.go` 实际会用的命令、参数和初始化选项。
    fn go_command(
        &self,
        configure: impl FnOnce(LspService) -> LspService,
    ) -> (String, Vec<String>, Option<serde_json::Value>) {
        let host = KernelServiceHost::new();
        let service = LspService::new(self.dir.path().to_path_buf(), host.context());
        let service = configure(service);
        let (language, key) = service.client_key_for_path(&self.path("main.go")).unwrap();
        service.resolve_server_command(language, &key).unwrap()
    }
}

#[cfg(unix)]
fn ready_lsp_client_for_request_tests(
    server: LspServerKind,
) -> (LspClient, std::sync::mpsc::Receiver<Message>) {
    let host = KernelServiceHost::new();
    let mut client = LspClient::new(PathBuf::from("."), server, host.context());

    let (tx, rx) = std::sync::mpsc::channel::<Message>();
    let pending = Arc::new(std::sync::Mutex::new(super::wire::LspPending {
        state: super::wire::InitState::Ready,
        queue: VecDeque::new(),
    }));
    let child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("sleep 30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn stub child process");
    client.process = Some(super::wire::LspProcess {
        tx,
        pending,
        child: Arc::new(std::sync::Mutex::new(child)),
    });

    (client, rx)
}

#[test]
fn lsp_restart_backoff_blocks_ensure_started() {
    let host = KernelServiceHost::new();
    let mut client = LspClient::new(
        PathBuf::from("."),
        LspServerKind::RustAnalyzer,
        host.context(),
    );

    client.schedule_restart_backoff();
    assert_eq!(client.restart_attempts, 1);
    assert!(client.restart_backoff_until.is_some());
    assert!(!client.ensure_started());
    assert!(client.restart_backoff_until.is_some());
}

#[test]
fn lsp_restart_backoff_is_capped() {
    let host = KernelServiceHost::new();
    let mut client = LspClient::new(
        PathBuf::from("."),
        LspServerKind::RustAnalyzer,
        host.context(),
    );

    for _ in 0..16 {
        client.schedule_restart_backoff();
    }

    let until = client.restart_backoff_until.expect("backoff set");
    let delay = until.saturating_duration_since(Instant::now());
    assert!(delay <= Duration::from_secs(5));
}

#[test]
fn language_root_for_file_prefers_nearest_marker() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();

    let rust_root = root.join("crates").join("app");
    std::fs::create_dir_all(rust_root.join("src")).expect("mkdir rust");
    std::fs::write(rust_root.join("Cargo.toml"), "[package]\nname = \"app\"\n").expect("cargo");
    let rust_file = rust_root.join("src").join("main.rs");

    let js_root = root.join("web");
    std::fs::create_dir_all(js_root.join("src")).expect("mkdir web");
    std::fs::write(js_root.join("package.json"), "{}").expect("package.json");
    let js_file = js_root.join("src").join("index.ts");

    let rust = crate::kernel::language::LanguageId::from_path(&rust_file).expect("rust lang");
    let resolved = crate::kernel::lsp_registry::language_root_for_file(root, rust, &rust_file);
    assert_eq!(resolved, rust_root);

    let ts = crate::kernel::language::LanguageId::from_path(&js_file).expect("ts lang");
    let resolved = crate::kernel::lsp_registry::language_root_for_file(root, ts, &js_file);
    assert_eq!(resolved, js_root);
}

#[test]
fn language_root_for_file_falls_back_to_workspace_root() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();

    let rust_file = root.join("src").join("main.rs");
    std::fs::create_dir_all(rust_file.parent().unwrap()).expect("mkdir");

    let rust = crate::kernel::language::LanguageId::from_path(&rust_file).expect("rust lang");
    let resolved = crate::kernel::lsp_registry::language_root_for_file(root, rust, &rust_file);
    assert_eq!(resolved, root);
}

#[test]
fn language_id_for_path_matches_expected() {
    let cases = [
        ("a.rs", "rust"),
        ("a.go", "go"),
        ("a.py", "python"),
        ("a.pyi", "python"),
        ("a.js", "javascript"),
        ("a.jsx", "javascriptreact"),
        ("a.ts", "typescript"),
        ("a.tsx", "typescriptreact"),
        ("a.c", "c"),
        ("a.cpp", "cpp"),
        ("a.h", "cpp"),
        ("a.java", "java"),
        ("a.txt", "plaintext"),
    ];

    for (path, expected) in cases {
        assert_eq!(
            super::convert::language_id_for_path(std::path::Path::new(path)),
            expected
        );
    }
}

#[test]
fn hover_text_language_string_is_normalized_to_markdown_fence() {
    let hover = lsp_types::Hover {
        contents: lsp_types::HoverContents::Scalar(lsp_types::MarkedString::LanguageString(
            lsp_types::LanguageString {
                language: "java".to_string(),
                value: "public class A {}".to_string(),
            },
        )),
        range: None,
    };

    let text = super::convert::hover_text(&hover).expect("hover text");
    assert_eq!(text, "```java\npublic class A {}\n```");
}

#[test]
fn hover_text_array_separates_segments_with_blank_line() {
    let hover = lsp_types::Hover {
        contents: lsp_types::HoverContents::Array(vec![
            lsp_types::MarkedString::String("signature".to_string()),
            lsp_types::MarkedString::LanguageString(lsp_types::LanguageString {
                language: "rust".to_string(),
                value: "fn demo()".to_string(),
            }),
            lsp_types::MarkedString::String("docs".to_string()),
        ]),
        range: None,
    };

    let text = super::convert::hover_text(&hover).expect("hover text");
    assert_eq!(text, "signature\n\n```rust\nfn demo()\n```\n\ndocs");
}

#[test]
fn hover_payload_preserves_block_kinds_and_range() {
    let hover = lsp_types::Hover {
        contents: lsp_types::HoverContents::Array(vec![
            lsp_types::MarkedString::String("signature".to_string()),
            lsp_types::MarkedString::LanguageString(lsp_types::LanguageString {
                language: "rust".to_string(),
                value: "fn demo()".to_string(),
            }),
        ]),
        range: Some(lsp_types::Range::new(
            lsp_types::Position::new(2, 4),
            lsp_types::Position::new(2, 9),
        )),
    };

    let payload = super::convert::hover_payload(&hover).expect("hover payload");
    assert_eq!(
        payload.blocks,
        vec![
            crate::kernel::services::ports::LspHoverBlock::Markdown("signature".to_string()),
            crate::kernel::services::ports::LspHoverBlock::Code {
                language: Some("rust".to_string()),
                code: "fn demo()".to_string(),
            },
        ]
    );
    let range = payload.range.expect("hover range");
    assert_eq!(range.start.line, 2);
    assert_eq!(range.start.character, 4);
    assert_eq!(range.end.character, 9);
}

#[test]
fn signature_help_payload_preserves_markup_and_parameter_offsets() {
    let help = lsp_types::SignatureHelp {
        signatures: vec![lsp_types::SignatureInformation {
            label: "demo(arg: i32)".to_string(),
            documentation: Some(lsp_types::Documentation::MarkupContent(
                lsp_types::MarkupContent {
                    kind: lsp_types::MarkupKind::Markdown,
                    value: "**docs**".to_string(),
                },
            )),
            parameters: Some(vec![lsp_types::ParameterInformation {
                label: lsp_types::ParameterLabel::LabelOffsets([5, 8]),
                documentation: Some(lsp_types::Documentation::String("arg docs".to_string())),
            }]),
            active_parameter: Some(0),
        }],
        active_signature: Some(0),
        active_parameter: Some(0),
    };

    let payload = super::convert::signature_help_payload(&help).expect("signature help payload");
    assert_eq!(payload.active_signature, Some(0));
    assert_eq!(payload.active_parameter, Some(0));
    assert_eq!(payload.signatures.len(), 1);
    let signature = &payload.signatures[0];
    assert_eq!(signature.label, "demo(arg: i32)");
    assert_eq!(
        signature.documentation,
        Some(crate::kernel::services::ports::LspMarkup::Markdown(
            "**docs**".to_string()
        ))
    );
    assert_eq!(signature.parameters.len(), 1);
    assert_eq!(
        signature.parameters[0].label,
        crate::kernel::services::ports::LspSignatureParameterLabel::Offsets { start: 5, end: 8 }
    );
    assert_eq!(
        signature.parameters[0].documentation,
        Some(crate::kernel::services::ports::LspMarkup::PlainText(
            "arg docs".to_string()
        ))
    );
}

#[test]
fn client_capabilities_enable_definition_link_support() {
    let caps = super::convert::client_capabilities();
    let text_document = caps.text_document.expect("textDocument capabilities");
    let definition = text_document.definition.expect("definition capability");
    assert_eq!(definition.link_support, Some(true));
    let implementation = text_document
        .implementation
        .expect("implementation capability");
    assert_eq!(implementation.link_support, Some(true));
}

#[test]
fn documentation_text_preserves_markup_content_payload() {
    let doc = lsp_types::Documentation::MarkupContent(lsp_types::MarkupContent {
        kind: lsp_types::MarkupKind::Markdown,
        value: "**bold**\n\n`code`".to_string(),
    });

    let text = super::convert::documentation_text(&doc).expect("documentation");
    assert_eq!(text, "**bold**\n\n`code`");
}

#[test]
fn definition_preview_target_uses_location_link_target_range() {
    let uri = lsp_types::Url::parse("file:///tmp/demo.rs").expect("uri");
    let response = lsp_types::GotoDefinitionResponse::Link(vec![lsp_types::LocationLink {
        origin_selection_range: None,
        target_uri: uri,
        target_range: lsp_types::Range::new(
            lsp_types::Position::new(10, 0),
            lsp_types::Position::new(14, 1),
        ),
        target_selection_range: lsp_types::Range::new(
            lsp_types::Position::new(10, 7),
            lsp_types::Position::new(10, 13),
        ),
    }]);

    let target = super::convert::definition_preview_target(response).expect("target");
    assert_eq!(target.anchor_line, 10);
    assert_eq!(target.anchor_column, 7);
    let range = target.range.expect("range");
    assert_eq!(range.start.line, 10);
    assert_eq!(range.end.line, 14);
}

#[test]
fn hover_definition_preview_for_trait_method_stops_before_next_top_level_item() {
    let mut host = KernelServiceHost::new();
    let ctx = host.context();

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("runtime.rs");
    std::fs::write(
        &path,
        r#"pub trait DragDropRules {
    fn payload_for_source(&self, source: &Node) -> Option<DragPayload>;

    fn can_drop(&self, payload: &DragPayload, target: &Node) -> bool;
}

#[derive(Debug, Clone, Copy)]
struct PressedState {
    button: MouseButton,
}
"#,
    )
    .expect("write runtime source");

    let uri = lsp_types::Url::from_file_path(&path).expect("file url");
    let response = lsp_types::GotoDefinitionResponse::Link(vec![lsp_types::LocationLink {
        origin_selection_range: None,
        target_uri: uri,
        target_range: lsp_types::Range::new(
            lsp_types::Position::new(3, 4),
            lsp_types::Position::new(3, 66),
        ),
        target_selection_range: lsp_types::Range::new(
            lsp_types::Position::new(3, 7),
            lsp_types::Position::new(3, 15),
        ),
    }]);

    handle_response(
        LspRequestKind::HoverDefinition {
            session: 42,
            max_lines: 400,
        },
        lsp_server::Response {
            id: lsp_server::RequestId::from(99),
            result: Some(serde_json::to_value(response).expect("serialize definition response")),
            error: None,
        },
        &ctx,
    );

    let msg = host.try_recv().expect("hover definition action");
    match msg.payload {
        crate::kernel::services::KernelMessagePayload::Action(
            crate::kernel::Action::LspHoverDefinitionPreview { session, payload },
        ) => {
            assert_eq!(session, 42);
            assert!(payload
                .title
                .starts_with(&format!("Definition: {}:", path.display())));
            assert_eq!(payload.blocks.len(), 1);
            let code = match &payload.blocks[0] {
                crate::kernel::services::ports::LspHoverBlock::Code { code, .. } => code,
                other => panic!("expected code block, got {:?}", other),
            };
            assert!(
                code.contains("fn can_drop"),
                "missing method signature:\n{code}"
            );
            assert!(
                !code.contains("struct PressedState"),
                "preview should stop at trait method declaration:\n{code}"
            );
        }
        other => panic!("expected hover definition preview action, got {other:?}"),
    }

    assert!(matches!(host.try_recv(), Err(TryRecvError::Empty)));
}

#[test]
fn hover_definition_preview_for_python_function_keeps_decorator_and_stops_before_next_top_level_item(
) {
    let mut host = KernelServiceHost::new();
    let ctx = host.context();

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("runtime.py");
    std::fs::write(
        &path,
        r#"@trace
def build_value(
    value: int,
) -> int:
    return value

class NextItem:
    pass
"#,
    )
    .expect("write python source");

    let uri = lsp_types::Url::from_file_path(&path).expect("file url");
    let response = lsp_types::GotoDefinitionResponse::Link(vec![lsp_types::LocationLink {
        origin_selection_range: None,
        target_uri: uri,
        target_range: lsp_types::Range::new(
            lsp_types::Position::new(1, 0),
            lsp_types::Position::new(4, 16),
        ),
        target_selection_range: lsp_types::Range::new(
            lsp_types::Position::new(1, 4),
            lsp_types::Position::new(1, 15),
        ),
    }]);

    handle_response(
        LspRequestKind::HoverDefinition {
            session: 7,
            max_lines: 400,
        },
        lsp_server::Response {
            id: lsp_server::RequestId::from(100),
            result: Some(serde_json::to_value(response).expect("serialize definition response")),
            error: None,
        },
        &ctx,
    );

    let msg = host.try_recv().expect("hover definition action");
    match msg.payload {
        crate::kernel::services::KernelMessagePayload::Action(
            crate::kernel::Action::LspHoverDefinitionPreview { session, payload },
        ) => {
            assert_eq!(session, 7);
            let code = match &payload.blocks[0] {
                crate::kernel::services::ports::LspHoverBlock::Code { code, .. } => code,
                other => panic!("expected code block, got {:?}", other),
            };
            assert!(
                code.contains("@trace"),
                "missing decorator:
{code}"
            );
            assert!(
                code.contains("def build_value"),
                "missing function:
{code}"
            );
            assert!(
                code.contains("return value"),
                "missing body:
{code}"
            );
            assert!(
                !code.contains("class NextItem"),
                "preview should stop before next top-level item:
{code}"
            );
        }
        other => panic!("expected hover definition preview action, got {other:?}"),
    }

    assert!(matches!(host.try_recv(), Err(TryRecvError::Empty)));
}

#[test]
fn lsp_server_kind_from_settings_key_includes_c_cpp_java() {
    assert_eq!(
        LspServerKind::from_settings_key("clangd"),
        Some(LspServerKind::Clangd)
    );
    assert_eq!(
        LspServerKind::from_settings_key("cpp"),
        Some(LspServerKind::Clangd)
    );
    assert_eq!(
        LspServerKind::from_settings_key("c++"),
        Some(LspServerKind::Clangd)
    );
    assert_eq!(
        LspServerKind::from_settings_key("jdtls"),
        Some(LspServerKind::Jdtls)
    );
    assert_eq!(
        LspServerKind::from_settings_key("java"),
        Some(LspServerKind::Jdtls)
    );
}

#[test]
#[cfg(unix)]
fn rust_analyzer_is_searched_in_path_then_cargo_home_then_rustup() {
    let mut fixture = LaunchFixture::new();
    let found = |fixture: &LaunchFixture| fixture.plan(LanguageId::Rust, "").command;
    let as_command = |path: PathBuf| Some(path.to_string_lossy().into_owned());

    let from_rustup = fixture.install("toolchain/rust-analyzer");
    write_executable(
        &fixture.path("bin/rustup"),
        &format!(
            "#!/bin/sh\n[ \"$1 $2\" = 'which rust-analyzer' ] && echo '{}'\n",
            from_rustup.display()
        ),
    );
    let bin = fixture.path("bin");
    fixture.env.set("PATH", bin);
    assert_eq!(found(&fixture), as_command(from_rustup));

    let from_cargo = fixture.install("cargo/bin/rust-analyzer");
    assert_eq!(found(&fixture), as_command(from_cargo));

    let from_path = fixture.install("bin/rust-analyzer");
    assert_eq!(found(&fixture), as_command(from_path));
}

#[test]
#[cfg(unix)]
fn typescript_server_is_found_in_a_parent_node_modules() {
    let fixture = LaunchFixture::new();
    let server = fixture.install("node_modules/.bin/typescript-language-server");
    for root in ["", "packages/foo"] {
        let plan = fixture.plan(LanguageId::TypeScript, root);
        assert_eq!(plan.command, Some(server.to_string_lossy().into_owned()));
        assert_eq!(plan.args, ["--stdio"]);
    }
}

#[test]
#[cfg(unix)]
fn gopls_is_searched_in_home_and_gopath() {
    let mut fixture = LaunchFixture::new();
    let in_home = fixture.install("home/go/bin/gopls");
    let plan = fixture.plan(LanguageId::Go, "");
    assert_eq!(plan.command, Some(in_home.to_string_lossy().into_owned()));

    let in_gopath = fixture.install("gopath/bin/gopls");
    let gopath = fixture.path("gopath");
    fixture.env.set("GOPATH", gopath);
    let plan = fixture.plan(LanguageId::Go, "");
    assert_eq!(plan.command, Some(in_gopath.to_string_lossy().into_owned()));
}

#[test]
#[cfg(unix)]
fn clangd_and_jdtls_are_found_in_path() {
    let mut fixture = LaunchFixture::new();
    let clangd = fixture.install("bin/clangd");
    let jdtls = fixture.install("bin/jdtls");
    let bin = fixture.path("bin");
    fixture.env.set("PATH", bin);
    for (language, server, args) in [
        (LanguageId::C, &clangd, vec!["--fallback-style=WebKit"]),
        (LanguageId::Cpp, &clangd, vec!["--fallback-style=WebKit"]),
        (LanguageId::Java, &jdtls, vec![]),
    ] {
        let plan = fixture.plan(language, "");
        assert_eq!(plan.command, Some(server.to_string_lossy().into_owned()));
        assert_eq!(plan.args, args, "{language:?}");
    }
}

#[test]
#[cfg(unix)]
fn settings_override_the_default_server_command() {
    let fixture = LaunchFixture::new();
    fixture.install("home/go/bin/gopls");

    let (_, _, options) = fixture.go_command(|service| service);
    assert_eq!(options, Some(serde_json::json!({ "semanticTokens": true })));

    let user = Some(serde_json::json!({ "semanticTokens": false }));
    let per_server = LspServerCommandOverride {
        command: None,
        args: None,
        initialization_options: user.clone(),
    };
    let (_, _, options) = fixture.go_command(|service| {
        service.with_server_command_overrides(
            [(LspServerKind::Gopls, per_server)].into_iter().collect(),
        )
    });
    assert_eq!(options, user);

    let global = fixture.go_command(|service| {
        service.with_command("custom-lsp".to_string(), vec!["--custom".to_string()])
    });
    assert_eq!(
        global,
        ("custom-lsp".to_string(), vec!["--custom".to_string()], None)
    );
}

#[test]
#[cfg(unix)]
fn missing_server_is_looked_up_once_until_settings_are_reloaded() {
    let fixture = LaunchFixture::new();
    let file = fixture.path("main.go");
    let mut host = KernelServiceHost::new();
    let mut service = LspService::new(fixture.dir.path().to_path_buf(), host.context());
    assert!(service.client_for_path_mut(&file).is_none());
    assert!(host.try_recv().is_ok());

    // 之后才装上：不会每次按键都去找，重新加载设置后才生效。
    fixture.install("home/go/bin/gopls");
    assert!(service.client_for_path_mut(&file).is_none());
    assert!(host.try_recv().is_err());

    service.reconfigure(None, Default::default());
    assert!(service.client_for_path_mut(&file).is_some());
}

#[test]
#[cfg(unix)]
fn hover_request_without_definition_preview_sends_only_hover_request() {
    let (mut client, rx) = ready_lsp_client_for_request_tests(LspServerKind::Jdtls);
    let path = PathBuf::from("/tmp/AuthServiceApplication.java");
    client.doc_versions.insert(path.clone(), 1);

    client.request_hover(
        &path,
        crate::kernel::services::ports::LspPosition {
            line: 3,
            character: 5,
        },
        super::HoverRequestOptions {
            include_definition_source: false,
            definition_max_lines: 400,
        },
    );

    let first = rx.recv().expect("first message");
    match first {
        Message::Request(req) => {
            assert_eq!(req.id, lsp_server::RequestId::from(1));
            assert_eq!(req.method, "textDocument/hover");
        }
        other => panic!("expected hover request, got {other:?}"),
    }
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
}

#[test]
#[cfg(unix)]
fn hover_request_with_definition_preview_sends_hover_and_definition_requests() {
    let (mut client, rx) = ready_lsp_client_for_request_tests(LspServerKind::Jdtls);
    let path = PathBuf::from("/tmp/AuthServiceApplication.java");
    client.doc_versions.insert(path.clone(), 1);

    client.request_hover(
        &path,
        crate::kernel::services::ports::LspPosition {
            line: 3,
            character: 5,
        },
        super::HoverRequestOptions {
            include_definition_source: true,
            definition_max_lines: 400,
        },
    );

    let first = rx.recv().expect("first message");
    let second = rx.recv().expect("second message");
    let third = rx.recv().expect("third message");

    match first {
        Message::Request(req) => {
            assert_eq!(req.id, lsp_server::RequestId::from(1));
            assert_eq!(req.method, "textDocument/hover");
        }
        other => panic!("expected hover request, got {other:?}"),
    }
    match second {
        Message::Request(req) => {
            assert_eq!(req.id, lsp_server::RequestId::from(2));
            assert_eq!(req.method, "textDocument/implementation");
        }
        other => panic!("expected implementation preview request, got {other:?}"),
    }
    match third {
        Message::Request(req) => {
            assert_eq!(req.id, lsp_server::RequestId::from(3));
            assert_eq!(req.method, "textDocument/definition");
        }
        other => panic!("expected definition preview request, got {other:?}"),
    }
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
}
