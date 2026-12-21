//! 启动时向终端查询能力。
//!
//! 环境变量在 SSH 下基本不可靠（服务器默认不接收 `COLORTERM` / `TERM_PROGRAM`），所以直接问
//! 终端。必须在事件循环启动之前做完：crossterm 不认识这些应答，会把它们当成按键输入。
//!
//! 所有查询一次发出，以 DA1 收尾。终端按顺序应答，且几乎都会回 DA1，因此收到 DA1 就说明
//! 前面不会再有别的应答，不支持的查询也不必等超时。

use super::terminal_guard::KeyboardProtocol;
use crate::core::color::{Rgb, TerminalPalette};
use crate::core::escape::ImageTransport;
use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

/// 用来探测真彩色的前景无关颜色：设成背景色再读回来，读得到原值才算支持。
const PROBE_RGB: [&str; 3] = ["17", "34", "51"];

/// 依次为：kitty 键盘协议、终端名与版本、真彩色（设色 → 读回 → 复位）。
const FEATURE_QUERIES: &str = "\x1b[?u\x1b[>0q\x1b[48;2;17;34;51m\x1bP$qm\x1b\\\x1b[0m";
/// 用 kitty 图形协议传一个像素，只问行不行，不显示。
const IMAGE_QUERY: &str = "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";
const DA1_QUERY: &str = "\x1b[c";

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
    /// 认识波浪线和带颜色的下划线。
    pub styled_underline: bool,
    /// 能在窗口上显示原生进度条（OSC 9;4）。
    pub native_progress: bool,
    /// 接受 kitty 图形协议的图片。
    pub kitty_images: bool,
    pub palette: TerminalPalette,
    /// 是否等到了 DA1；为假说明应答不完整。
    pub complete: bool,
}

/// 查询当前终端。要求已进入 raw mode；stdin/stdout 不是终端时返回默认值。
pub fn probe_terminal() -> TerminalCapabilities {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return TerminalCapabilities::default();
    }
    // tmux 会把这种序列当成窗格标题，不能对它问。
    let in_tmux = std::env::var_os("TMUX").is_some();
    let image_query = if in_tmux { "" } else { IMAGE_QUERY };
    query_terminal(&format!(
        "{FEATURE_QUERIES}{image_query}{}{DA1_QUERY}",
        palette_queries()
    ))
    .and_then(|caps| {
        // 不认识某条查询的终端可能把它当文本显示出来。
        let mut stdout = io::stdout();
        stdout.write_all(b"\x1b[0m\x1b[2J\x1b[H")?;
        stdout.flush()?;
        Ok(caps)
    })
    .unwrap_or_else(|err| {
        tracing::warn!(error = ?err, "terminal probe failed");
        TerminalCapabilities::default()
    })
}

/// 重新问一次配色（终端可能已换主题或随系统切换深浅色）。只该对启动时答过的终端调用，
/// 否则会白等超时；等待期间收到的按键会被丢弃。
pub fn probe_palette() -> Option<TerminalPalette> {
    let caps = query_terminal(&format!("{}{DA1_QUERY}", palette_queries())).ok()?;
    caps.palette.background.is_some().then_some(caps.palette)
}

/// 前景（OSC 10）、背景（OSC 11）与 16 个调色板颜色（OSC 4）。调色板逐个问：有的终端只认
/// 一条序列里的第一个编号。
fn palette_queries() -> String {
    let mut queries = String::from("\x1b]10;?\x1b\\\x1b]11;?\x1b\\");
    for index in 0..16 {
        queries.push_str(&format!("\x1b]4;{index};?\x1b\\"));
    }
    queries
}

fn query_terminal(queries: &str) -> io::Result<TerminalCapabilities> {
    let mut stdout = io::stdout();
    stdout.write_all(queries.as_bytes())?;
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
            Some(b'_') => {
                let body = &rest[1..];
                let Some(end) = body.windows(2).position(|w| w == b"\x1b\\") else {
                    break;
                };
                caps.kitty_images |= body[..end].starts_with(b"G") && body[..end].ends_with(b";OK");
                rest = &body[end + 2..];
            }
            Some(b']') => {
                let body = &rest[1..];
                // 以 BEL 或 ST 结尾，看终端习惯。
                let Some(end) = body.iter().position(|b| matches!(b, 0x07 | 0x1b)) else {
                    break;
                };
                let payload = String::from_utf8_lossy(&body[..end]);
                read_color_reply(&payload, &mut caps.palette);
                rest = &body[end..];
            }
            _ => {}
        }
    }
    if let Some(name) = caps.name.as_deref() {
        caps.native_progress = shows_native_progress(name);
        if is_modern_terminal(name) {
            caps.true_color = true;
            caps.styled_underline = true;
        }
    }
    caps
}

