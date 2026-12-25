#![cfg(feature = "tui")]

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use nekode::app::Workbench;
use nekode::core::event::{
    InputEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use nekode::kernel::services::adapters::{get_settings_path, AppMessage, AsyncRuntime};
use nekode::kernel::services::ports::{LspPositionEncoding, LspServerKind};
use nekode::kernel::{FocusTarget, OverlayKind};
use tempfile::tempdir;

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// 改环境变量用。持有期间别的测试都等着；离开作用域时恢复原值。
struct EnvGuard {
    saved: Vec<(&'static str, Option<OsString>)>,
    _lock: MutexGuard<'static, ()>,
}

impl EnvGuard {
    fn new() -> Self {
        Self {
            saved: Vec::new(),
            _lock: ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner()),
        }
    }

    fn set(mut self, key: &'static str, value: impl AsRef<OsStr>) -> Self {
        self.saved.push((key, std::env::var_os(key)));
        std::env::set_var(key, value);
        self
    }

    fn remove(mut self, key: &'static str) -> Self {
        self.saved.push((key, std::env::var_os(key)));
        std::env::remove_var(key);
        self
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..).rev() {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

/// 所有语言都连到假的语言服务器，它把收到的消息记在 `trace_path` 里。
fn stub_env(trace_path: &Path) -> EnvGuard {
    EnvGuard::new()
        .set("NEKODE_DISABLE_SETTINGS", "1")
        .remove("NEKODE_DISABLE_LSP")
        .set("NEKODE_LSP_COMMAND", env!("CARGO_BIN_EXE_nekode_lsp_stub"))
        .remove("NEKODE_LSP_ARGS")
        .set("NEKODE_LSP_STUB_TRACE_PATH", trace_path)
}

fn start(root: &Path) -> (Workbench, mpsc::Receiver<AppMessage>) {
    let (tx, rx) = mpsc::channel();
    let runtime = AsyncRuntime::new(tx, None).unwrap();
    let workbench = Workbench::new(root, runtime).unwrap();
    assert!(workbench.has_lsp_service());
    (workbench, rx)
}

fn open(workbench: &mut Workbench, path: &Path) {
    workbench.handle_message(AppMessage::FileLoaded {
        path: path.to_path_buf(),
        content: std::fs::read_to_string(path).unwrap(),
    });
}

fn press(workbench: &mut Workbench, code: KeyCode) {
    press_with(workbench, KeyModifiers::NONE, code);
}

fn press_with(workbench: &mut Workbench, modifiers: KeyModifiers, code: KeyCode) {
    let _ = workbench.handle_input(&InputEvent::Key(KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
    }));
}

/// 假服务器收到过几次 `line`。
fn trace_count(trace_path: &Path, line: &str) -> usize {
    let trace = std::fs::read_to_string(trace_path).unwrap_or_default();
    trace.lines().filter(|found| found.trim() == line).count()
}

fn traced(trace_path: &Path, line: &str) -> bool {
    trace_count(trace_path, line) > 0
}

/// 不驱动编辑器，只等假服务器收到 `line`。
fn wait_for_trace(trace_path: &Path, line: &str) {
    let start = Instant::now();
    while !traced(trace_path, line) {
        assert!(start.elapsed() < Duration::from_secs(3), "never got {line}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn drain_runtime_messages(workbench: &mut Workbench, rx: &mpsc::Receiver<AppMessage>) {
    while let Ok(msg) = rx.try_recv() {
        workbench.handle_message(msg);
    }
}

fn drive_until(
    workbench: &mut Workbench,
    rx: &mpsc::Receiver<AppMessage>,
    timeout: Duration,
    mut done: impl FnMut(&Workbench) -> bool,
) {
    let start = Instant::now();
    loop {
        drain_runtime_messages(workbench, rx);
        workbench.tick();
        if done(workbench) {
            return;
        }
        if start.elapsed() > timeout {
            let trace = std::env::var_os("NEKODE_LSP_STUB_TRACE_PATH")
                .filter(|p| !p.is_empty())
                .and_then(|p| std::fs::read_to_string(&p).ok());
            if let Some(trace) = trace {
                panic!("timeout waiting for condition\n\nlsp stub trace:\n{trace}");
            }
            panic!("timeout waiting for condition");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn render_once(workbench: &mut Workbench, width: u16, height: u16) {
    let mut backend = nekode::ui::backend::test::TestBackend::new(width, height);
    workbench.render(
        &mut backend,
        nekode::ui::core::geom::Rect::new(0, 0, width, height),
    );
    let _ = workbench.flush_post_render_sync();
}

fn find_text_position(
    workbench: &mut Workbench,
    width: u16,
    height: u16,
    needle: &str,
) -> Option<(u16, u16)> {
    let mut backend = nekode::ui::backend::test::TestBackend::new(width, height);
    workbench.render(
        &mut backend,
        nekode::ui::core::geom::Rect::new(0, 0, width, height),
    );
    let _ = workbench.flush_post_render_sync();

    let area = backend.buffer().area();
    let chars: Vec<char> = needle.chars().collect();
    if chars.is_empty() {
        return None;
    }

    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let mut matched = true;
            for (offset, ch) in chars.iter().enumerate() {
                let Some(cell) = backend.buffer().cell(x.saturating_add(offset as u16), y) else {
                    matched = false;
                    break;
                };
                if cell.symbol != ch.to_string() {
                    matched = false;
                    break;
                }
            }
            if matched {
                return Some((x, y));
            }
        }
    }

    None
}

fn has_command_in_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };

    for dir in std::env::split_paths(&path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return true;
        }
    }

    false
}

fn is_executable_file(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
        .is_some()
}

#[test]
fn test_lsp_spawn_sync_requests_and_diagnostics_are_wired() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let def_path = dir.path().join("definition_target.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();
    std::fs::write(&def_path, "pub fn target() {}\n").unwrap();
    let def_path_canon = std::fs::canonicalize(&def_path).unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press(&mut workbench, KeyCode::F(2));
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .ui
            .hover
            .display_text()
            .as_deref()
            .is_some_and(|m| m.starts_with("stub hover @"))
    });

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .problems
            .items()
            .iter()
            .any(|item| item.message == "didOpen")
    });

    press(&mut workbench, KeyCode::Char('X'));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .problems
            .items()
            .iter()
            .any(|item| item.message == "didChange")
    });

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char('s'));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        std::fs::read_to_string(&a_path)
            .ok()
            .is_some_and(|content| content.starts_with('X'))
            && w.state()
                .problems
                .items()
                .iter()
                .any(|item| item.message == "didSave")
    });

    // Completion filtering is prefix-based; move before the inserted identifier so the
    // empty prefix keeps stub completion items visible.
    press(&mut workbench, KeyCode::Left);

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let completion = &w.state().ui.completion;
        completion.visible
            && (0..completion.visible_len())
                .filter_map(|idx| completion.visible_item(idx))
                .any(|item| item.raw.label == "stubItem")
    });

    press(&mut workbench, KeyCode::F(12));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .and_then(|t| t.path.as_ref())
            .and_then(|p| std::fs::canonicalize(p).ok())
            .is_some_and(|p| p == def_path_canon)
    });
}

