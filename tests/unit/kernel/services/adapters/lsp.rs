use super::answers::action_for;
use super::process::Outbox;
use super::reader::Reader;
use super::requests::LspRequestKind;
use super::*;
use crate::kernel::services::ports::{
    LspCommand, LspHoverBlock, LspInsertTextFormat, LspMarkup, LspParameterLabel, LspPosition,
    LspPositionEncoding, LspRange, LspSignatureHelpPayload, LspSignatureInfo,
};
use crate::kernel::services::KernelServiceHost;
use crate::kernel::state::HoverSection;
use crate::kernel::symbol_card::{SymbolQuestions, UsageRow, Usages};
use crate::test_support::{write_executable, TestEnv};
use convert::{definition_target, hover_blocks, resolved_completion};
use lsp_server::{ErrorCode, Message, Response};
use serde_json::json;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

/// 找语言服务器用的临时工作区。查找范围全部限制在其中，不受本机装了什么影响。
struct LaunchFixture {
    dir: tempfile::TempDir,
    env: TestEnv,
}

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

    fn service(&self, launch: LspLaunchSettings) -> (LspService, KernelServiceHost) {
        let host = KernelServiceHost::new(None);
        let service = LspService::new(self.dir.path().to_path_buf(), launch, host.context());
        (service, host)
    }

    /// 打开 `main.go` 时实际会用的命令。
    fn go_command(&self, launch: LspLaunchSettings) -> LaunchCommand {
        let (service, _host) = self.service(launch);
        let root = self.dir.path().to_path_buf();
        let server = LspServerKind::Gopls;
        let command = service.launch_command(&LspClientKey { server, root });
        command.expect("gopls is installed")
    }
}

fn client() -> LspClient {
    let key = LspClientKey {
        server: LspServerKind::RustAnalyzer,
        root: PathBuf::from("."),
    };
    let ctx = KernelServiceHost::new(None).context();
    LspClient::new(key, PathBuf::from("."), LaunchCommand::default(), ctx)
}

const FILE: &str = "/tmp/a.rs";
const UTF8: LspPositionEncoding = LspPositionEncoding::Utf8;

/// 已经连上、打开了 `FILE` 的客户端，和它发出去的消息。
fn connected_client() -> (LspClient, Receiver<Message>) {
    let (tx, rx) = channel();
    let mut outbox = Outbox::new(tx);
    outbox.finish_handshake();
    rx.try_recv().expect("initialized");
    let child = std::process::Command::new("/bin/sleep").arg("30").spawn();
    let mut client = client();
    client.process = Some(LspProcess {
        started: Instant::now(),
        outbox: Arc::new(Mutex::new(outbox)),
        child: child.expect("spawn a process"),
    });
    client.doc_versions.insert(PathBuf::from(FILE), 1);
    (client, rx)
}

/// 发出去的消息：请求写成“编号 方法”，撤销写成“cancel 编号”。
fn sent(rx: &Receiver<Message>) -> Vec<String> {
    let messages = rx.try_iter().map(|msg| match msg {
        Message::Request(request) => format!("{} {}", request.id, request.method),
        Message::Notification(notification) if notification.method == "$/cancelRequest" => {
            format!("cancel {}", notification.params["id"])
        }
        Message::Notification(notification) => notification.method,
        Message::Response(response) => format!("answer {}", response.id),
    });
    messages.collect()
}

#[test]
fn a_server_that_keeps_crashing_is_restarted_less_and_less_often() {
    for (ran_for, longest) in [(0, 5000), (60, 200)] {
        let (mut client, _rx) = connected_client();
        client.restart_attempts = 5;
        assert!(client.ensure_started());
        let process = client.process.as_mut().unwrap();
        process.started -= Duration::from_secs(ran_for);
        lock(&process.outbox).fail();
        assert!(!client.ensure_started());
        let until = client.restart_backoff_until.unwrap();
        let delay = until.saturating_duration_since(Instant::now());
        let longest = Duration::from_millis(longest);
        assert!(delay <= longest && delay > longest / 2, "{delay:?}");
    }
}

#[test]
fn a_log_line_in_another_encoding_does_not_end_the_log() {
    let lines = process::text_lines(&b"ok\n\xff\xfe\nafter\n"[..]);
    assert_eq!(
        lines.collect::<Vec<_>>(),
        ["ok", "\u{fffd}\u{fffd}", "after"]
    );
}

#[test]
fn a_failed_server_is_not_restarted_right_away() {
    let mut client = client();
    client.schedule_restart_backoff();
    assert!(!client.ensure_started());
    assert!(client.process.is_none());

    for _ in 0..16 {
        client.schedule_restart_backoff();
    }
    let until = client.restart_backoff_until.unwrap();
    let delay = until.saturating_duration_since(Instant::now());
    assert!(delay > Duration::from_secs(4) && delay <= Duration::from_secs(5));
}

#[test]
fn messages_wait_for_the_handshake_and_keep_their_order() {
    let notification = |method: &str| {
        let method = method.to_string();
        Message::Notification(lsp_server::Notification::new(method, ()))
    };
    let (tx, rx) = channel();
    let mut outbox = Outbox::new(tx);
    outbox.send_now(notification("handshake"));
    outbox.send(notification("open"));
    outbox.send(notification("change"));
    assert_eq!(sent(&rx), ["handshake"]);

    outbox.finish_handshake();
    outbox.send(notification("save"));
    assert_eq!(sent(&rx), ["initialized", "open", "change", "save"]);
}

#[test]
fn only_the_latest_request_of_a_kind_is_waited_for() {
    let (mut client, rx) = connected_client();
    let path = Path::new(FILE);
    let at = LspPosition {
        line: 3,
        character: 5,
    };

    client.request_references(path, at);
    client.request_folding_range(path, 1);
    client.request_references(path, at);
    assert_eq!(
        sent(&rx),
        [
            "1 textDocument/references",
            "2 textDocument/foldingRange",
            "cancel 1",
            "3 textDocument/references",
        ]
    );
    let answer = |id: i32| lock(&client.in_flight).remove(&id.into());
    assert!(answer(1).is_none());
    assert!(matches!(answer(3), Some(LspRequestKind::References)));
    assert!(answer(3).is_none());

    // 命令有副作用，不能互相顶替。
    let command = |command: &str| LspCommand {
        command: command.to_string(),
        arguments: Vec::new(),
    };
    client.execute_command(command("a"));
    client.execute_command(command("b"));
    let execute = "workspace/executeCommand";
    assert_eq!(sent(&rx), [format!("4 {execute}"), format!("5 {execute}")]);

    // 服务器还不知道的文档，问了也没有用。
    client.request_references(Path::new("/tmp/other.rs"), at);
    assert_eq!(sent(&rx), [""; 0]);
}

