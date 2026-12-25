//! 语言服务器进程：启动、握手，断了以后隔一会儿再启动。

use super::convert::{client_capabilities, path_to_url, workspace_folder};
use super::reader::Reader;
use super::{lock, LspClient};
use crate::kernel::lsp_status::LspServerPhase;
use crate::kernel::Action;
use lsp_server::{Message, Notification, Request};
use lsp_types::notification::Notification as _;
use lsp_types::request::Request as _;
use std::io::{self, BufRead, BufReader, BufWriter, Read};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Connection {
    Starting,
    Ready,
    Failed,
}

/// 发给服务器的消息。握手完成之前先攒着，之后按原来的顺序发出。
pub(super) struct Outbox {
    connection: Connection,
    queue: Vec<Message>,
    tx: mpsc::Sender<Message>,
}

impl Outbox {
    pub(super) fn new(tx: mpsc::Sender<Message>) -> Self {
        Self {
            connection: Connection::Starting,
            queue: Vec::new(),
            tx,
        }
    }

    pub(super) fn connection(&self) -> Connection {
        self.connection
    }

    pub(super) fn send(&mut self, msg: Message) {
        match self.connection {
            Connection::Starting => self.queue.push(msg),
            Connection::Ready => self.send_now(msg),
            Connection::Failed => {}
        }
    }

    /// 不等握手完成：握手本身，还有对服务器的答复。
    pub(super) fn send_now(&mut self, msg: Message) {
        if self.tx.send(msg).is_err() {
            self.fail();
        }
    }

    pub(super) fn finish_handshake(&mut self) {
        self.connection = Connection::Ready;
        self.send(Message::Notification(Notification::new(
            lsp_types::notification::Initialized::METHOD.to_string(),
            lsp_types::InitializedParams {},
        )));
        for msg in std::mem::take(&mut self.queue) {
            self.send(msg);
        }
    }

    pub(super) fn fail(&mut self) {
        self.connection = Connection::Failed;
        self.queue.clear();
    }
}

pub(super) struct LspProcess {
    pub(super) started: Instant,
    pub(super) outbox: Arc<Mutex<Outbox>>,
    pub(super) child: Child,
}