#[test]
fn test_hover_appends_definition_preview_when_enabled_by_settings() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.ts");
    let def_path = dir.path().join("definition_target.rs");
    let impl_path = dir.path().join("implementation_target.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    // 设置和缓存都换到临时目录，免得碰到真实的。
    let _env = stub_env(&trace_path)
        .set("HOME", dir.path())
        .set("XDG_CONFIG_HOME", dir.path())
        .set("XDG_CACHE_HOME", dir.path())
        .remove("NEKODE_DISABLE_SETTINGS");
    let settings_path = get_settings_path().unwrap();
    std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
    std::fs::write(
        &settings_path,
        r#"{
  "editor": {
    "lspHover": {
      "definitionMaxLines": 400
    }
  }
}"#,
    )
    .unwrap();

    std::fs::write(&a_path, "target();\n").unwrap();
    std::fs::write(
        &def_path,
        "pub fn target() {\n    let value = 1;\n    println!(\"{}\", value);\n}\n",
    )
    .unwrap();
    std::fs::write(&impl_path, "pub fn impl_target() { println!(\"impl\"); }\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press(&mut workbench, KeyCode::F(2));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .ui
            .hover
            .display_text()
            .as_deref()
            .is_some_and(|m| {
                m.contains("stub hover @")
                    && m.contains("Definition:")
                    && m.contains("Implementation:")
                    && m.contains("```rust")
                    && m.contains("pub fn target()")
                    && m.contains("pub fn impl_target()")
            })
    });
    assert!(traced(&trace_path, "request textDocument/implementation"));
    assert!(traced(&trace_path, "request textDocument/definition"));
}

#[test]
fn hovering_a_rust_symbol_explains_it() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");
    let _env = stub_env(&trace_path);
    std::fs::write(&a_path, "fn main() { target(); }\n").unwrap();
    let target = "/// Hits it.\npub fn other() {}\n";
    std::fs::write(dir.path().join("definition_target.rs"), target).unwrap();

    let (mut workbench, rx) = start(dir.path());
    open(&mut workbench, &a_path);
    press(&mut workbench, KeyCode::F(2));
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let hover = &w.state().ui.hover;
        hover.card.is_some() && hover.description.is_some()
    });
    let hover = &workbench.state().ui.hover;
    assert_eq!(hover.card.as_ref().unwrap().place, "definition_target.rs:1");
    assert!(hover.definition.is_none() && hover.implementation.is_none());
    assert!(!traced(&trace_path, "request textDocument/implementation"));
}

#[test]
fn each_language_gets_its_own_server_and_id() {
    let dir = tempdir().unwrap();
    let py_path = dir.path().join("a.py");
    let go_path = dir.path().join("b.go");
    let ts_path = dir.path().join("c.ts");
    let js_path = dir.path().join("d.js");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&py_path, "foo = 1\n").unwrap();
    std::fs::write(&go_path, "package main\n\nfunc main() {}\n").unwrap();
    std::fs::write(&ts_path, "export const x = 1;\n").unwrap();
    std::fs::write(&js_path, "export const y = 2;\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    for path in [&py_path, &go_path, &ts_path, &js_path] {
        open(&mut workbench, path);
    }

    let sent = |language| traced(&trace_path, &format!("didOpen languageId {language}"));
    let servers = [
        LspServerKind::Python,
        LspServerKind::Gopls,
        LspServerKind::TypeScriptLanguageServer,
    ];
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let running = &w.state().lsp.server_capabilities;
        ["python", "go", "typescript", "javascript"]
            .into_iter()
            .all(sent)
            && servers
                .iter()
                .all(|kind| running.keys().any(|key| key.server == *kind))
    });
}

#[test]
fn test_hover_and_completion_work_for_python_go_and_js_ts() {
    let dir = tempdir().unwrap();
    let py_path = dir.path().join("a.py");
    let go_path = dir.path().join("b.go");
    let ts_path = dir.path().join("c.ts");
    let js_path = dir.path().join("d.js");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&py_path, "foo = 1\n").unwrap();
    std::fs::write(&go_path, "package main\n\nfunc main() {}\n").unwrap();
    std::fs::write(&ts_path, "export const x = 1;\n").unwrap();
    std::fs::write(&js_path, "export const y = 2;\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    for path in [&py_path, &go_path, &ts_path, &js_path] {
        open(&mut workbench, path);

        press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));
        drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
            let completion = &w.state().ui.completion;
            completion.visible
                && (0..completion.visible_len())
                    .filter_map(|idx| completion.visible_item(idx))
                    .any(|item| item.raw.label == "stubItem")
        });

        press(&mut workbench, KeyCode::Esc);
        assert!(!workbench.state().ui.completion.visible);

        // 该位置有诊断时，全文排在语言服务器的说明前面。
        press(&mut workbench, KeyCode::F(2));
        drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
            w.state()
                .ui
                .hover
                .display_text()
                .as_deref()
                .is_some_and(|m| m.contains("didOpen") && m.contains("stub hover @"))
        });

        press(&mut workbench, KeyCode::Right);
        drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
            w.state().ui.hover.display_text().is_none()
        });
    }
}

#[test]
fn test_hover_works_when_cursor_is_after_identifier() {
    let dir = tempdir().unwrap();
    let py_path = dir.path().join("a.py");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&py_path, "foo = 1\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &py_path);

    // Cursor at start -> move right 3 times so it's positioned *after* `foo`.
    for _ in 0..3 {
        press(&mut workbench, KeyCode::Right);
    }

    press(&mut workbench, KeyCode::F(2));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .ui
            .hover
            .display_text()
            .as_deref()
            .is_some_and(|m| m.starts_with("stub hover @"))
    });
}

#[test]
fn test_completion_triggers_without_tick_for_python() {
    let dir = tempdir().unwrap();
    let py_path = dir.path().join("a.py");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&py_path, "\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &py_path);

    // Type a single identifier character; completion should be triggered immediately
    // (without needing workbench.tick()).
    press(&mut workbench, KeyCode::Char('s'));

    wait_for_trace(&trace_path, "request textDocument/completion");
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let completion = &w.state().ui.completion;
        completion.visible
            && (0..completion.visible_len())
                .filter_map(|idx| completion.visible_item(idx))
                .any(|item| item.raw.label == "stubItem")
    });
}