#[test]
fn a_hover_asks_for_source_only_when_wanted_and_is_cancelled_as_a_whole() {
    let (mut client, rx) = connected_client();
    let path = Path::new(FILE);
    let at = LspPosition {
        line: 3,
        character: 5,
    };

    client.server = LspServerKind::TypeScriptLanguageServer;
    client.request_hover(path, at, Some(400), UnsavedFiles::default());
    assert_eq!(
        sent(&rx),
        [
            "1 textDocument/hover",
            "2 textDocument/implementation",
            "3 textDocument/definition",
        ]
    );
    client.request_hover(path, at, None, UnsavedFiles::default());
    assert_eq!(
        sent(&rx),
        ["cancel 1", "cancel 2", "cancel 3", "4 textDocument/hover"]
    );
    client.cancel_hover();
    assert_eq!(sent(&rx), ["cancel 4"]);
}

/// 问 `FILE` 里的一个符号，它的定义在 `path` 里，提到两种类型。
fn ask_about_symbol(client: &mut LspClient, rx: &Receiver<Message>, path: &str) -> Vec<String> {
    let at = |line| LspPosition { line, character: 5 };
    client.request_hover(Path::new(FILE), at(3), Some(400), UnsavedFiles::default());
    let session = client.hover.as_ref().expect("a hover").session;
    let asked = |rx| {
        let sent = sent(rx).into_iter();
        let requests = sent.filter(|sent| !sent.starts_with("cancel"));
        let methods = requests.map(|sent| sent.split(' ').nth(1).unwrap().to_string());
        methods.collect::<Vec<_>>()
    };
    assert_eq!(asked(rx), ["textDocument/hover", "textDocument/definition"]);
    let questions = SymbolQuestions {
        path: PathBuf::from(path),
        type_names: vec![at(7), at(8)],
        usages: true,
        ..Default::default()
    };
    // 上一次悬停的定义来晚了，不再接着问。
    client.request_hover_details(session - 1, questions.clone());
    assert_eq!(sent(rx), [""; 0]);
    client.request_hover_details(session, questions);
    asked(rx)
}

#[test]
fn a_symbol_is_asked_about_in_two_rounds() {
    let (mut client, rx) = connected_client();
    let every_type = [
        "textDocument/definition",
        "textDocument/definition",
        "textDocument/references",
    ];
    assert_eq!(
        ask_about_symbol(&mut client, &rx, "/tmp/other.rs"),
        every_type
    );
    client.cancel_hover();
    assert_eq!(
        sent(&rx),
        ["cancel 1", "cancel 2", "cancel 3", "cancel 4", "cancel 5"]
    );
}

#[test]
fn clangd_is_only_asked_about_files_it_has_open() {
    let (mut client, rx) = connected_client();
    client.server = LspServerKind::Clangd;
    let value_type = ["textDocument/typeDefinition", "textDocument/references"];
    assert_eq!(
        ask_about_symbol(&mut client, &rx, "/tmp/other.h"),
        value_type
    );
    assert_eq!(ask_about_symbol(&mut client, &rx, FILE).len(), 3);
}

#[test]
fn a_clicked_type_is_asked_about_where_it_is_written() {
    let project = Project::new();
    let digest = project.dir.path().join("digest.rs");
    let at = DIGEST.find("Digest").unwrap();
    let requests = ["textDocument/hover", "textDocument/definition"];
    let follow = |server| {
        let (mut client, rx) = connected_client();
        client.server = server;
        client.follow_hover(&digest, at, UTF8);
        assert_eq!(sent(&rx), [""; 0], "nothing is being shown");
        client.hover = Some(Arc::clone(&project.origin));
        client.follow_hover(&digest, at, UTF8);
        let origin = client.hover.clone().unwrap();
        assert_eq!(
            (&origin.home, &origin.path),
            (&project.origin.home, &digest)
        );
        assert_eq!((origin.position.line, origin.position.character), (1, 9));
        let methods = sent(&rx).into_iter();
        let methods = methods.map(|sent| sent.rsplit(' ').next().unwrap().to_string());
        methods.collect::<Vec<_>>()
    };
    assert_eq!(follow(LspServerKind::RustAnalyzer), requests);
    // clangd 只回答打开着的文件，问完就关掉。
    let opened = [
        "textDocument/didOpen",
        requests[0],
        requests[1],
        "textDocument/references",
        "textDocument/didClose",
    ];
    assert_eq!(follow(LspServerKind::Clangd), opened);
}

#[test]
fn slow_usages_are_given_up() {
    let (mut client, rx) = connected_client();
    ask_about_symbol(&mut client, &rx, FILE);
    client.give_up_slow_usages();
    assert_eq!(sent(&rx), [""; 0]);
    let origin = client.hover.clone().unwrap();
    let until = Instant::now() - Duration::from_millis(100);
    let kind = LspRequestKind::HoverUsages {
        origin,
        defined: None,
        until,
    };
    lock(&client.in_flight).insert(99, kind);
    client.give_up_slow_usages();
    assert_eq!(sent(&rx), ["cancel 99"]);
}

/// 一个小工程，`values.rs` 是打开着的文件，改过还没保存。
struct Project {
    dir: tempfile::TempDir,
    origin: Arc<HoverOrigin>,
}

const VALUES: &str = "\
use crate::digest::Digest;

pub struct Values {
    /// Finds what is already there.
    by_digest: HashMap<Digest, ValueId>,
}

impl Values {
    fn open(&mut self) {
        self.by_digest.get(1);
        self.by_digest.insert(1);
    }
}

mod tests {
    fn opens() {
        values.by_digest.len();
    }
}
";
const DIGEST: &str = "\
/// What a value is computed from.
pub type Digest = [u8; 32];