/// 读取 `10;颜色`、`11;颜色` 或 `4;编号;颜色` 形式的应答，其余忽略。
fn read_color_reply(payload: &str, palette: &mut TerminalPalette) {
    let fields: Vec<&str> = payload.split(';').collect();
    match fields.as_slice() {
        ["10", color] => palette.foreground = parse_x11_color(color),
        ["11", color] => palette.background = parse_x11_color(color),
        ["4", index, color] => {
            let slot = index
                .parse()
                .ok()
                .and_then(|i: usize| palette.ansi.get_mut(i));
            if let Some(slot) = slot {
                *slot = parse_x11_color(color);
            }
        }
        _ => {}
    }
}

/// 解析 `rgb:RRRR/GGGG/BBBB`；每个分量 1 到 4 位十六进制，按各自位数归一到 8 位。
fn parse_x11_color(value: &str) -> Option<Rgb> {
    let (_, channels) = value.split_once(':')?;
    let mut channels = channels.split('/').map(|hex| {
        let max = match hex.len() {
            len @ 1..=4 => (1u32 << (4 * len)) - 1,
            _ => return None,
        };
        let value = u32::from_str_radix(hex, 16).ok()?;
        Some(((value * 255 + max / 2) / max) as u8)
    });
    Some((channels.next()??, channels.next()??, channels.next()??))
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

/// Ghostty 从 1.2 起支持；更早的版本会把进度当成桌面通知弹出来。
fn shows_native_progress(name: &str) -> bool {
    let Some(version) = name.strip_prefix("ghostty ") else {
        return false;
    };
    let mut parts = version
        .split(['.', '-'])
        .map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= (1u32, 2u32)
}

/// 按名字认定支持真彩色和各式下划线的终端。tmux 也算：外层终端不支持时由它自己降级。
fn is_modern_terminal(name: &str) -> bool {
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

/// 能不能显示图片，以及怎么把图片送过去。
///
/// 只认会用占位符显示图片的终端：别的终端支持图形协议，也只能把图画在固定位置，滚动和浮层
/// 都会错乱。
pub fn select_image_transport(caps: &TerminalCapabilities) -> Option<ImageTransport> {
    image_transport_for(caps, tmux_outer_terminal)
}

fn image_transport_for(
    caps: &TerminalCapabilities,
    tmux_outer: impl FnOnce() -> Option<String>,
) -> Option<ImageTransport> {
    let has_placeholders = |name: &str| {
        let name = name.to_ascii_lowercase();
        name.starts_with("ghostty") || name.starts_with("kitty")
    };
    let name = caps.name.as_deref()?;
    if has_placeholders(name) {
        return caps.kitty_images.then_some(ImageTransport::Direct);
    }
    if !name.starts_with("tmux") {
        return None;
    }
    let outer = tmux_outer()?;
    let (passthrough, outer_name) = outer.trim().split_once(' ')?;
    let gets_through = matches!(passthrough, "on" | "all") && has_placeholders(outer_name);
    gets_through.then_some(ImageTransport::TmuxPassthrough)
}

/// `allow-passthrough` 的取值，和 tmux 外面那个终端自报的名字。
fn tmux_outer_terminal() -> Option<String> {
    ask_tmux(&[
        "display-message",
        "-p",
        "#{allow-passthrough} #{client_termtype}",
    ])
}

fn tmux_extended_keys_format() -> Option<String> {
    ask_tmux(&["show-options", "-sv", "extended-keys-format"])
}

fn ask_tmux(args: &[&str]) -> Option<String> {
    std::env::var_os("TMUX")?;
    let output = std::process::Command::new("tmux")
        .args(args)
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