#[test]
fn test_completion_coalesces_inflight_requests_for_python() {
    let dir = tempdir().unwrap();
    let py_path = dir.path().join("a.py");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&py_path, "\n").unwrap();

    let (mut workbench, _rx) = start(dir.path());

    open(&mut workbench, &py_path);

    // Type 2 identifier characters back-to-back. Only the first should emit a completion
    // request while the request is still inflight.
    press(&mut workbench, KeyCode::Char('p'));
    press(&mut workbench, KeyCode::Char('r'));

    wait_for_trace(&trace_path, "request textDocument/completion");
    // Give the second key press a moment to produce a request if it ever will.
    std::thread::sleep(Duration::from_millis(50));
    let count = trace_count(&trace_path, "request textDocument/completion");
    assert_eq!(count, 1);
}

#[test]
#[ignore]
fn test_real_python_hover_and_completion_smoke() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "nekode::kernel::services::adapters::lsp=debug",
        ))
        .with_test_writer()
        .try_init();

    if !["ty", "pyright-langserver"]
        .into_iter()
        .any(has_command_in_path)
    {
        eprintln!("skip: neither ty nor pyright-langserver found on PATH");
        return;
    }

    // Ensure we use real discovery (not the stub override from other tests / user env).
    let _env = EnvGuard::new()
        .set("NEKODE_DISABLE_SETTINGS", "1")
        .remove("NEKODE_DISABLE_LSP")
        .remove("NEKODE_LSP_COMMAND")
        .remove("NEKODE_LSP_ARGS")
        .remove("NEKODE_LSP_STUB_TRACE_PATH")
        .remove("NEKODE_LSP_STUB_DISABLE_OPTIONAL");

    let dir = tempdir().unwrap();
    let hover_path = dir.path().join("hover.py");
    let comp_path = dir.path().join("completion.py");

    std::fs::write(&hover_path, "pred = 1\n").unwrap();
    std::fs::write(&comp_path, "import os\nos.\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &hover_path);

    // `FileLoaded` doesn't go through `dispatch_kernel`, so it doesn't automatically trigger LSP
    // sync. Send a harmless command to kick the bridge's `sync_lsp()` once.
    press(&mut workbench, KeyCode::Right);

    // Wait until server capabilities are published.
    eprintln!("[e2e] waiting for python server capabilities...");
    drive_until(&mut workbench, &rx, Duration::from_secs(20), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::Python)
    });
    eprintln!("[e2e] python server capabilities ready");

    // Hover should produce non-empty markdown (pyright typically returns a fenced code block).
    press(&mut workbench, KeyCode::F(2));
    eprintln!("[e2e] waiting for hover...");
    drive_until(&mut workbench, &rx, Duration::from_secs(10), |w| {
        w.state()
            .ui
            .hover
            .display_text()
            .as_deref()
            .is_some_and(|m| !m.trim().is_empty())
    });
    eprintln!("[e2e] hover ready");

    let hover_text = workbench
        .state()
        .ui
        .hover
        .display_text()
        .unwrap_or_default();
    assert!(
        hover_text.contains("pred"),
        "expected hover to mention `pred`, got:\n{hover_text}"
    );

    // Open a second file and request completion.
    open(&mut workbench, &comp_path);

    // Put the cursor on the `os.` line (end-of-line).
    press(&mut workbench, KeyCode::Down);
    press(&mut workbench, KeyCode::End);

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char('.'));
    eprintln!("[e2e] waiting for completion...");
    drive_until(&mut workbench, &rx, Duration::from_secs(10), |w| {
        w.state().ui.completion.visible && w.state().ui.completion.visible_len() > 0
    });
    eprintln!("[e2e] completion ready");
}

#[test]
#[ignore]
fn test_real_rust_analyzer_completion_preserves_placeholder_text() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "nekode::kernel::services::adapters::lsp=debug",
        ))
        .with_test_writer()
        .try_init();

    if !has_command_in_path("rust-analyzer") {
        eprintln!("skip: rust-analyzer not found on PATH");
        return;
    }

    let _env = EnvGuard::new()
        .set("NEKODE_DISABLE_SETTINGS", "1")
        .remove("NEKODE_DISABLE_LSP")
        .remove("NEKODE_LSP_COMMAND")
        .remove("NEKODE_LSP_ARGS")
        .remove("NEKODE_LSP_STUB_TRACE_PATH")
        .remove("NEKODE_LSP_STUB_DISABLE_OPTIONAL");

    let dir = tempdir().unwrap();
    let cargo_toml = dir.path().join("Cargo.toml");
    let src_dir = dir.path().join("src");
    let main_rs = src_dir.join("main.rs");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(
        &cargo_toml,
        "[package]\nname = \"ra-snippet-smoke\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        &main_rs,
        concat!(
            "use std::collections::HashMap;\n",
            "\n",
            "fn main() {\n",
            "    let mut map: HashMap<String, i32> = HashMap::new();\n",
            "    map.ins\n",
            "}\n",
        ),
    )
    .unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &main_rs);

    press(&mut workbench, KeyCode::Right);

    drive_until(&mut workbench, &rx, Duration::from_secs(20), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::RustAnalyzer)
    });

    for _ in 0..4 {
        press(&mut workbench, KeyCode::Down);
    }
    press(&mut workbench, KeyCode::End);

    let completion_deadline = Instant::now() + Duration::from_secs(30);
    loop {
        press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));
        let wait_slice = Duration::from_millis(750);
        let slice_start = Instant::now();
        loop {
            drain_runtime_messages(&mut workbench, &rx);
            workbench.tick();
            let completion = &workbench.state().ui.completion;
            if completion.visible && completion.visible_len() > 0 {
                break;
            }
            if slice_start.elapsed() >= wait_slice {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let completion = &workbench.state().ui.completion;
        if completion.visible && completion.visible_len() > 0 {
            break;
        }
        if Instant::now() >= completion_deadline {
            panic!("timeout waiting for visible rust-analyzer completions");
        }
    }

    let visible_items = (0..workbench.state().ui.completion.visible_len())
        .filter_map(|i| {
            workbench.state().ui.completion.visible_item(i).map(|item| {
                (
                    i,
                    item.raw.label.clone(),
                    item.raw.insert_text.clone(),
                    item.insertion.text.clone(),
                )
            })
        })
        .collect::<Vec<_>>();
    eprintln!("[e2e] rust-analyzer visible completions: {visible_items:#?}");

    let Some(target_visible_idx) =
        visible_items
            .iter()
            .find_map(|(idx, label, raw, normalized)| {
                let is_target = label.contains("insert")
                    || raw.contains("insert")
                    || normalized.contains("insert");
                is_target.then_some(*idx)
            })
    else {
        panic!("expected an insert completion item, got: {visible_items:#?}");
    };

    while workbench.state().ui.completion.selected != target_visible_idx {
        press(&mut workbench, KeyCode::Down);
    }

    if let Some(item) = workbench.state().ui.completion.selected_item() {
        eprintln!(
            "[e2e] selected completion label={:?} raw_insert={:?} normalized_insert={:?} data_present={} needs_resolve={:?}",
            item.raw.label,
            item.raw.insert_text,
            item.insertion.text,
            item.raw.data.is_some(),
            item.needs_resolve,
        );
    }

    drive_until(&mut workbench, &rx, Duration::from_secs(20), |w| {
        let Some(item) = w.state().ui.completion.selected_item() else {
            return false;
        };

        item.raw.label.contains("insert")
            && item.raw.insert_text_format
                == nekode::kernel::services::ports::LspInsertTextFormat::Snippet
            && item.insertion.text.contains("insert(")
            && !item.insertion.text.contains("insert(, )")
    });

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(20), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .is_some_and(|tab| tab.buffer.text().contains("map.insert("))
    });

    let tab = workbench
        .state()
        .editor
        .pane
        .active_tab()
        .expect("active tab");
    let buffer_text = tab.buffer.text();
    let inserted_line = buffer_text
        .lines()
        .find(|line| line.contains("map.insert("))
        .expect("inserted line");
    let args = inserted_line
        .split("map.insert(")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .expect("argument list");
    let parts = args.split(", ").collect::<Vec<_>>();
    assert_eq!(
        parts.len(),
        2,
        "expected two placeholder arguments: {inserted_line}"
    );
    assert!(
        parts.iter().all(|part| part
            .chars()
            .any(|ch| ch.is_ascii_alphanumeric() || ch == '_')),
        "expected placeholder text to be preserved, got: {inserted_line}"
    );
    assert!(
        tab.buffer.selection().is_some(),
        "expected first placeholder to stay selected: {inserted_line}"
    );
}