pub struct ValueId(u64);

fn elsewhere(values: Values) {
    values.by_digest.clear();
}

struct Entry {
    id: ValueId,
}

struct Marker;
";

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("sub/tests")).unwrap();
        // 磁盘上的还是旧的，行号对不上。
        std::fs::write(root.join("values.rs"), "// old\n").unwrap();
        for file in ["digest.rs", "sub/other.rs", "sub/tests/a.rs"] {
            std::fs::write(root.join(file), DIGEST).unwrap();
        }
        let path = root.join("values.rs");
        let origin = Arc::new(HoverOrigin {
            session: 42,
            server: LspServerKind::RustAnalyzer,
            unsaved: [(path.clone(), ropey::Rope::from_str(VALUES))]
                .into_iter()
                .collect(),
            home: path.clone(),
            path,
            files: Default::default(),
            position: LspPosition {
                line: 9,
                character: 13,
            },
            project: root,
        });
        Self { dir, origin }
    }

    /// `file` 里第 `line` 行（从 0 数起）第一次出现 `name` 的地方。
    fn place(&self, file: &str, line: u32, name: &str) -> serde_json::Value {
        let path = self.dir.path().join(file);
        let text = if file == "values.rs" { VALUES } else { DIGEST };
        let column = text.lines().nth(line as usize).unwrap().find(name).unwrap();
        let start = lsp_types::Position::new(line, column as u32);
        let uri = lsp_types::Url::from_file_path(path).unwrap();
        json!({ "uri": uri, "range": lsp_types::Range::new(start, start) })
    }
}

#[test]
fn a_definition_becomes_a_card_and_more_questions() {
    let project = Project::new();
    let kind = LspRequestKind::HoverSymbol {
        origin: Arc::clone(&project.origin),
    };
    let answer = json!([project.place("values.rs", 4, "by_digest")]);
    let Some(Action::LspHoverCard {
        session: 42,
        card,
        questions,
        ..
    }) = action_for(kind, answer, UTF8)
    else {
        panic!("expected a card");
    };
    assert_eq!(
        card.signature[0].text,
        "by_digest: HashMap<Digest, ValueId>"
    );
    assert_eq!(card.place, "values.rs:5");
    assert_eq!(card.comment, "Finds what is already there.");
    let columns = questions
        .type_names
        .iter()
        .map(|at| (at.line, at.character));
    assert_eq!(columns.collect::<Vec<_>>(), [(4, 15), (4, 23), (4, 31)]);
    assert!(questions.usages && !questions.implementation && !questions.value_type);

    // 工程外面的只说在哪里。
    let outside = lsp_types::Url::from_file_path("/usr/lib/hash/map.rs").unwrap();
    let range = lsp_types::Range::default();
    let kind = LspRequestKind::HoverSymbol {
        origin: Arc::clone(&project.origin),
    };
    let answer = json!([{ "uri": outside, "range": range }]);
    let Some(Action::LspHoverCard {
        card, questions, ..
    }) = action_for(kind, answer, UTF8)
    else {
        panic!("expected a card");
    };
    assert_eq!(
        (card.place.as_str(), card.signature.len()),
        ("…/hash/map.rs:1", 0)
    );
    assert!(questions.type_names.is_empty() && !questions.usages);
}

#[test]
fn an_implementation_is_placed_relative_to_the_current_file() {
    let project = Project::new();
    let kind = LspRequestKind::HoverImplementation {
        session: 42,
        max_lines: 2,
        origin: Some(Arc::clone(&project.origin)),
        defined: Some((project.dir.path().join("digest.rs"), 5)),
    };
    // 定义本身不算实现。
    let answer = json!([
        project.place("digest.rs", 5, "elsewhere"),
        project.place("sub/other.rs", 5, "elsewhere"),
    ]);
    let Some(Action::LspHover { blocks, .. }) = action_for(kind, answer, UTF8) else {
        panic!("expected the implementation");
    };
    let [LspHoverBlock::PlainText(title), LspHoverBlock::Code { code, .. }] = &blocks[..] else {
        panic!("expected a title and code, got {blocks:?}");
    };
    assert_eq!(title, "Implementation: sub/other.rs:6");
    assert_eq!(code.lines().count(), 2);
}

#[test]
fn places_are_written_as_short_as_is_clear() {
    let origin = Project::new().origin;
    let origin = HoverOrigin {
        home: origin.project.join("src/core/values.rs"),
        project: origin.project.clone(),
        path: origin.path.clone(),
        unsaved: UnsavedFiles::default(),
        files: Default::default(),
        ..*origin
    };
    let place = |path: &str| origin.place(&origin.project.join(path), 6);
    assert_eq!(place("src/core/rank.rs"), "rank.rs:7");
    assert_eq!(place("src/core/engine/a.rs"), "engine/a.rs:7");
    assert_eq!(place("src/api/dtype.rs"), "src/api/dtype.rs:7");
    let deep = "src/wayland/protocols/constraints/pointer.c";
    assert_eq!(place(deep), "…/constraints/pointer.c:7");
    assert_eq!(place("/usr/lib/hash/map.rs"), "…/hash/map.rs:7");
}

#[test]
fn other_crates_in_the_opened_folder_are_ours_too() {
    let fixture = LaunchFixture::new();
    let (service, _host) = fixture.service(LspLaunchSettings::default());
    let opened = fixture.dir.path();
    assert_eq!(service.project_of(&opened.join("crates/core")), opened);
    let elsewhere = Path::new("/usr/lib/go/src");
    assert_eq!(service.project_of(elsewhere), elsewhere);

    let project = Project::new();
    let is_own = |path: &str| project.origin.is_own(&project.dir.path().join(path));
    assert!(is_own("crates/api/src/dtype.rs"));
    assert!(!is_own(".cargo/registry/src/serde/lib.rs"));
    assert!(!project.origin.is_own(Path::new("/usr/lib/map.rs")));
}

