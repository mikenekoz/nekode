//! 在 tmux 里运行时，和 tmux 商量的事。
//!
//! nekode 的输出先到 tmux，再由它转给外面真正的终端。它默认会丢掉不认识的内容，所以图片和
//! 剪贴板要请它原样放行；外面的终端还可能中途换掉：断开后，再从别的窗口连回来。

use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const QUESTION: &str = "#{client_pid}|#{allow-passthrough}|#{extended-keys}|\
#{extended-keys-format}|#{client_termtype}";

/// tmux 现在的情况。没有的选项是空的，旧版本就缺几个。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TmuxStatus {
    /// 连着 tmux 的客户端，换一个窗口连上来就会变。
    client: String,
    passthrough: String,
    extended_keys: String,
    extended_keys_format: String,
    /// 外面的终端自报的名字，例如 `ghostty 1.3.1`。
    pub outer_name: String,
}

impl TmuxStatus {
    pub(super) fn parse(answer: &str) -> Option<Self> {
        let mut fields = answer.trim_end().splitn(5, '|').map(String::from);
        Some(Self {
            client: fields.next()?,
            passthrough: fields.next()?,
            extended_keys: fields.next()?,
            extended_keys_format: fields.next()?,
            outer_name: fields.next()?,
        })
    }

    /// 包起来的内容会不会原样交给外面的终端。3.3 以前没有这个选项，一律放行。
    pub fn lets_through(&self) -> bool {
        self.passthrough != "off"
    }

    /// 组合键会不会按 csi-u 编码送进来，另一种编码 crossterm 不认识。3.5 以前不能选格式，
    /// 只有 csi-u；3.2 以前没有组合键。
    pub fn sends_csi_u(&self) -> bool {
        matches!(self.extended_keys.as_str(), "on" | "always")
            && matches!(self.extended_keys_format.as_str(), "" | "csi-u")
    }
}

/// nekode 所在的窗格。
#[derive(Debug, Clone)]
struct Pane(String);

impl Pane {
    fn current() -> Option<Self> {
        std::env::var_os("TMUX")?;
        std::env::var("TMUX_PANE").ok().map(Self)
    }

    fn status(&self) -> Option<TmuxStatus> {
        TmuxStatus::parse(&tmux(&["display-message", "-p", "-t", &self.0, QUESTION])?)
    }

    /// 只给这一个窗格放行，别的窗格和用户的设置都不受影响。返回有没有改动。
    ///
    /// 要的是 `all`：只写 `on` 的话，tmux 正要重画时会把经过的内容丢掉，图片和配色的查询
    /// 时有时无。3.3 只有 `on`，更早的版本不用设。
    fn open_passthrough(&self, status: &TmuxStatus) -> bool {
        let set = |value| {
            let args = [
                "set-option",
                "-p",
                "-t",
                &self.0,
                "allow-passthrough",
                value,
            ];
            tmux(&args).is_some()
        };
        match status.passthrough.as_str() {
            "off" => set("all") || set("on"),
            "on" => set("all"),
            _ => false,
        }
    }

    fn close_passthrough(&self) {
        tmux(&["set-option", "-p", "-u", "-t", &self.0, "allow-passthrough"]);
    }
}

fn tmux(args: &[&str]) -> Option<String> {
    let output = Command::new("tmux")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let answer = || String::from_utf8_lossy(&output.stdout).into_owned();
    output.status.success().then(answer)
}

/// 连回来的人总要隔一会儿才有动作，所以停了这么久之后又有输入，才值得再问一次。
const AWAY: Duration = Duration::from_secs(1);
/// 刚连上时 tmux 正忙着重画，等它忙完。
const SETTLE_TIME: Duration = Duration::from_millis(300);
/// 刚连上时 tmux 自己也还不知道外面是什么终端，隔着网络要等它答完，过一会儿再问。
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
const MAX_RETRIES: u8 = 3;

/// 运行期间和 tmux 的联系。
pub struct TmuxLink {
    pane: Pane,
    status: TmuxStatus,
    /// 放行是 nekode 打开的，退出时要还原。
    opened_passthrough: bool,
    last_input: Instant,
    /// 打算什么时候再问一次。
    ask_at: Option<Instant>,
    retries: u8,
    answer: Option<mpsc::Receiver<TmuxStatus>>,
}

impl TmuxLink {
    /// 不在 tmux 里就是 `None`。
    pub fn open() -> Option<Self> {
        let pane = Pane::current()?;
        let mut status = pane.status()?;
        let opened_passthrough = pane.open_passthrough(&status);
        if opened_passthrough {
            status = pane.status()?;
        }
        let now = Instant::now();
        let is_unknown = status.outer_name.is_empty();
        Some(Self {
            pane,
            status,
            opened_passthrough,
            last_input: now,
            ask_at: is_unknown.then(|| now + RETRY_INTERVAL),
            retries: 0,
            answer: None,
        })
    }

    pub fn status(&self) -> &TmuxStatus {
        &self.status
    }

    /// 有输入时调用。隔了一阵才有的话，过一会儿就问问外面的终端还是不是原来那个。
    pub fn on_input(&mut self, now: Instant) {
        let last = std::mem::replace(&mut self.last_input, now);
        let is_asking = self.ask_at.is_some() || self.answer.is_some();
        if now.duration_since(last) >= AWAY && !is_asking {
            self.ask_at = Some(now + SETTLE_TIME);
        }
    }

    /// 主循环每一圈调用。外面的终端换过了就返回真。
    pub fn poll(&mut self, now: Instant) -> bool {
        if self.ask_at.is_some_and(|at| at <= now) {
            self.ask_at = None;
            let (tx, rx) = mpsc::channel();
            let pane = self.pane.clone();
            std::thread::spawn(move || pane.status().map(|status| tx.send(status)));
            self.answer = Some(rx);
        }
        let Some(answer) = &self.answer else {
            return false;
        };
        let status = match answer.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            // 没问到，当作没有变化。
            Err(mpsc::TryRecvError::Disconnected) => self.status.clone(),
            Ok(status) => status,
        };
        self.answer = None;
        if status.outer_name.is_empty() && self.retries < MAX_RETRIES {
            self.retries += 1;
            self.ask_at = Some(now + RETRY_INTERVAL);
            return false;
        }
        self.retries = 0;
        let changed = status != self.status;
        self.status = status;
        changed
    }
}

impl Drop for TmuxLink {
    fn drop(&mut self) {
        if self.opened_passthrough {
            self.pane.close_passthrough();
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tui/tmux.rs"]
mod tests;