#[test]
fn test_optional_lsp_requests_are_gated_by_capabilities() {
    let dir = tempdir().unwrap();
    let py_path = dir.path().join("a.py");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path).set("NEKODE_LSP_STUB_DISABLE_OPTIONAL", "1");

    std::fs::write(&py_path, "x = 1\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &py_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .lsp
            .server_capabilities
            .iter()
            .any(|(k, c)| k.server == LspServerKind::Python && !c.inlay_hints && !c.folding_range)
    });
    assert!(!traced(&trace_path, "request textDocument/inlayHint"));
    assert!(!traced(&trace_path, "request textDocument/foldingRange"));
}

#[test]
fn test_lsp_rename_applies_workspace_edit() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "old old\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press_with(
        &mut workbench,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyCode::Char('r'),
    );
    assert!(workbench.state().ui.input_dialog.visible);

    for ch in ['n', 'e', 'w'] {
        press(&mut workbench, KeyCode::Char(ch));
    }

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .is_some_and(|tab| tab.buffer.text() == "new new\n")
    });
}

#[test]
fn test_lsp_references_populates_locations_and_opens_selected_item() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let b_path = dir.path().join("b.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "old old\n").unwrap();
    std::fs::write(&b_path, "fn target() {}\n").unwrap();
    let b_path_canon = std::fs::canonicalize(&b_path).unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press_with(&mut workbench, KeyModifiers::SHIFT, KeyCode::F(12));
    assert!(workbench.state().ui.overlay.is_visible());
    assert_eq!(
        workbench.state().ui.overlay.active,
        Some(OverlayKind::Locations)
    );

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().locations.items().len() >= 2
    });

    press_with(
        &mut workbench,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyCode::Char('j'),
    );

    press(&mut workbench, KeyCode::Down);

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .and_then(|tab| tab.path.as_ref())
            .and_then(|p| std::fs::canonicalize(p).ok())
            .is_some_and(|p| p == b_path_canon)
    });
}

#[test]
fn test_lsp_code_action_applies_edit_and_execute_command() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press_with(&mut workbench, KeyModifiers::ALT, KeyCode::Enter);
    assert!(workbench.state().ui.overlay.is_visible());
    assert_eq!(
        workbench.state().ui.overlay.active,
        Some(OverlayKind::CodeActions)
    );
    assert_eq!(workbench.state().ui.focus, FocusTarget::Overlay);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().code_actions.items().len() >= 2
    });

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .is_some_and(|tab| tab.buffer.text().starts_with("// edit\n"))
    });

    press_with(&mut workbench, KeyModifiers::ALT, KeyCode::Enter);
    assert_eq!(
        workbench.state().ui.overlay.active,
        Some(OverlayKind::CodeActions)
    );

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().code_actions.items().len() >= 2
    });

    press(&mut workbench, KeyCode::Down);
    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .is_some_and(|tab| tab.buffer.text().starts_with("// cmd\n// edit\n"))
    });
}

#[test]
fn test_lsp_range_format_replaces_selection() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "hello world\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    for _ in 0..6 {
        press(&mut workbench, KeyCode::Right);
    }

    for _ in 0..5 {
        press_with(&mut workbench, KeyModifiers::SHIFT, KeyCode::Right);
    }

    press(&mut workbench, KeyCode::F(1));
    assert!(workbench.state().ui.command_line.active);
    assert_eq!(workbench.state().ui.focus, FocusTarget::CommandLine);

    for ch in "format selection".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .is_some_and(|tab| tab.buffer.text() == "hello RANGE\n")
    });
}

#[test]
fn test_lsp_document_symbols_populates_symbols_and_jumps_to_item() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "line0\nline1\nline2\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press(&mut workbench, KeyCode::F(1));
    assert!(workbench.state().ui.command_line.active);
    assert_eq!(workbench.state().ui.focus, FocusTarget::CommandLine);

    for ch in "document symbols".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }

    press(&mut workbench, KeyCode::Enter);

    assert!(workbench.state().ui.overlay.is_visible());
    assert_eq!(
        workbench.state().ui.overlay.active,
        Some(OverlayKind::Symbols)
    );
    assert_eq!(workbench.state().ui.focus, FocusTarget::Overlay);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().symbols.items().len() >= 3
    });

    press(&mut workbench, KeyCode::Down);

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .is_some_and(|tab| tab.buffer.cursor().0 == 1)
    });
}