#[test]
fn only_types_that_say_something_get_a_note() {
    let project = Project::new();
    let note = |line, name| {
        let origin = Arc::clone(&project.origin);
        let kind = LspRequestKind::HoverType { origin, order: 1 };
        let answer = json!([project.place("digest.rs", line, name)]);
        let Some(Action::LspHoverTypes {
            order: 1,
            mut notes,
            ..
        }) = action_for(kind, answer, UTF8)
        else {
            panic!("expected type notes");
        };
        assert!(notes.len() <= 1);
        notes.pop()
    };
    let digest = note(1, "Digest").unwrap();
    assert_eq!(digest.name, "Digest");
    assert_eq!(digest.summary.text, "Digest = [u8; 32]");
    assert_eq!(digest.comment, "What a value is computed from.");
    assert!(digest.members.is_empty() && digest.path.ends_with("digest.rs"));
    // 没有注释，但看得到里面有什么。
    let entry = note(9, "Entry").unwrap();
    let members = entry.members.iter().map(|line| line.text.as_str());
    let expected = ["struct Entry {", "    id: ValueId,", "}"];
    assert_eq!(members.collect::<Vec<_>>(), expected);
    // 光有个名字。
    assert_eq!(note(13, "Marker"), None);
}

#[test]
fn a_few_usages_are_listed_one_by_one_and_many_by_function() {
    let project = Project::new();
    let usages = |answer| {
        let origin = Arc::clone(&project.origin);
        let kind = LspRequestKind::HoverUsages {
            origin,
            defined: None,
            until: Instant::now(),
        };
        match action_for(kind, answer, UTF8) {
            Some(Action::LspHoverUsages {
                session: 42,
                usages,
            }) => usages,
            other => panic!("expected usages, got {other:?}"),
        }
    };
    let rows = |usages: &Usages| {
        let rows = usages.rows.iter();
        let rows = rows.map(|row| (row.place.clone(), row.function.clone(), row.count));
        rows.collect::<Vec<_>>()
    };
    let row = |place: &str, function: &str, count| (place.to_string(), function.to_string(), count);
    let elsewhere = |file| project.place(file, 6, "by_digest");
    let here = |line| project.place("values.rs", line, "by_digest");
    let mut answer = vec![
        elsewhere("sub/tests/a.rs"),
        elsewhere("sub/other.rs"),
        elsewhere("digest.rs"),
        here(16),
        here(10),
        here(9),
        project.place("values.rs", 0, "Digest"),
        project.place("values.rs", 7, "Values"),
    ];
    let few = usages(json!(answer));
    let expected = [
        row("10", "open", 1),
        row("11", "open", 1),
        row("digest.rs:7", "elsewhere", 1),
        row("sub/other.rs:7", "elsewhere", 1),
    ];
    assert_eq!(rows(&few), expected);
    assert_eq!(few.rows[0].code.text, "self.by_digest.get(1);");
    // 点函数名要去的地方。
    let declared = |row: &UsageRow, source: &str| {
        let (path, at) = row.declared.clone().unwrap();
        let name: String = source.chars().skip(at).take(row.function.len()).collect();
        assert_eq!(name, row.function);
        path
    };
    assert_eq!(declared(&few.rows[1], VALUES), project.origin.home);
    assert!(declared(&few.rows[2], DIGEST).ends_with("digest.rs"));
    // 引入和 `impl` 那两行不算用到。
    assert_eq!((few.total, few.in_tests, few.more), (8, 2, 2));

    answer.push(project.place("values.rs", 8, "open"));
    answer.push(project.place("values.rs", 11, "}"));
    let many = usages(json!(answer));
    let expected = [
        row("9", "open", 4),
        row("digest.rs:7", "elsewhere", 1),
        row("sub/other.rs:7", "elsewhere", 1),
    ];
    assert_eq!(rows(&many), expected);
    assert_eq!((many.total, many.in_tests, many.more), (10, 2, 2));
}

#[test]
fn descriptions_keep_the_code_and_the_docs() {
    let tidy = |server, text: &str| {
        let blocks = description::tidy(
            server,
            "found",
            vec![LspHoverBlock::Markdown(text.to_string())],
        );
        let shown = blocks.into_iter().map(|block| match block {
            LspHoverBlock::Code { code, .. } => format!("<{}>", code.trim()),
            LspHoverBlock::Markdown(text) | LspHoverBlock::PlainText(text) => text,
        });
        shown.collect::<Vec<_>>()
    };
    let rust = "\n```rust\nlet id: ValueId\n```\n\n---\n\nsize = 8, align = 0x8, no Drop";
    assert_eq!(
        tidy(LspServerKind::RustAnalyzer, rust),
        ["<let id: ValueId>"]
    );
    let rust = "```rust\nm\n```\n\n```rust\nfn a()\n```\n\n---\n\nDocs.\n\n```rust\na();\n---\n```";
    let docs = "Docs.\n\n```rust\na();\n---\n```";
    assert_eq!(
        tidy(LspServerKind::RustAnalyzer, rust),
        ["<m\nfn a()>", docs]
    );

    let go = "```go\ntype T struct\n```\n\n---\n\nT is it.\n\n\n```go\nfunc (t *T) A()\n```";
    assert_eq!(
        tidy(LspServerKind::Gopls, go),
        ["<type T struct>", "T is it.", "<func (t *T) A()>"]
    );

    let c = "### function `get`  \nprovided by `\"a.h\"`  \n\n---\n→ `void`  \nParameters:  \n- `int x (aka long)`\n\nGets it:  \n- quickly\n\n---\n```cpp\nvoid get(int x)\n```";
    assert_eq!(
        tidy(LspServerKind::Clangd, c),
        ["<void get(int x)>", "Gets it:\n- quickly"]
    );
    let c =
        "### enumerator `NONE`  \n\n---\nType: `int`  \nValue = `0`  \n\n---\n```cpp\nNONE\n```";
    assert_eq!(tidy(LspServerKind::Clangd, c), ["<NONE>", "Value = `0`"]);
}