impl Drop for LspProcess {
    fn drop(&mut self) {
        // 自己退出了的也要 `wait` 一次，不然会留下僵尸进程。
        if let Ok(Some(status)) = self.child.try_wait() {
            tracing::info!(%status, "lsp server exited");
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 运行这么久没有崩溃，就当它是好的。
const STABLE_AFTER: Duration = Duration::from_secs(30);

impl LspClient {
    pub(super) fn schedule_restart_backoff(&mut self) {
        let doublings = self.restart_attempts.min(6);
        self.restart_attempts += 1;
        let delay = Duration::from_millis(200 << doublings).min(Duration::from_secs(5));
        self.restart_backoff_until = Some(Instant::now() + delay);
    }

    /// 服务器在运行，或者正在启动。没有就启动；刚失败过的，过一会儿再试。
    pub(super) fn ensure_started(&mut self) -> bool {
        if self.exiting.load(Ordering::Relaxed) {
            return false;
        }
        let connection = self
            .process
            .as_ref()
            .map(|process| lock(&process.outbox).connection());
        match connection {
            Some(Connection::Starting | Connection::Ready) => return true,
            Some(Connection::Failed) => {
                let process = self.process.take();
                // 运行过一阵才算好了；一启动就崩溃的，要越等越久。
                if process.is_some_and(|process| process.started.elapsed() >= STABLE_AFTER) {
                    self.restart_attempts = 0;
                }
                self.doc_versions.clear();
                lock(&self.in_flight).clear();
                self.schedule_restart_backoff();
                return false;
            }
            None => {}
        }
        if self
            .restart_backoff_until
            .is_some_and(|until| Instant::now() < until)
        {
            return false;
        }

        match self.start() {
            Ok(process) => self.process = Some(process),
            Err(err) => {
                tracing::error!(server = ?self.server, command = %self.launch.command, %err, "start lsp server failed");
                self.report_phase(if err.kind() == io::ErrorKind::NotFound {
                    LspServerPhase::NotFound
                } else {
                    LspServerPhase::Stopped
                });
                self.schedule_restart_backoff();
            }
        }
        self.process.is_some()
    }

    fn start(&mut self) -> io::Result<LspProcess> {
        let folder = workspace_folder(&self.root)
            .ok_or_else(|| io::Error::other("workspace path is not a valid file:// uri"))?;
        tracing::info!(
            server = ?self.server,
            root = %self.root.display(),
            command = %self.launch.command,
            args = ?self.launch.args,
            "starting lsp server"
        );
        let mut child = Command::new(&self.launch.command)
            .args(&self.launch.args)
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (tx, rx) = mpsc::channel();
        let outbox = Arc::new(Mutex::new(Outbox::new(tx)));
        // 下面哪一步失败了，`process` 被丢掉时进程也会结束。
        let process = LspProcess {
            started: Instant::now(),
            outbox: outbox.clone(),
            child,
        };
        let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
            return Err(io::Error::other("lsp server has no stdio"));
        };
        // 要在读线程之前：它可能马上就报告进程已经退出。
        self.report_phase(LspServerPhase::Starting);

        let init_id = self.next_id();
        let reader = Reader {
            name: self.name(),
            server: self.server,
            root: self.root.clone(),
            ctx: self.ctx.clone(),
            init_id: init_id.into(),
            outbox: outbox.clone(),
            in_flight: self.in_flight.clone(),
            exiting: self.exiting.clone(),
            workspace_folder: folder.clone(),
            encoding: Default::default(),
            is_loading: Default::default(),
            is_indexing: Default::default(),
        };
        spawn_thread("nekode-lsp-writer", move || write_loop(stdin, rx))?;
        spawn_thread("nekode-lsp-reader", move || reader.run(stdout))?;
        spawn_thread("nekode-lsp-stderr", move || log_stderr(stderr))?;

        lock(&outbox).send_now(Message::Request(Request::new(
            init_id.into(),
            lsp_types::request::Initialize::METHOD.to_string(),
            self.initialize_params(folder),
        )));
        Ok(process)
    }

    #[allow(deprecated)]
    fn initialize_params(&self, folder: lsp_types::WorkspaceFolder) -> lsp_types::InitializeParams {
        lsp_types::InitializeParams {
            process_id: Some(std::process::id()),
            root_uri: path_to_url(&self.root),
            initialization_options: self.launch.initialization_options.clone(),
            capabilities: client_capabilities(),
            workspace_folders: Some(vec![folder]),
            client_info: Some(lsp_types::ClientInfo {
                name: "nekode".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
            ..Default::default()
        }
    }

    fn report_phase(&self, phase: LspServerPhase) {
        self.ctx.dispatch(Action::LspServerPhase {
            name: self.name(),
            server: self.server,
            root: self.root.clone(),
            phase,
        });
    }

    pub(super) fn send(&mut self, msg: Message) {
        if let Some(process) = &self.process {
            lock(&process.outbox).send(msg);
        }
    }

    pub(super) fn notify<N: lsp_types::notification::Notification>(&mut self, params: N::Params) {
        let notification = Notification::new(N::METHOD.to_string(), params);
        self.send(Message::Notification(notification));
    }
}

fn spawn_thread(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(run)
        .map(drop)
}

/// 写不进去说明进程没了，读线程会发现并报告。
fn write_loop(stdin: ChildStdin, rx: mpsc::Receiver<Message>) {
    let mut stdin = BufWriter::new(stdin);
    for msg in rx {
        if msg.write(&mut stdin).is_err() {
            break;
        }
    }
}

/// 一行一行地读到结束。不是 UTF-8 的字符换成 `�`，不能因为它停下：服务器还在往里写。
pub(super) fn text_lines(mut from: impl BufRead) -> impl Iterator<Item = String> {
    std::iter::from_fn(move || {
        let mut line = Vec::new();
        let len = from.read_until(b'\n', &mut line).ok()?;
        (len > 0).then(|| String::from_utf8_lossy(&line).trim_end().to_string())
    })
}

/// 把服务器的错误输出写进日志，每秒最多 20 行。
fn log_stderr(stderr: impl Read) {
    const WINDOW: Duration = Duration::from_secs(1);
    const MAX_LINES: usize = 20;
    let mut window_started = Instant::now();
    let mut lines = 0;
    for line in text_lines(BufReader::new(stderr)) {
        if window_started.elapsed() >= WINDOW {
            if lines > MAX_LINES {
                tracing::warn!(dropped = lines - MAX_LINES, "lsp stderr rate-limited");
            }
            window_started = Instant::now();
            lines = 0;
        }
        if !line.is_empty() {
            lines += 1;
            if lines <= MAX_LINES {
                tracing::warn!("lsp: {line}");
            }
        }
    }
}