#[test]
fn test_lsp_workspace_symbols_opens_selected_item() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let b_path = dir.path().join("b.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "line0\n").unwrap();
    std::fs::write(&b_path, "line0\n").unwrap();
    let b_path_canon = std::fs::canonicalize(&b_path).unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press(&mut workbench, KeyCode::F(1));
    assert!(workbench.state().ui.command_line.active);
    assert_eq!(workbench.state().ui.focus, FocusTarget::CommandLine);

    for ch in "workspace symbols".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }

    press(&mut workbench, KeyCode::Enter);

    assert!(workbench.state().ui.input_dialog.visible);

    for ch in "stub".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }

    press(&mut workbench, KeyCode::Enter);

    assert!(workbench.state().ui.overlay.is_visible());
    assert_eq!(
        workbench.state().ui.overlay.active,
        Some(OverlayKind::Symbols)
    );
    assert_eq!(workbench.state().ui.focus, FocusTarget::Overlay);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().symbols.items().len() >= 2
    });

    press(&mut workbench, KeyCode::Down);

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .editor
            .pane
            .active_tab()
            .and_then(|tab| tab.path.as_ref())
            .and_then(|p| std::fs::canonicalize(p).ok())
            .is_some_and(|p| p == b_path_canon)
    });
}

#[test]
fn test_lsp_utf8_position_encoding_applies_workspace_edit_to_unopened_file() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let b_path = dir.path().join("b.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path).set(
        "NEKODE_LSP_STUB_POSITION_ENCODING",
        std::ffi::OsStr::new("utf-8"),
    );

    std::fs::write(&a_path, "fn main() {}\n").unwrap();
    std::fs::write(&b_path, "😀hello\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().lsp.server_capabilities.iter().any(|(k, c)| {
            k.server == LspServerKind::RustAnalyzer
                && c.position_encoding == LspPositionEncoding::Utf8
        })
    });

    press_with(&mut workbench, KeyModifiers::ALT, KeyCode::Enter);
    assert!(workbench.state().ui.overlay.is_visible());
    assert_eq!(
        workbench.state().ui.overlay.active,
        Some(OverlayKind::CodeActions)
    );
    assert_eq!(workbench.state().ui.focus, FocusTarget::Overlay);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .code_actions
            .items()
            .iter()
            .any(|item| item.title == "Stub: Edit unopened file (multibyte)")
    });

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        std::fs::read_to_string(&b_path)
            .ok()
            .is_some_and(|text| text == "😀rust\n")
    });
}

#[test]
fn test_lsp_resource_operations_create_rename_delete() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");
    let created_path = dir.path().join("resource_created.rs");
    let old_path = dir.path().join("resource_old.rs");
    let new_path = dir.path().join("resource_new.rs");
    let delete_path = dir.path().join("resource_delete.rs");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();
    std::fs::write(&old_path, "old\n").unwrap();
    std::fs::write(&delete_path, "delete\n").unwrap();
    let _ = std::fs::remove_file(&created_path);
    let _ = std::fs::remove_file(&new_path);

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press_with(&mut workbench, KeyModifiers::ALT, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .code_actions
            .items()
            .iter()
            .any(|item| item.title == "Stub: Resource operations")
    });

    for _ in 0..2 {
        press(&mut workbench, KeyCode::Down);
    }
    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        let created_ok = created_path
            .metadata()
            .ok()
            .is_some_and(|m| m.is_file() && m.len() == 0);
        let renamed_ok = !old_path.exists()
            && new_path.is_file()
            && std::fs::read_to_string(&new_path)
                .ok()
                .is_some_and(|text| text == "old\n");
        let deleted_ok = !delete_path.exists();
        created_ok && renamed_ok && deleted_ok
    });
}

#[test]
fn test_lsp_completion_resolve_and_confirm_applies_snippet_and_auto_import() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    for _ in 0.."fn main() {}".chars().count() {
        press(&mut workbench, KeyCode::Right);
    }

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().ui.completion.visible
            && (0..w.state().ui.completion.visible_len())
                .filter_map(|i| w.state().ui.completion.visible_item(i))
                .any(|item| item.raw.label == "stubSnippet")
    });

    press(&mut workbench, KeyCode::Tab);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let completion = &w.state().ui.completion;
        let Some(item) = completion.selected_item() else {
            return false;
        };
        item.raw.label == "stubSnippet"
            && item.raw.detail.as_deref() == Some("resolved:2")
            && item
                .raw
                .documentation
                .as_deref()
                .is_some_and(|d| d.contains("stub resolved docs for 2"))
    });

    press(&mut workbench, KeyCode::Enter);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let expected_line = "fn main() {}stubFn(arg)";
        let arg_start = expected_line.find("arg").unwrap_or(0);
        let arg_end = arg_start.saturating_add("arg".chars().count());

        w.state().editor.pane.active_tab().is_some_and(|tab| {
            tab.buffer.text() == "use auto_import;\nfn main() {}stubFn(arg)\n"
                && tab.buffer.cursor() == (1, arg_end)
                && tab
                    .buffer
                    .selection()
                    .is_some_and(|sel| sel.range() == ((1, arg_start), (1, arg_end)))
        })
    });
}

#[test]
fn the_server_sees_the_same_text_after_a_completion_with_an_import() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    for _ in 0.."fn main() {}".chars().count() {
        press(&mut workbench, KeyCode::Right);
    }

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().ui.completion.visible
            && (0..w.state().ui.completion.visible_len())
                .filter_map(|i| w.state().ui.completion.visible_item(i))
                .any(|item| item.raw.label == "stubSnippet")
    });

    press(&mut workbench, KeyCode::Tab);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let completion = &w.state().ui.completion;
        let Some(item) = completion.selected_item() else {
            return false;
        };
        item.raw.label == "stubSnippet" && item.raw.detail.as_deref() == Some("resolved:2")
    });

    press(&mut workbench, KeyCode::Enter);

    for ch in "xy".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }

    // 服务器依次应用收到的增量，得到的内容要和编辑器里一样。
    let trace = || std::fs::read_to_string(&trace_path).unwrap_or_default();
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let tab = w.state().editor.pane.active_tab();
        let expected = "use auto_import;\nfn main() {}stubFn(xy)\n";
        tab.is_some_and(|tab| tab.buffer.text() == expected)
            && trace().contains(&format!("text {}", serde_json::json!(expected)))
    });
    assert!(
        !trace().contains("\"full\":true"),
        "sent the whole document"
    );
}

#[test]
fn test_lsp_quit_sends_shutdown_and_exit() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char('q'));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        let trace = std::fs::read_to_string(&trace_path).unwrap_or_default();
        trace.contains("request shutdown") && trace.contains("notification exit")
    });
}