#[test]
fn python_descriptions_read_like_declarations() {
    let tidy = |text: &str| {
        let blocks = vec![LspHoverBlock::Markdown(text.to_string())];
        let blocks = description::tidy(LspServerKind::Python, "found", blocks);
        let shown = blocks.into_iter().map(|block| match block {
            LspHoverBlock::Code { code, .. } => format!("<{code}>"),
            LspHoverBlock::Markdown(text) | LspHoverBlock::PlainText(text) => text,
        });
        shown.collect::<Vec<_>>()
    };
    let code = |code: &str| tidy(&format!("```python\n{code}\n```"));
    // ty 只说类型，pyright 用括号写着是什么。
    assert_eq!(code("Entry | None"), ["<found: Entry | None>"]);
    assert_eq!(code("(variable) found: Entry"), ["<found: Entry>"]);
    assert_eq!(code("(a, b) -> int"), ["<found: (a, b) -> int>"]);
    assert_eq!(code("found"), ["<class found>"]);
    let docs = "```python\ndef found(self) -> int\n```\n---\nfound() -&gt; int";
    assert_eq!(tidy(docs), ["<def found(self) -> int>", "found() -> int"]);
}

#[test]
fn changes_are_incremental_only_right_after_the_known_version() {
    let (mut client, rx) = connected_client();
    let path = Path::new(FILE);
    let at = LspPosition {
        line: 0,
        character: 0,
    };
    let change = LspTextChange {
        range: Some(LspRange { start: at, end: at }),
        text: "a".to_string(),
    };
    let mut content = |version, changes| {
        client.sync_document(path, version, changes, || "full".to_string());
        rx.try_iter().next().map(|msg| match msg {
            Message::Notification(msg) => msg.params["contentChanges"][0]["text"].clone(),
            other => panic!("unexpected {other:?}"),
        })
    };
    assert_eq!(content(1, vec![change.clone()]), None);
    assert_eq!(content(2, vec![change.clone()]), Some(json!("a")));
    assert_eq!(content(4, vec![change]), Some(json!("full")));
    assert_eq!(content(5, Vec::new()), Some(json!("full")));
}

#[test]
fn an_empty_answer_clears_lists_and_tells_a_waiting_user() {
    use LspRequestKind as Kind;
    let null = || serde_json::Value::Null;
    assert!(matches!(
        action_for(Kind::References, null(), UTF8),
        Some(Action::LspReferences { items }) if items.is_empty()
    ));
    assert!(matches!(
        action_for(Kind::Completion, null(), UTF8),
        Some(Action::LspCompletion { items, is_incomplete: false }) if items.is_empty()
    ));
    assert!(matches!(
        action_for(Kind::Hover { session: 7, origin: None }, null(), UTF8),
        Some(Action::LspHover { session: 7, blocks, .. }) if blocks.is_empty()
    ));
    let (path, version, versions) = (PathBuf::from(FILE), None, DocVersions::default());
    for (kind, text) in [
        (Kind::Definition, "No definition found"),
        (Kind::Rename { versions }, "Nothing to rename here"),
        (Kind::Format { path, version }, "Nothing to format"),
    ] {
        let action = action_for(kind, null(), UTF8);
        assert!(matches!(action, Some(Action::ShowNotice(shown)) if shown == text));
    }
    for kind in [Kind::CompletionResolve { item_id: 1 }, Kind::ExecuteCommand] {
        assert!(action_for(kind.clone(), null(), UTF8).is_none(), "{kind:?}");
    }
}

fn reader(host: &KernelServiceHost) -> Reader {
    Reader {
        name: "rust-analyzer",
        server: LspServerKind::RustAnalyzer,
        root: PathBuf::from("."),
        ctx: host.context(),
        init_id: 0.into(),
        outbox: Arc::new(Mutex::new(Outbox::new(channel().0))),
        in_flight: Default::default(),
        exiting: Default::default(),
        workspace_folder: lsp_types::WorkspaceFolder {
            uri: "file:///tmp".parse().unwrap(),
            name: String::new(),
        },
        encoding: Default::default(),
        is_loading: Default::default(),
        is_indexing: Default::default(),
    }
}

#[test]
fn finding_nothing_does_not_count_until_the_project_is_loaded() {
    let host = KernelServiceHost::new(None);
    let reader = reader(&host);
    let actions = || std::iter::from_fn(|| host.next_action()).collect::<Vec<_>>();
    let answer = |kind: LspRequestKind, result: Value| {
        lock(&reader.in_flight).insert(1, kind);
        reader.on_response(Response::new_ok(1.into(), result));
        actions()
    };
    let load = |quiescent: bool| {
        let status = json!({ "health": "ok", "quiescent": quiescent, "message": null });
        let method = "experimental/serverStatus".to_string();
        reader.on_notification(lsp_server::Notification::new(method, status));
        assert!(matches!(
            actions()[..],
            [Action::LspLoading { is_loading, .. }] if is_loading != quiescent
        ));
    };

    load(false);
    for result in [Value::Null, json!([])] {
        let actions = answer(LspRequestKind::Definition, result);
        let command = crate::core::Command::LspDefinition;
        assert!(
            matches!(&actions[..], [Action::LspNotReadyToAnswer { command: asked }] if *asked == command)
        );
    }
    let place = json!([{ "uri": "file:///a.rs", "range": lsp_types::Range::default() }]);
    let found = answer(LspRequestKind::Definition, place);
    assert!(matches!(found[..], [Action::LspDefinition { .. }]));
    // 别的请求没有人在等，照旧。
    let hint = answer(LspRequestKind::SignatureHelp, Value::Null);
    assert!(matches!(hint[..], [Action::LspSignatureHelp { .. }]));

    load(true);
    let nothing = answer(LspRequestKind::Definition, Value::Null);
    assert!(matches!(nothing[..], [Action::ShowNotice(_)]));
}

#[test]
fn usages_found_before_the_index_is_done_are_marked() {
    let host = KernelServiceHost::new(None);
    let reader = reader(&host);
    let is_partial = || {
        let origin = Arc::clone(&Project::new().origin);
        let kind = LspRequestKind::HoverUsages {
            origin,
            defined: None,
            until: Instant::now(),
        };
        lock(&reader.in_flight).insert(1, kind);
        reader.on_response(Response::new_ok(1.into(), json!([])));
        std::iter::from_fn(|| host.next_action()).find_map(|action| match action {
            Action::LspHoverUsages { usages, .. } => Some(usages.is_partial),
            _ => None,
        })
    };
    let report = |value: serde_json::Value| {
        let params = json!({ "token": "backgroundIndexProgress", "value": value });
        let method = "$/progress".to_string();
        reader.on_notification(lsp_server::Notification::new(method, params));
    };
    assert_eq!(is_partial(), Some(false));
    report(json!({ "kind": "begin", "title": "indexing" }));
    assert_eq!(is_partial(), Some(true));
    report(json!({ "kind": "end" }));
    assert_eq!(is_partial(), Some(false));
}

