use super::*;
use crate::kernel::services::ports::{
    LspHoverBlock, LspMarkup, LspParameterLabel, LspSignatureHelpPayload, LspSignatureInfo,
};
use crate::kernel::services::KernelServiceHost;
use crate::kernel::state::HoverSection;
use crate::kernel::Action;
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

    fn plan(&self, server: LspServerKind, root: &str) -> launch::LaunchPlan {
        let root = self.path(root);
        launch_plan(self.dir.path(), &LspClientKey { server, root })
    }

    /// `main.go` 实际会用的命令、参数和初始化选项。
    fn go_command(
        &self,
        configure: impl FnOnce(LspService) -> LspService,
    ) -> (String, Vec<String>, Option<serde_json::Value>) {
        let host = KernelServiceHost::new(None);
        let service = LspService::new(self.dir.path().to_path_buf(), host.context());
        let service = configure(service);
        let key = service
            .roots
            .client_key(self.dir.path(), &self.path("main.go"));
        let command = service.resolve_server_command(&key.unwrap());
        command.unwrap()
    }
}

#[cfg(unix)]
fn ready_lsp_client_for_request_tests(
    server: LspServerKind,
) -> (LspClient, std::sync::mpsc::Receiver<Message>) {
    let host = KernelServiceHost::new(None);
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
    let host = KernelServiceHost::new(None);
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
    let host = KernelServiceHost::new(None);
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
fn hover_and_signature_help_are_converted() {
    let hover = lsp_types::Hover {
        contents: lsp_types::HoverContents::Array(vec![
            lsp_types::MarkedString::String("signature".to_string()),
            lsp_types::MarkedString::LanguageString(lsp_types::LanguageString {
                language: "rust".to_string(),
                value: "fn demo()".to_string(),
            }),
        ]),
        range: None,
    };
    let expected = [
        LspHoverBlock::Markdown("signature".to_string()),
        LspHoverBlock::Code {
            language: Some("rust".to_string()),
            code: "fn demo()".to_string(),
        },
    ];
    assert_eq!(convert::hover_blocks(&hover), expected);

    let help = lsp_types::SignatureHelp {
        signatures: vec![lsp_types::SignatureInformation {
            label: "demo(arg: i32)".to_string(),
            documentation: Some(lsp_types::Documentation::String("docs".to_string())),
            parameters: Some(vec![lsp_types::ParameterInformation {
                label: lsp_types::ParameterLabel::LabelOffsets([5, 8]),
                documentation: None,
            }]),
            active_parameter: None,
        }],
        active_signature: Some(0),
        active_parameter: Some(0),
    };
    let expected = LspSignatureHelpPayload {
        signatures: vec![LspSignatureInfo {
            label: "demo(arg: i32)".to_string(),
            documentation: Some(LspMarkup::PlainText("docs".to_string())),
            parameters: vec![LspParameterLabel::Offsets { start: 5, end: 8 }],
        }],
        active_signature: Some(0),
        active_parameter: Some(0),
    };
    assert_eq!(convert::signature_help_payload(&help), Some(expected));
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

/// 服务器说定义在 `source` 的 `range`（行、列）时，悬浮窗里显示的源码。
fn definition_preview(file: &str, source: &str, range: [(u32, u32); 2]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(file);
    std::fs::write(&path, source).unwrap();
    let [start, end] = range.map(|(line, col)| lsp_types::Position::new(line, col));
    let link = lsp_types::LocationLink {
        origin_selection_range: None,
        target_uri: lsp_types::Url::from_file_path(&path).unwrap(),
        target_range: lsp_types::Range::new(start, end),
        target_selection_range: lsp_types::Range::new(start, start),
    };
    let host = KernelServiceHost::new(None);
    let kind = LspRequestKind::HoverDefinition {
        session: 42,
        max_lines: 400,
    };
    let link = lsp_types::GotoDefinitionResponse::Link(vec![link]);
    let response = lsp_server::Response::new_ok(99.into(), link);
    handle_response(kind, response, &host.context());

    let action = host.next_action();
    let Some(Action::LspHover {
        session: 42,
        section: HoverSection::Definition,
        blocks,
    }) = action
    else {
        panic!("expected a definition preview, got {action:?}");
    };
    assert!(host.next_action().is_none());
    let [LspHoverBlock::PlainText(title), LspHoverBlock::Code { code, .. }] = &blocks[..] else {
        panic!("expected a title and code, got {blocks:?}");
    };
    assert!(title.starts_with(&format!("Definition: {}:", path.display())));
    code.clone()
}

#[test]
fn definition_previews_show_exactly_the_definition() {
    let rust =
        "trait Rules {\n    fn a(&self);\n\n    fn b(&self) -> bool;\n}\n\nstruct Next {\n}\n";
    let code = definition_preview("a.rs", rust, [(3, 4), (3, 24)]);
    assert_eq!(code, "    fn b(&self) -> bool;");

    let python = "@trace\ndef f(\n    x: int,\n) -> int:\n    return x\n\nclass Next:\n    pass\n";
    let code = definition_preview("a.py", python, [(1, 0), (4, 12)]);
    assert_eq!(code, "@trace\ndef f(\n    x: int,\n) -> int:\n    return x");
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
    let found = |fixture: &LaunchFixture| fixture.plan(LspServerKind::RustAnalyzer, "").command;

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
    assert_eq!(found(&fixture), Some(from_rustup));

    let from_cargo = fixture.install("cargo/bin/rust-analyzer");
    assert_eq!(found(&fixture), Some(from_cargo));

    let from_path = fixture.install("bin/rust-analyzer");
    assert_eq!(found(&fixture), Some(from_path));
}

#[test]
#[cfg(unix)]
fn typescript_server_is_found_in_a_parent_node_modules() {
    let fixture = LaunchFixture::new();
    let server = fixture.install("node_modules/.bin/typescript-language-server");
    for root in ["", "packages/foo"] {
        let plan = fixture.plan(LspServerKind::TypeScriptLanguageServer, root);
        assert_eq!(plan.command.as_ref(), Some(&server));
        assert_eq!(plan.args, ["--stdio"]);
    }
}

#[test]
#[cfg(unix)]
fn gopls_is_searched_in_home_and_gopath() {
    let mut fixture = LaunchFixture::new();
    let in_home = fixture.install("home/go/bin/gopls");
    let plan = fixture.plan(LspServerKind::Gopls, "");
    assert_eq!(plan.command, Some(in_home));

    let in_gopath = fixture.install("gopath/bin/gopls");
    let gopath = fixture.path("gopath");
    fixture.env.set("GOPATH", gopath);
    let plan = fixture.plan(LspServerKind::Gopls, "");
    assert_eq!(plan.command, Some(in_gopath));
}

#[test]
#[cfg(unix)]
fn clangd_and_jdtls_are_found_in_path() {
    let mut fixture = LaunchFixture::new();
    let clangd = fixture.install("bin/clangd");
    let jdtls = fixture.install("bin/jdtls");
    let bin = fixture.path("bin");
    fixture.env.set("PATH", bin);
    let plan = fixture.plan(LspServerKind::Clangd, "");
    assert_eq!(plan.command, Some(clangd));
    assert_eq!(plan.args, ["--fallback-style=WebKit"]);
    let plan = fixture.plan(LspServerKind::Jdtls, "");
    assert_eq!(plan.command, Some(jdtls));
    assert!(plan.args.is_empty());
}

#[test]
#[cfg(unix)]
fn settings_override_the_default_server_command() {
    let fixture = LaunchFixture::new();
    fixture.install("home/go/bin/gopls");

    let (_, _, options) = fixture.go_command(|service| service);
    assert_eq!(options, None);

    let user = Some(serde_json::json!({ "staticcheck": true }));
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
    let host = KernelServiceHost::new(None);
    let mut service = LspService::new(fixture.dir.path().to_path_buf(), host.context());
    assert!(service.client_for_path_mut(&file).is_none());
    assert!(host.next_action().is_some());

    // 之后才装上：不会每次按键都去找，重新加载设置后才生效。
    fixture.install("home/go/bin/gopls");
    assert!(service.client_for_path_mut(&file).is_none());
    assert!(host.next_action().is_none());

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