#[test]
fn test_lsp_completion_session_reuse_skips_extra_requests() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path).remove("NEKODE_LSP_STUB_COMPLETION_INCOMPLETE");

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let completion = &w.state().ui.completion;
        completion.visible
            && completion
                .visible_item(0)
                .and_then(|item| item.raw.detail.as_deref())
                .is_some_and(|d| d == "resolved:1")
    });
    assert_eq!(
        trace_count(&trace_path, "request textDocument/completion"),
        1
    );
    assert_eq!(
        trace_count(&trace_path, "request completionItem/resolve"),
        1
    );

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));

    let started = Instant::now();
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        if started.elapsed() < Duration::from_millis(200) {
            return false;
        }
        trace_count(&trace_path, "request textDocument/completion") == 1
    });
}

#[test]
fn test_lsp_completion_incomplete_disables_session_reuse() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path).set("NEKODE_LSP_STUB_COMPLETION_INCOMPLETE", "1");

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().ui.completion.visible && w.state().ui.completion.is_incomplete
    });

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        trace_count(&trace_path, "request textDocument/completion") >= 2
    });
}

#[test]
fn test_completion_popup_does_not_close_on_background_lsp_requests() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .problems
            .items()
            .iter()
            .any(|item| item.message == "didOpen")
    });

    press(&mut workbench, KeyCode::Char('s'));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().ui.completion.visible && w.state().ui.completion.visible_len() > 0
    });

    let started = Instant::now();
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        if !w.state().ui.completion.visible {
            panic!("completion popup closed after {:?}", started.elapsed());
        }
        started.elapsed() >= Duration::from_millis(350)
    });
}

#[test]
fn test_idle_hover_does_not_trigger_without_mouse_target() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .problems
            .items()
            .iter()
            .any(|item| item.message == "didOpen")
    });

    // Ensure the idle hover timer starts after the file is opened.
    press(&mut workbench, KeyCode::Right);

    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(850) {
        drain_runtime_messages(&mut workbench, &rx);
        workbench.tick();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!traced(&trace_path, "request textDocument/hover"));
}

#[test]
fn test_idle_hover_does_not_trigger_when_mouse_is_only_after_identifier() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "foo \n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    render_once(&mut workbench, 120, 40);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::RustAnalyzer)
    });

    let (foo_x, foo_y) =
        find_text_position(&mut workbench, 120, 40, "foo").expect("rendered foo position");

    let _ = workbench.handle_input(&InputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: foo_x.saturating_add(3),
        row: foo_y,
        modifiers: KeyModifiers::NONE,
    }));

    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(850) {
        drain_runtime_messages(&mut workbench, &rx);
        workbench.tick();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!traced(&trace_path, "request textDocument/hover"));
}

#[test]
fn test_hover_response_does_not_show_after_user_input() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path).set(
        "NEKODE_LSP_STUB_HOVER_DELAY_MS",
        std::ffi::OsStr::new("200"),
    );

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::RustAnalyzer)
    });

    press(&mut workbench, KeyCode::F(2));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        traced(&trace_path, "request textDocument/hover")
    });

    press(&mut workbench, KeyCode::Char('x'));

    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(450) {
        drain_runtime_messages(&mut workbench, &rx);
        workbench.tick();
        assert!(
            workbench.state().ui.hover.display_text().is_none(),
            "unexpected hover message: {:?}",
            workbench.state().ui.hover.display_text()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(traced(&trace_path, "notification $/cancelRequest"));
}

#[test]
fn test_completion_closes_after_deleting_trigger() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::RustAnalyzer)
    });

    press(&mut workbench, KeyCode::Char('.'));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().ui.completion.visible
            && (0..w.state().ui.completion.visible_len())
                .filter_map(|i| w.state().ui.completion.visible_item(i))
                .any(|item| item.raw.label == "stubItem")
    });

    press(&mut workbench, KeyCode::Backspace);

    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(400) {
        drain_runtime_messages(&mut workbench, &rx);
        workbench.tick();
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(!workbench.state().ui.completion.visible);
    assert_eq!(workbench.state().ui.completion.visible_len(), 0);
    assert!(workbench.state().ui.completion.request.is_none());
    assert!(workbench.state().ui.completion.pending_request.is_none());
}

#[test]
fn test_completion_filters_items_while_typing() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::RustAnalyzer)
    });

    press_with(&mut workbench, KeyModifiers::CONTROL, KeyCode::Char(' '));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let completion = &w.state().ui.completion;
        completion.visible
            && (0..completion.visible_len())
                .filter_map(|idx| completion.visible_item(idx))
                .any(|item| item.raw.label == "stubSnippet")
    });

    for ch in "stubI".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }

    let labels = workbench
        .state()
        .ui
        .completion
        .visible_indices
        .iter()
        .filter_map(|idx| {
            workbench
                .state()
                .ui
                .completion
                .all_items
                .get(*idx)
                .map(|item| item.raw.label.as_str())
        })
        .collect::<Vec<_>>();
    assert_eq!(labels, vec!["stubItem", "stubItem2"]);
}

#[test]
fn test_inlay_hints_are_applied_for_single_line_file() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "let mut logging_guard = logging::init();").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let Some(tab) = w.state().editor.pane.active_tab() else {
            return false;
        };
        tab.inlay_hint_line(0)
            .is_some_and(|hints| hints.iter().any(|hint| hint == ": hint0"))
    });
    assert!(traced(&trace_path, "request textDocument/inlayHint"));
}

#[test]
fn test_inlay_hints_refresh_after_viewport_size_change() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    let mut content = String::new();
    for i in 0..60usize {
        content.push_str(&format!("// line {i}\n"));
    }
    std::fs::write(&a_path, content).unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    // Render once so `SetViewportSize` is dispatched; the follow-up inlay-hints request should
    // expand beyond the default viewport height (20 lines).
    {
        let mut backend = nekode::ui::backend::test::TestBackend::new(120, 80);
        workbench.render(
            &mut backend,
            nekode::ui::core::geom::Rect::new(0, 0, 120, 80),
        );
        let _ = workbench.flush_post_render_sync();
    }

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let Some(tab) = w.state().editor.pane.active_tab() else {
            return false;
        };
        tab.inlay_hint_line(22)
            .is_some_and(|hints| hints.iter().any(|hint| hint == ": hint22"))
    });
}