#[test]
fn a_failed_request_is_explained_or_asked_again() {
    let host = KernelServiceHost::new(None);
    let reader = reader(&host);
    let fail = |kind: LspRequestKind, code: ErrorCode| {
        lock(&reader.in_flight).insert(1, kind);
        let message = "no such name\ndetails".to_string();
        reader.on_response(Response::new_err(1.into(), code as i32, message));
        std::iter::from_fn(|| host.next_action()).collect::<Vec<_>>()
    };

    // 最后说的是服务器给的原因。
    let actions = fail(
        LspRequestKind::Rename {
            versions: DocVersions::default(),
        },
        ErrorCode::InvalidParams,
    );
    let Some(Action::ShowNotice(text)) = actions.last() else {
        panic!("{actions:?}");
    };
    assert_eq!(text, "Language server: no such name");

    let hint = LspRequestKind::SignatureHelp;
    let actions = fail(hint.clone(), ErrorCode::InternalError);
    assert!(matches!(actions[..], [Action::LspSignatureHelp { .. }]));
    let actions = fail(hint, ErrorCode::ContentModified);
    let command = crate::core::Command::LspSignatureHelp;
    assert!(
        matches!(&actions[..], [Action::LspAnswerOutdated { command: asked }] if *asked == command)
    );
}

#[test]
fn hover_and_signature_help_are_converted() {
    let hover = json!([
        "signature",
        { "language": "rust", "value": "fn demo()" },
        { "language": "", "value": "plain" },
    ]);
    let hover = json!({ "contents": hover });
    let code = |language: Option<&str>, code: &str| LspHoverBlock::Code {
        language: language.map(str::to_string),
        code: code.to_string(),
    };
    let expected = [
        LspHoverBlock::Markdown("signature".to_string()),
        code(Some("rust"), "fn demo()"),
        code(None, "plain"),
    ];
    assert_eq!(
        hover_blocks(serde_json::from_value(hover).unwrap()),
        expected
    );

    let help = json!({
        "signatures": [{
            "label": "demo(arg: i32)",
            "documentation": "docs",
            "parameters": [{ "label": [5, 8] }, { "label": "arg" }],
        }],
        "activeSignature": 0,
        "activeParameter": 1,
    });
    let expected = LspSignatureHelpPayload {
        signatures: vec![LspSignatureInfo {
            label: "demo(arg: i32)".to_string(),
            documentation: Some(LspMarkup::PlainText("docs".to_string())),
            parameters: vec![
                LspParameterLabel::Offsets { start: 5, end: 8 },
                LspParameterLabel::Simple("arg".to_string()),
            ],
        }],
        active_signature: Some(0),
        active_parameter: Some(1),
    };
    let help = serde_json::from_value(help).unwrap();
    assert_eq!(convert::signature_help_payload(help), expected);
}

#[test]
fn symbols_are_flattened_with_their_level_and_kind() {
    let range = |line: u32| {
        json!({
            "start": { "line": line, "character": 2 },
            "end": { "line": line, "character": 9 },
        })
    };
    let symbol = |name: &str, kind: u32, line: u32, children: Vec<serde_json::Value>| {
        json!({
            "name": name,
            "kind": kind,
            "range": range(line),
            "selectionRange": range(line),
            "children": children,
        })
    };
    let field = symbol("field", 8, 2, vec![]);
    let nested = json!([
        symbol("Type", 23, 1, vec![field]),
        symbol("run", 12, 5, vec![])
    ]);
    let summary = |result| {
        let kind = LspRequestKind::DocumentSymbols { path: FILE.into() };
        let Some(Action::LspSymbols { items }) = action_for(kind, result, UTF8) else {
            panic!("expected symbols");
        };
        assert!(items.iter().all(|item| item.path == Path::new(FILE)));
        let items = items.into_iter();
        items
            .map(|item| (item.name, item.kind, item.level, item.line, item.column))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        summary(nested),
        [
            ("Type".to_string(), 23, 0, 1, 2),
            ("field".to_string(), 8, 1, 2, 2),
            ("run".to_string(), 12, 0, 5, 2),
        ]
    );

    let location = json!({ "uri": format!("file://{FILE}"), "range": range(4) });
    let flat = json!([{ "name": "run", "kind": 12, "location": location }]);
    assert_eq!(summary(flat), [("run".to_string(), 12, 0, 4, 2)]);
}

#[test]
fn a_completion_item_survives_the_round_trip_to_the_server() {
    let range = json!({
        "start": { "line": 1, "character": 2 },
        "end": { "line": 1, "character": 4 },
    });
    let item = json!({
        "label": "push",
        "kind": 2,
        "insertTextFormat": 2,
        "textEdit": { "range": range, "newText": "push($0)" },
        "sortText": "0001",
        "data": { "id": 9 },
    });
    let list = json!({ "isIncomplete": true, "items": [item, { "label": " " }] });
    let Some(Action::LspCompletion {
        items,
        is_incomplete: true,
    }) = action_for(LspRequestKind::Completion, list, UTF8)
    else {
        panic!("expected an incomplete list");
    };
    let [item] = &items[..] else {
        panic!("blank items are dropped: {items:?}");
    };
    assert_eq!(
        (item.kind, item.insert_text.as_str()),
        (Some(2), "push($0)")
    );
    assert_eq!(item.insert_text_format, LspInsertTextFormat::Snippet);

    let sent = serde_json::to_value(convert::completion_item_to_lsp(item)).unwrap();
    assert_eq!(sent["kind"], 2);
    assert_eq!(sent["data"], json!({ "id": 9 }));
    assert_eq!(sent["textEdit"]["range"], range);
}

#[test]
fn a_resolved_completion_reports_only_what_the_server_sent() {
    let resolve = |item| resolved_completion(serde_json::from_value(item).unwrap());
    let docs = json!({ "kind": "markdown", "value": "**bold**\n\n`code`\n" });
    let resolved = resolve(json!({ "label": "push", "documentation": docs }));
    assert_eq!(
        resolved.documentation.as_deref(),
        Some("**bold**\n\n`code`")
    );
    assert_eq!((resolved.detail, resolved.insert_text), (None, None));
    assert_eq!(resolved.insert_text_format, None);

    let resolved = resolve(json!({ "label": "push", "insertText": "push" }));
    let plain = LspInsertTextFormat::PlainText;
    assert_eq!(resolved.insert_text_format, Some(plain));
}

