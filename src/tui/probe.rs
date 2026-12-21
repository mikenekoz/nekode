//! 启动时向终端查询能力。
//!
//! 环境变量在 SSH 下基本不可靠（服务器默认不接收 `COLORTERM` / `TERM_PROGRAM`），所以直接问
//! 终端。必须在事件循环启动之前做完：crossterm 不认识这些应答，会把它们当成按键输入。
//!
//! 所有查询一次发出，以 DA1 收尾。终端按顺序应答，且几乎都会回 DA1，因此收到 DA1 就说明
//! 前面不会再有别的应答，不支持的查询也不必等超时。

use super::terminal_guard::KeyboardProtocol;
use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

/// 用来探测真彩色的前景无关颜色：设成背景色再读回来，读得到原值才算支持。
const PROBE_RGB: [&str; 3] = ["17", "34", "51"];

/// 依次为：kitty 键盘协议、终端名与版本、真彩色（设色 → 读回 → 复位）、DA1。
const QUERIES: &[u8] = b"\x1b[?u\x1b[>0q\x1b[48;2;17;34;51m\x1bP$qm\x1b\\\x1b[0m\x1b[c";

/// 距上次收到数据多久没动静就放弃。SSH 往返可能有几百毫秒，留足余量，避免应答迟到后
/// 被当成用户输入。
const IDLE_TIMEOUT: Duration = Duration::from_millis(1500);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalCapabilities {
    /// 终端自报的名字与版本，例如 `ghostty 1.3.1`、`tmux 3.8a`。
    pub name: Option<String>,
    pub kitty_keyboard: bool,
    pub true_color: bool,
    /// 是否等到了 DA1；为假说明应答不完整。
    pub complete: bool,
}

/// 查询当前终端。要求已进入 raw mode；stdin/stdout 不是终端时返回默认值。
pub fn probe_terminal() -> TerminalCapabilities {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return TerminalCapabilities::default();
    }
    query_terminal().unwrap_or_else(|err| {
        tracing::warn!(error = ?err, "terminal probe failed");
        TerminalCapabilities::default()
    })
}

fn query_terminal() -> io::Result<TerminalCapabilities> {
    let mut stdout = io::stdout();
    stdout.write_all(QUERIES)?;
    stdout.flush()?;

    let started = Instant::now();
    let mut last_data = started;
    let mut replies = Vec::new();
    let mut caps = TerminalCapabilities::default();
    while !caps.complete {
        let remaining = IDLE_TIMEOUT
            .saturating_sub(last_data.elapsed())
            .min(TOTAL_TIMEOUT.saturating_sub(started.elapsed()));
        if remaining.is_zero() {
            break;
        }
        let mut chunk = [0u8; 1024];
        let read = read_stdin(&mut chunk, remaining)?;
        if read > 0 {
            last_data = Instant::now();
            replies.extend_from_slice(&chunk[..read]);
            caps = parse_replies(&replies);
        }
    }

    // 不认识某条查询的终端可能把它当文本显示出来。
    stdout.write_all(b"\x1b[0m\x1b[2J\x1b[H")?;
    stdout.flush()?;
    Ok(caps)
}

/// 最多等 `timeout` 读一次 stdin；超时或被信号打断返回 0。
fn read_stdin(buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
    let mut fd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout_ms = timeout.as_millis().clamp(1, i32::MAX as u128) as i32;
    // SAFETY: `fd` 是单个有效的 pollfd。
    let ready = unsafe { libc::poll(&mut fd, 1, timeout_ms) };
    let read = if ready > 0 {
        // SAFETY: `buf` 在调用期间有效，长度与指针一致。
        unsafe { libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), buf.len()) }
    } else {
        ready as isize
    };
    if read < 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            return Ok(0);
        }
        return Err(err);
    }
    if ready > 0 && read == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(read as usize)
}

/// 从收到的字节里挑出应答；夹杂的按键、鼠标、焦点事件一律跳过。
fn parse_replies(bytes: &[u8]) -> TerminalCapabilities {
    let mut caps = TerminalCapabilities::default();
    let mut rest = bytes;
    while let Some(start) = rest.iter().position(|&b| b == 0x1b) {
        rest = &rest[start + 1..];
        match rest.first() {
            Some(b'[') => {
                let body = &rest[1..];
                let Some(end) = body.iter().position(|b| (0x40..=0x7e).contains(b)) else {
                    break;
                };
                match (body.first(), body[end]) {
                    (Some(b'?'), b'u') => caps.kitty_keyboard = true,
                    (Some(b'?'), b'c') => caps.complete = true,
                    _ => {}
                }
                rest = &body[end + 1..];
            }
            Some(b'P') => {
                let body = &rest[1..];
                let Some(end) = body.windows(2).position(|w| w == b"\x1b\\") else {
                    break;
                };
                let payload = String::from_utf8_lossy(&body[..end]);
                if let Some(name) = payload.strip_prefix(">|") {
                    caps.name = Some(name.to_string());
                } else if let Some((_, sgr)) = payload.split_once("$r") {
                    caps.true_color |= echoes_probe_color(sgr);
                }
                rest = &body[end + 2..];
            }
            _ => {}
        }
    }
    caps.true_color |= caps.name.as_deref().is_some_and(is_true_color_terminal);
    caps
}

/// 终端回报的 SGR 里是否原样带着探测色。分隔符 `;` 与 `:` 两种写法都有，后者可能多一个
/// 空的色彩空间字段。
fn echoes_probe_color(sgr: &str) -> bool {
    let fields: Vec<&str> = sgr
        .trim_end_matches('m')
        .split([';', ':'])
        .filter(|f| !f.is_empty())
        .collect();
    fields.contains(&"48") && fields.windows(3).any(|w| w == PROBE_RGB)
}

/// 按名字认定支持真彩色的终端。tmux 也算：外层终端不支持时由它自己降级。
fn is_true_color_terminal(name: &str) -> bool {
    const KNOWN: &[&str] = &[
        "ghostty", "kitty", "wezterm", "iterm2", "foot", "tmux", "rio",
    ];
    let name = name.to_ascii_lowercase();
    KNOWN.iter().any(|known| name.starts_with(known))
}

/// 选择键盘协议。
///
/// tmux 不支持 kitty 协议，只有 modifyOtherKeys；而它默认的 `xterm` 编码 crossterm 解析不了，
/// 硬开会让 `Ctrl+S` 这类键整个失灵，所以只在确认编码是 `csi-u` 时才开。
pub fn select_keyboard_protocol(caps: &TerminalCapabilities) -> KeyboardProtocol {
    keyboard_protocol_for(caps, tmux_extended_keys_format)
}

fn keyboard_protocol_for(
    caps: &TerminalCapabilities,
    tmux_format: impl FnOnce() -> Option<String>,
) -> KeyboardProtocol {
    if caps.kitty_keyboard {
        return KeyboardProtocol::Kitty;
    }
    if tmux_format().is_some_and(|format| format.trim() == "csi-u") {
        return KeyboardProtocol::ModifyOtherKeys;
    }
    KeyboardProtocol::Legacy
}

fn tmux_extended_keys_format() -> Option<String> {
    std::env::var_os("TMUX")?;
    let output = std::process::Command::new("tmux")
        .args(["show-options", "-sv", "extended-keys-format"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
#[path = "../../tests/unit/tui/probe.rs"]
mod tests;