#[test]
fn test_inlay_hints_refresh_after_mouse_scroll() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    let mut content = String::new();
    for i in 0..200usize {
        content.push_str(&format!("// line {i}\n"));
    }
    std::fs::write(&a_path, content).unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    // Render once so editor mouse events have a hit-testable area.
    {
        let mut backend = nekode::ui::backend::test::TestBackend::new(120, 50);
        workbench.render(
            &mut backend,
            nekode::ui::core::geom::Rect::new(0, 0, 120, 50),
        );
        let _ = workbench.flush_post_render_sync();
    }

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let Some(tab) = w.state().editor.pane.active_tab() else {
            return false;
        };
        tab.inlay_hint_line(0)
            .is_some_and(|hints| hints.iter().any(|hint| hint == ": hint0"))
    });

    let scroll = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 60,
        row: 10,
        modifiers: KeyModifiers::NONE,
    };
    let _ = workbench.handle_input(&InputEvent::Mouse(scroll));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        let Some(tab) = w.state().editor.pane.active_tab() else {
            return false;
        };

        // Ensure the viewport moved and a follow-up inlay-hints request replaced the range.
        if tab.viewport.line_offset == 0 {
            return false;
        }

        let start = tab.viewport.line_offset;
        let target = format!(": hint{start}");

        tab.inlay_hint_line(0).is_none()
            && tab
                .inlay_hint_line(start)
                .is_some_and(|hints| hints.iter().any(|hint| hint == &target))
    });
}

#[test]
fn test_signature_help_closes_after_cursor_leaves_call() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::RustAnalyzer)
    });

    for ch in "String::from".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }
    press(&mut workbench, KeyCode::Char('('));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().ui.signature_help.text.is_some()
    });

    press(&mut workbench, KeyCode::Right);
    press(&mut workbench, KeyCode::Char(';'));
    press(&mut workbench, KeyCode::Enter);

    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(400) {
        drain_runtime_messages(&mut workbench, &rx);
        workbench.tick();
        assert!(
            workbench.state().ui.signature_help.text.is_none(),
            "signature help popup did not close: {:?}",
            workbench.state().ui.signature_help
        );
        assert!(workbench.state().ui.signature_help.request.is_none());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_signature_help_closes_after_mouse_moves_cursor_outside_call() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "\nlet outside_target = 1;\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .lsp
            .server_capabilities
            .keys()
            .any(|k| k.server == LspServerKind::RustAnalyzer)
    });

    for ch in "String::from".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }
    press(&mut workbench, KeyCode::Char('('));

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state().ui.signature_help.text.is_some()
    });

    let (call_x, call_y) =
        find_text_position(&mut workbench, 120, 40, "String::from").expect("call rendered");
    let target_x = call_x;
    let target_y = call_y.saturating_add(1);

    let _ = workbench.handle_input(&InputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: target_x,
        row: target_y,
        modifiers: KeyModifiers::NONE,
    }));

    drain_runtime_messages(&mut workbench, &rx);
    workbench.tick();

    assert!(
        workbench.state().ui.signature_help.text.is_none(),
        "signature help popup did not close after mouse move: {:?}",
        workbench.state().ui.signature_help
    );
    assert!(workbench.state().ui.signature_help.request.is_none());
}

#[test]
fn test_signature_help_does_not_open_on_comma_when_inactive() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.go");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path);

    std::fs::write(&a_path, "foo(\"a\")\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        w.state()
            .problems
            .items()
            .iter()
            .any(|item| item.message == "didOpen")
    });

    // Move cursor to `foo("a"|)` so inserting a comma is an "edit inside an existing call".
    for _ in 0..7 {
        press(&mut workbench, KeyCode::Right);
    }

    assert!(
        workbench.state().ui.signature_help.text.is_none(),
        "expected signature help inactive before typing comma"
    );

    press(&mut workbench, KeyCode::Char(','));

    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(450) {
        drain_runtime_messages(&mut workbench, &rx);
        workbench.tick();
        assert!(!traced(&trace_path, "request textDocument/signatureHelp"));

        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_lsp_progress_end_triggers_inlay_hints_refresh() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");

    let _env = stub_env(&trace_path).set("NEKODE_LSP_STUB_SEND_PROGRESS", "1");

    std::fs::write(&a_path, "fn main() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());

    open(&mut workbench, &a_path);

    // 服务器答完第一次请求才说索引好了，之后要再问一次。
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        trace_count(&trace_path, "request textDocument/inlayHint") == 2
    });
}

/// 假服务器收到的 `path` 里的全文。
fn sent_text(trace_path: &Path, text: &str) -> bool {
    traced(trace_path, &format!("text {}", serde_json::json!(text)))
}

#[test]
fn the_server_hears_about_changes_in_background_tabs() {
    let dir = tempdir().unwrap();
    let (a_path, b_path) = (dir.path().join("a.rs"), dir.path().join("b.rs"));
    let trace_path = dir.path().join("lsp_trace.txt");
    let _env = stub_env(&trace_path);
    std::fs::write(&a_path, "a\n").unwrap();
    std::fs::write(&b_path, "b\n").unwrap();

    let (mut workbench, rx) = start(dir.path());
    open(&mut workbench, &b_path);
    open(&mut workbench, &a_path);
    // 别的程序改了后台的 b.rs，编辑器会重新读一遍。
    std::fs::write(&b_path, "from another program\n").unwrap();
    drive_until(&mut workbench, &rx, Duration::from_secs(10), |_| {
        sent_text(&trace_path, "from another program\n")
    });
}

#[test]
fn a_restarted_server_gets_every_open_file_again() {
    let dir = tempdir().unwrap();
    let (a_path, b_path) = (dir.path().join("a.rs"), dir.path().join("b.rs"));
    let (trace_path, crash) = (dir.path().join("lsp_trace.txt"), dir.path().join("crash"));
    let _env = stub_env(&trace_path).set("NEKODE_LSP_STUB_CRASH_ONCE", &crash);
    std::fs::write(&a_path, "a\n").unwrap();
    std::fs::write(&b_path, "b\n").unwrap();

    let (mut workbench, rx) = start(dir.path());
    open(&mut workbench, &a_path);
    open(&mut workbench, &b_path);
    let opened = || trace_count(&trace_path, "didOpen");
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        opened() == 2
    });
    std::fs::write(&crash, "").unwrap();
    let start = Instant::now();
    while opened() < 4 {
        assert!(start.elapsed() < Duration::from_secs(5), "never reopened");
        press(&mut workbench, KeyCode::Char('x'));
        drain_runtime_messages(&mut workbench, &rx);
        workbench.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn typing_before_the_server_is_ready_sends_the_whole_text() {
    let dir = tempdir().unwrap();
    let a_path = dir.path().join("a.rs");
    let trace_path = dir.path().join("lsp_trace.txt");
    let _env = stub_env(&trace_path);
    std::fs::write(&a_path, "中x\n").unwrap();

    let (mut workbench, rx) = start(dir.path());
    open(&mut workbench, &a_path);
    press(&mut workbench, KeyCode::End);
    press(&mut workbench, KeyCode::Char('y'));
    let detail = |version: u32, full: bool, text: &str| {
        let changes = serde_json::json!([{ "full": full, "text": text }]);
        let detail = serde_json::json!({ "version": version, "changes": changes });
        format!("didChange detail {detail}")
    };
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        !w.state().lsp.server_capabilities.is_empty()
    });
    wait_for_trace(&trace_path, &detail(1, true, "中xy\n"));
    press(&mut workbench, KeyCode::Char('z'));
    wait_for_trace(&trace_path, &detail(2, false, "z"));
}