#[test]
fn edits_given_in_both_forms_are_applied_once() {
    let edit = json!({
        "range": {
            "start": { "line": 0, "character": 0 },
            "end": { "line": 0, "character": 0 },
        },
        "newText": "a",
    });
    let uri = format!("file://{FILE}");
    let document = json!({ "uri": uri, "version": 1 });
    let result = json!({
        "changes": { uri: [edit] },
        "documentChanges": [
            { "textDocument": document, "edits": [edit] },
            { "kind": "create", "uri": "file:///tmp/b.rs", "options": { "overwrite": true } },
        ],
    });
    // 问的时候是第 7 版。
    let versions = DocVersions::from_iter([(PathBuf::from(FILE), 7)]);
    let kind = LspRequestKind::Rename { versions };
    let Some(Action::LspApplyWorkspaceEdit { edit }) = action_for(kind, result, UTF8) else {
        panic!("expected an edit");
    };
    assert_eq!(edit.changes.len(), 1);
    assert_eq!(edit.changes[0].edits.len(), 1);
    assert_eq!(edit.resource_ops.len(), 1);
    assert_eq!((edit.changes[0].version, edit.encoding), (Some(7), UTF8));
}

#[test]
fn a_server_hears_only_about_files_it_uses() {
    let (mut client, rx) = connected_client();
    client.root = PathBuf::from("/p");
    let (mut service, _host) = {
        let host = KernelServiceHost::new(None);
        let launch = LspLaunchSettings::default();
        (LspService::new("/p".into(), launch, host.context()), host)
    };
    let key = LspClientKey {
        server: LspServerKind::RustAnalyzer,
        root: PathBuf::from("/p"),
    };
    service.clients.insert(key, client);
    service.files_changed(&[("/p/a.go".into(), DiskChange::Changed)]);
    assert!(sent(&rx).is_empty());
    let changes = [
        ("/p/Cargo.toml", DiskChange::Changed),
        ("/p/a.go", DiskChange::Changed),
        ("/p/a.rs", DiskChange::Created),
        ("/p/b.rs", DiskChange::Deleted),
        ("/q/c.rs", DiskChange::Changed),
    ];
    service.files_changed(&changes.map(|(path, change)| (path.into(), change)));
    let Ok(Message::Notification(told)) = rx.try_recv() else {
        panic!("expected a notification");
    };
    assert_eq!(
        told.params["changes"],
        json!([
            { "uri": "file:///p/Cargo.toml", "type": 2 },
            { "uri": "file:///p/a.rs", "type": 1 },
            { "uri": "file:///p/b.rs", "type": 3 },
        ])
    );
}

