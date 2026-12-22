//! 启动时向终端查询能力。
//!
//! 环境变量在 SSH 下基本不可靠（服务器默认不接收 `COLORTERM` / `TERM_PROGRAM`），所以直接问
//! 终端。必须在事件循环启动之前做完：crossterm 不认识这些应答，会把它们当成按键输入。
//!
//! 所有查询一次发出，以 DA1 收尾。终端按顺序应答，且几乎都会回 DA1，因此收到 DA1 就说明
//! 前面不会再有别的应答，不支持的查询也不必等超时。

use super::terminal_guard::KeyboardProtocol;
use super::tmux::TmuxStatus;
use crate::core::color::{Rgb, TerminalPalette};
use crate::core::escape::{tmux_passthrough, ImageTransport};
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
pub(super) fn probe_terminal(tmux: Option<&TmuxStatus>) -> TerminalCapabilities {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return TerminalCapabilities::default();
    }
    // tmux 会把这种序列当成窗格标题，不能对它问。
    let in_tmux = std::env::var_os("TMUX").is_some();
    let image_query = if in_tmux { "" } else { IMAGE_QUERY };
    let queries = format!(
        "{FEATURE_QUERIES}{image_query}{}{DA1_QUERY}",
        palette_queries()
    );
    query_terminal(&queries, |caps| caps.complete)
        .and_then(|mut caps| {
            // 不认识某条查询的终端可能把它当文本显示出来。
            let mut stdout = io::stdout();
            stdout.write_all(b"\x1b[0m\x1b[2J\x1b[H")?;
            stdout.flush()?;
            fill_missing_ansi(&mut caps.palette, tmux)?;
            Ok(caps)
        })
        .unwrap_or_else(|err| {
            tracing::warn!(error = ?err, "terminal probe failed");
            TerminalCapabilities::default()
        })
}

/// 重新问一次配色（终端可能已换主题或随系统切换深浅色）。
pub(super) fn probe_palette(
    tmux: Option<&TmuxStatus>,
    keyboard: KeyboardProtocol,
) -> Option<TerminalPalette> {
    let ask = || {
        let queries = format!("{}{DA1_QUERY}", palette_queries());
        let mut palette = query_terminal(&queries, |caps| caps.complete)?.palette;
        fill_missing_ansi(&mut palette, tmux)?;
        io::Result::Ok(palette)
    };
    if tmux.is_none() {
        return ask().ok().filter(|palette| palette.background.is_some());
    }
    // 增强按键开着时，tmux 会把外面终端的回答也当成组合键，重新编码后再送进来。
    write_now(keyboard.disable_sequence()).ok()?;
    let palette = ask();
    write_now(keyboard.enable_sequence()).ok()?;
    palette.ok().filter(|palette| palette.background.is_some())
}

/// 3.4 以前的 tmux 不回答 16 个调色板颜色，要越过它直接问外面的终端。
fn fill_missing_ansi(palette: &mut TerminalPalette, tmux: Option<&TmuxStatus>) -> io::Result<()> {
    let is_missing = palette.ansi.iter().all(Option::is_none);
    if is_missing && tmux.is_some_and(can_ask_outer_terminal) {
        // 收尾用的 DA1 会被 tmux 截下，所以等到 16 个都答完为止。
        let queries = tmux_passthrough(&ansi_queries());
        let has_all = |caps: &TerminalCapabilities| caps.palette.ansi.iter().all(Option::is_some);
        palette.ansi = query_terminal(&queries, has_all)?.palette.ansi;
    }
    Ok(())
}

/// 只问确定会回答的终端，否则要白等到超时。
fn can_ask_outer_terminal(tmux: &TmuxStatus) -> bool {
    let name = &tmux.outer_name;
    tmux.lets_through() && is_modern_terminal(name) && !name.starts_with("tmux")
}

fn write_now(sequence: &str) -> io::Result<()> {
    let mut stdout = io::stdout();
    stdout.write_all(sequence.as_bytes())?;
    stdout.flush()
}

/// 前景（OSC 10）、背景（OSC 11）与 16 个调色板颜色。
fn palette_queries() -> String {
    format!("\x1b]10;?\x1b\\\x1b]11;?\x1b\\{}", ansi_queries())
}

/// 16 个调色板颜色（OSC 4）。逐个问：有的终端只认一条序列里的第一个编号。
fn ansi_queries() -> String {
    let queries = (0..16).map(|index| format!("\x1b]4;{index};?\x1b\\"));
    queries.collect()
}

/// 发出查询，收到 `is_done` 满意为止；终端一直不答就到超时为止。
fn query_terminal(
    queries: &str,
    is_done: impl Fn(&TerminalCapabilities) -> bool,
) -> io::Result<TerminalCapabilities> {
    write_now(queries)?;

    let started = Instant::now();
    let mut last_data = started;
    let mut replies = Vec::new();
    let mut caps = TerminalCapabilities::default();
    while !is_done(&caps) {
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
/// tmux 不支持 kitty 协议，只有 modifyOtherKeys；它送来的编码 crossterm 解析不了时，硬开会让
/// `Ctrl+S` 这类键整个失灵，所以只在确认编码是 csi-u 时才开。
pub(super) fn select_keyboard_protocol(
    caps: &TerminalCapabilities,
    tmux: Option<&TmuxStatus>,
) -> KeyboardProtocol {
    if caps.kitty_keyboard {
        KeyboardProtocol::Kitty
    } else if tmux.is_some_and(TmuxStatus::sends_csi_u) {
        KeyboardProtocol::ModifyOtherKeys
    } else {
        KeyboardProtocol::Legacy
    }
}

/// 能不能显示图片，以及怎么把图片送过去。
///
/// 只认会用占位符显示图片的终端：别的终端支持图形协议，也只能把图画在固定位置，滚动和浮层
/// 都会错乱。
pub(super) fn select_image_transport(
    caps: &TerminalCapabilities,
    tmux: Option<&TmuxStatus>,
) -> Option<ImageTransport> {
    let has_placeholders = |name: &str| {
        let name = name.to_ascii_lowercase();
        name.starts_with("ghostty") || name.starts_with("kitty")
    };
    let name = caps.name.as_deref()?;
    if has_placeholders(name) {
        return caps.kitty_images.then_some(ImageTransport::Direct);
    }
    let tmux = tmux.filter(|_| name.starts_with("tmux"))?;
    let gets_through = tmux.lets_through() && has_placeholders(&tmux.outer_name);
    gets_through.then_some(ImageTransport::TmuxPassthrough)
}

#[cfg(test)]
#[path = "../../tests/unit/tui/probe.rs"]
mod tests;