#[test]
fn the_server_hears_about_files_changed_on_disk() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (a_path, b_path) = (root.join("a.rs"), root.join("b.rs"));
    let trace_path = root.join("lsp_trace.txt");
    let _env = stub_env(&trace_path);
    std::fs::write(&a_path, "a\n").unwrap();
    std::fs::write(&b_path, "b\n").unwrap();

    let (mut workbench, rx) = start(&root);
    open(&mut workbench, &a_path);
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        traced(&trace_path, "didOpen")
    });
    std::fs::write(&b_path, "from another program\n").unwrap();
    drive_until(&mut workbench, &rx, Duration::from_secs(10), |_| {
        let trace = std::fs::read_to_string(&trace_path).unwrap_or_default();
        let mut told = trace.lines().filter(|line| line.starts_with("watched "));
        told.any(|line| line.contains("/b.rs"))
    });
}

/// 打开内容是 `text` 的 a.rs，等服务器准备好。返回第一个词在屏幕上的位置。
fn ready_on_screen(dir: &Path, text: &str) -> (Workbench, mpsc::Receiver<AppMessage>, (u16, u16)) {
    let a_path = dir.join("a.rs");
    std::fs::write(&a_path, text).unwrap();
    let (mut workbench, rx) = start(dir);
    open(&mut workbench, &a_path);
    render_once(&mut workbench, 120, 40);
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |w| {
        !w.state().lsp.server_capabilities.is_empty()
    });
    let word = text.split_whitespace().next().unwrap();
    let at = find_text_position(&mut workbench, 120, 40, word).expect("the text is shown");
    (workbench, rx, at)
}

fn point(workbench: &mut Workbench, kind: MouseEventKind, (column, row): (u16, u16)) {
    let _ = workbench.handle_input(&InputEvent::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }));
}

#[test]
fn an_idle_hover_needs_a_new_mouse_movement() {
    let dir = tempdir().unwrap();
    let trace_path = dir.path().join("lsp_trace.txt");
    let _env = stub_env(&trace_path);
    let (mut workbench, rx, word) = ready_on_screen(dir.path(), &"name\n".repeat(100));
    let asked = || trace_count(&trace_path, "request textDocument/hover");
    let mut expected = 0;
    for dismiss in [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp] {
        point(&mut workbench, MouseEventKind::Moved, word);
        expected += 1;
        drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
            asked() == expected
        });
        // 按键收起说明，或者滚走了，都不该自己再弹出来。
        press(&mut workbench, KeyCode::Esc);
        point(&mut workbench, dismiss, word);
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(800) {
            drain_runtime_messages(&mut workbench, &rx);
            workbench.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(asked(), expected);
    }
}

#[test]
fn moving_the_mouse_after_typing_does_not_lose_the_refresh() {
    let dir = tempdir().unwrap();
    let trace_path = dir.path().join("lsp_trace.txt");
    let _env = stub_env(&trace_path);
    let (mut workbench, rx, word) = ready_on_screen(dir.path(), "name\n");
    let asked = || trace_count(&trace_path, "request textDocument/inlayHint");
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| asked() > 0);
    let before = asked();
    press(&mut workbench, KeyCode::Char('x'));
    point(&mut workbench, MouseEventKind::Moved, word);
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |_| {
        asked() > before
    });
}

#[test]
fn a_jump_asked_while_the_project_loads_happens_once_it_is_ready() {
    let dir = tempdir().unwrap();
    let (a_path, target) = (
        dir.path().join("a.rs"),
        dir.path().join("definition_target.rs"),
    );
    let trace_path = dir.path().join("lsp_trace.txt");
    let _env = stub_env(&trace_path).set("NEKODE_LSP_STUB_LOADING", "1");
    std::fs::write(&a_path, "fn main() {}\n").unwrap();
    std::fs::write(&target, "pub fn target() {}\n").unwrap();

    let (mut workbench, rx) = start(dir.path());
    open(&mut workbench, &a_path);
    press(&mut workbench, KeyCode::F(12));
    drive_until(&mut workbench, &rx, Duration::from_secs(3), |workbench| {
        let tab = workbench.state().active_tab().unwrap();
        tab.path.as_deref() == Some(&target)
    });
    let asked = trace_count(&trace_path, "request textDocument/definition");
    assert_eq!(asked, 2);
    assert!(workbench.state().ui.notice.is_none());
}

#[test]
fn reviewing_changes_starts_the_server_before_a_file_is_opened() {
    let dir = tempdir().unwrap();
    let trace_path = dir.path().join("lsp_trace.txt");
    let _env = stub_env(&trace_path);
    let git = |args: &[&str]| {
        let git = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir.path())
            .output();
        assert!(git.unwrap().status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(dir.path().join("a.rs"), "fn main() {}\n").unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "notes\n").unwrap();
    git(&["add", "a.rs", "notes.txt"]);
    git(&["commit", "-qm", "first"]);
    std::fs::write(dir.path().join("a.rs"), "fn main() { new() }\n").unwrap();

    let (mut workbench, rx) = start(dir.path());
    // 仓库是在后台找的，读到了旧内容就是找到了。
    open(&mut workbench, &notes);
    drive_until(&mut workbench, &rx, Duration::from_secs(5), |workbench| {
        let tab = workbench.state().active_tab();
        tab.is_some_and(|tab| tab.changes().is_some())
    });
    assert!(!traced(&trace_path, "request initialize"));
    press(&mut workbench, KeyCode::F(1));
    for ch in "review".chars() {
        press(&mut workbench, KeyCode::Char(ch));
    }
    press(&mut workbench, KeyCode::Enter);
    drive_until(&mut workbench, &rx, Duration::from_secs(5), |_| {
        traced(&trace_path, "request initialize")
    });
    assert!(!traced(&trace_path, "didOpen"));
}