#[test]
fn definition_links_are_supported() {
    let caps = convert::client_capabilities().text_document.unwrap();
    for capability in [caps.definition, caps.implementation] {
        assert_eq!(capability.unwrap().link_support, Some(true));
    }

    let link = json!([{
        "targetUri": format!("file://{FILE}"),
        "targetRange": {
            "start": { "line": 10, "character": 0 },
            "end": { "line": 14, "character": 1 },
        },
        "targetSelectionRange": {
            "start": { "line": 10, "character": 7 },
            "end": { "line": 10, "character": 13 },
        },
    }]);
    let target = definition_target(serde_json::from_value(link).unwrap()).unwrap();
    assert_eq!(target.path, Path::new(FILE));
    assert_eq!((target.anchor.line, target.anchor.character), (10, 7));
    assert_eq!((target.range.start.line, target.range.end.line), (10, 14));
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
    let kind = LspRequestKind::HoverDefinition {
        session: 42,
        max_lines: 400,
    };
    let action = action_for(kind, json!([link]), UTF8);
    let Some(Action::LspHover {
        session: 42,
        section: HoverSection::Definition,
        blocks,
    }) = action
    else {
        panic!("expected a definition preview, got {action:?}");
    };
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
fn python_uses_ty_and_falls_back_to_pyright() {
    let mut fixture = LaunchFixture::new();
    let bin = fixture.path("bin");
    fixture.env.set("PATH", bin);
    let python = |fixture: &LaunchFixture| fixture.plan(LspServerKind::Python, "");
    assert_eq!(python(&fixture).command, None);
    assert!(python(&fixture).install_hint.contains("ty"));

    let pyright = fixture.install("bin/pyright-langserver");
    let plan = python(&fixture);
    assert_eq!((plan.command, plan.args), (Some(pyright), &["--stdio"][..]));
    let ty = fixture.install("bin/ty");
    let plan = python(&fixture);
    assert_eq!((plan.command, plan.args), (Some(ty), &["server"][..]));
    // 工程自己装的优先。
    let own = fixture.install(".venv/bin/ty");
    assert_eq!(python(&fixture).command, Some(own));

    // 指定了用哪个，参数也跟着它。
    let command = |command: &str| {
        let settings = LspServerSettings {
            command: Some(command.to_string()),
            ..Default::default()
        };
        let servers = [(LspServerKind::Python, settings)].into_iter().collect();
        let (service, _host) = fixture.service(LspLaunchSettings {
            servers,
            ..Default::default()
        });
        let root = fixture.dir.path().to_path_buf();
        let server = LspServerKind::Python;
        let launch = service
            .launch_command(&LspClientKey { server, root })
            .unwrap();
        (server.name_of_command(&launch.command), launch.args)
    };
    assert_eq!(command("/opt/ty"), ("ty", vec!["server".to_string()]));
    assert_eq!(
        command("pyright-langserver"),
        ("pyright", vec!["--stdio".to_string()])
    );
}

#[test]
fn only_a_quick_server_is_asked_for_usages() {
    let ask = |command: &str| {
        let (mut client, rx) = connected_client();
        client.server = LspServerKind::Python;
        client.launch.command = command.to_string();
        ask_about_symbol(&mut client, &rx, FILE)
    };
    let types = ["textDocument/definition", "textDocument/definition"];
    assert_eq!(ask("/usr/bin/pyright-langserver"), types);
    assert_eq!(
        ask("/usr/bin/ty").last().unwrap(),
        "textDocument/references"
    );
}

#[test]
fn the_definition_itself_is_not_a_usage() {
    let project = Project::new();
    let kind = LspRequestKind::HoverUsages {
        origin: Arc::clone(&project.origin),
        defined: Some((project.origin.home.clone(), 4)),
        until: Instant::now(),
    };
    let answer = json!([
        project.place("values.rs", 4, "by_digest"),
        project.place("values.rs", 9, "by_digest"),
        project.place("values.rs", 9, "get"),
    ]);
    let Some(Action::LspHoverUsages { usages, .. }) = action_for(kind, answer, UTF8) else {
        panic!("expected usages");
    };
    // 同一行里用到两次，写成一行。
    let rows = usages
        .rows
        .iter()
        .map(|row| (row.place.as_str(), row.count));
    assert_eq!(rows.collect::<Vec<_>>(), [("10", 2)]);
    assert_eq!(usages.total, 2);
}

#[test]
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
fn settings_override_the_default_server_command() {
    let fixture = LaunchFixture::new();
    fixture.install("home/go/bin/gopls");
    let default = fixture.go_command(LspLaunchSettings::default());

    let options = Some(json!({ "staticcheck": true }));
    let gopls = LspServerSettings {
        initialization_options: options.clone(),
        ..Default::default()
    };
    let mut launch = LspLaunchSettings::default();
    launch.servers.insert(LspServerKind::Gopls, gopls);
    let expected = LaunchCommand {
        initialization_options: options,
        ..default
    };
    assert_eq!(fixture.go_command(launch.clone()), expected);

    launch.global = Some(("custom-lsp".to_string(), vec!["--custom".to_string()]));
    let expected = LaunchCommand {
        command: "custom-lsp".to_string(),
        args: vec!["--custom".to_string()],
        initialization_options: None,
    };
    assert_eq!(fixture.go_command(launch), expected);
}

#[test]
fn missing_server_is_looked_up_once_until_settings_are_reloaded() {
    let fixture = LaunchFixture::new();
    let file = fixture.path("main.go");
    let (mut service, host) = fixture.service(LspLaunchSettings::default());
    assert!(service.client_for(&file).is_none());
    assert!(host.next_action().is_some());

    // 之后才装上：不会每次按键都去找，重新加载设置后才生效。
    fixture.install("home/go/bin/gopls");
    assert!(service.client_for(&file).is_none());
    assert!(host.next_action().is_none());

    service.reconfigure(LspLaunchSettings::default());
    assert!(service.client_for(&file).is_some());
}

#[test]
fn long_completion_lists_are_kept_whole() {
    let items = (0..1000).map(|index| json!({ "label": format!("item{index:04}") }));
    let list = json!(items.collect::<Vec<_>>());
    let action = action_for(LspRequestKind::Completion, list, UTF8);
    let Some(Action::LspCompletion {
        items,
        is_incomplete,
    }) = action
    else {
        panic!("expected a list");
    };
    assert_eq!((items.len(), is_incomplete), (1000, false));
}

#[test]
fn servers_are_told_what_the_editor_can_apply() {
    let can = json!(convert::client_capabilities());
    let actions = &can["textDocument"]["codeAction"];
    let kinds = &actions["codeActionLiteralSupport"]["codeActionKind"]["valueSet"];
    assert!(kinds.as_array().unwrap().contains(&json!("quickfix")));
    assert!(actions["resolveSupport"].is_null());
    let edit = &can["workspace"]["workspaceEdit"];
    assert_eq!(edit["documentChanges"], json!(true));
    let operations = &edit["resourceOperations"];
    assert_eq!(*operations, json!(["create", "rename", "delete"]));
    let late = &can["textDocument"]["completion"]["completionItem"]["resolveSupport"];
    assert_eq!(
        late["properties"],
        json!(["documentation", "additionalTextEdits"])
    );
}

#[test]
fn reading_needs_no_compiling_unless_the_user_wants_it() {
    let fixture = LaunchFixture::new();
    fixture.install("cargo/bin/rust-analyzer");
    let options = |launch: LspLaunchSettings, is_for_reading: bool| {
        let (service, _host) = fixture.service(launch);
        let service = match is_for_reading {
            true => service.for_reading(),
            false => service,
        };
        let root = fixture.path("");
        let server = LspServerKind::RustAnalyzer;
        let command = service.launch_command(&LspClientKey { server, root });
        command.unwrap().initialization_options
    };
    assert_eq!(options(LspLaunchSettings::default(), false), None);
    let reading = options(LspLaunchSettings::default(), true).unwrap();
    assert_eq!(reading["checkOnSave"], json!(false));
    assert_eq!(reading["procMacro"]["enable"], json!(false));

    let mut launch = LspLaunchSettings::default();
    let wanted = json!({ "procMacro": { "enable": true }, "cargo": { "features": "all" } });
    let settings = LspServerSettings {
        initialization_options: Some(wanted.clone()),
        ..Default::default()
    };
    launch.servers.insert(LspServerKind::RustAnalyzer, settings);
    let both = options(launch.clone(), true).unwrap();
    assert_eq!(both["procMacro"]["enable"], json!(true));
    assert_eq!(both["cargo"]["features"], json!("all"));
    assert_eq!(both["cargo"]["buildScripts"]["enable"], json!(false));
    assert_eq!(options(launch, false), Some(wanted));
}

#[test]
fn servers_can_be_started_before_a_file_is_opened() {
    let fixture = LaunchFixture::new();
    let server = fixture.path("cargo/bin/rust-analyzer");
    let started = fixture.path("started");
    let script = format!(
        "#!/bin/sh\necho one >> '{}'\nread line\n",
        started.display()
    );
    write_executable(&server, &script);
    let (mut service, _host) = fixture.service(LspLaunchSettings::default());
    let files = ["a.rs", "b.rs", "notes.txt", "c.go"].map(|name| fixture.path(name));
    service.prepare(files.iter().map(PathBuf::as_path));
    let since = Instant::now();
    while !started.exists() && since.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(std::fs::read_to_string(started).unwrap(), "one\n");
}
