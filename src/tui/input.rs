//! 从终端读输入：等待、取出积压的事件、合并滚轮。

use super::crossterm::into_input_event;
use crate::core::event::{InputEvent, MouseEvent, MouseEventKind};
use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::io::{self, IsTerminal};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::Path;
use std::time::Duration;

/// 等到有输入、被唤醒或超时为止；返回是不是被唤醒的。
pub fn wait_for_input(timeout: Duration, wakeup_fd: RawFd) -> io::Result<bool> {
    let mut fds = [libc::STDIN_FILENO, wakeup_fd].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // 往上取整：不足一毫秒时取零会变成空转。
    let timeout_ms = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
    // SAFETY: `fds` 是长度为 2 的有效数组。
    if unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) } < 0 {
        let err = io::Error::last_os_error();
        return match err.kind() {
            io::ErrorKind::Interrupted => Ok(false),
            _ => Err(err),
        };
    }

    let ready = fds[1].revents;
    if ready & (libc::POLLNVAL | libc::POLLERR | libc::POLLHUP) != 0 {
        return Err(io::Error::other(format!(
            "wakeup pipe is broken (revents {ready:#x})"
        )));
    }
    Ok(ready & libc::POLLIN != 0)
}

/// 标准输入不是终端时（`xargs nekode`、`nekode < 文件`），换成屏幕所在的终端，按键从那里读。
pub fn read_keys_from_terminal() -> io::Result<()> {
    if io::stdin().is_terminal() {
        return Ok(());
    }
    // macOS 上没法等 `/dev/tty` 的输入，先找终端自己的名字。
    let screen = [libc::STDOUT_FILENO, libc::STDERR_FILENO];
    let terminal = match screen.into_iter().find_map(open_terminal_of) {
        Some(terminal) => terminal,
        None => open_terminal(Path::new("/dev/tty"))?,
    };
    // SAFETY: 两个都是打开着的文件描述符。
    match unsafe { libc::dup2(terminal.as_raw_fd(), libc::STDIN_FILENO) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// `fd` 接着终端时，再打开一次那个终端。
fn open_terminal_of(fd: RawFd) -> Option<File> {
    let mut name = [0u8; 256];
    // SAFETY: 给的长度就是 `name` 的长度。
    let error = unsafe { libc::ttyname_r(fd, name.as_mut_ptr().cast(), name.len()) };
    let name = CStr::from_bytes_until_nul(&name).ok()?;
    let name = Path::new(OsStr::from_bytes(name.to_bytes()));
    (error == 0).then(|| open_terminal(name).ok())?
}

fn open_terminal(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true).write(true);
    options.custom_flags(libc::O_NOCTTY).open(path)
}

/// 终端窗口已经被关掉。
fn is_terminal_gone() -> bool {
    let mut stdin = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `stdin` 是一个有效的 `pollfd`。
    let ready = unsafe { libc::poll(&mut stdin, 1, 0) };
    ready > 0 && stdin.revents & libc::POLLHUP != 0
}

/// 取出已经到了的全部输入，不等待。
/// 终端没了就返回 `UnexpectedEof`：再去读的话，crossterm 会一直空转。
pub fn read_pending_input() -> io::Result<Vec<InputEvent>> {
    let mut events = Vec::new();
    loop {
        if is_terminal_gone() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if !crossterm::event::poll(Duration::ZERO)? {
            return Ok(coalesce_scrolls(events));
        }
        events.push(into_input_event(crossterm::event::read()?));
    }
}

/// 触控板一次会送来一长串滚轮事件。相邻、修饰键相同的上下滚动先互相抵消，只留净滚动量。
fn coalesce_scrolls(events: Vec<InputEvent>) -> Vec<InputEvent> {
    let mut out = Vec::with_capacity(events.len());
    let mut pending: Option<(MouseEvent, i32)> = None;
    for event in events {
        let scroll = match &event {
            InputEvent::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => Some((*mouse, -1)),
                MouseEventKind::ScrollDown => Some((*mouse, 1)),
                _ => None,
            },
            _ => None,
        };
        let Some((mouse, step)) = scroll else {
            flush_scroll(&mut out, pending.take());
            out.push(event);
            continue;
        };
        let net = match pending {
            Some((last, net)) if last.modifiers == mouse.modifiers => net,
            _ => {
                flush_scroll(&mut out, pending.take());
                0
            }
        };
        pending = Some((mouse, net + step));
    }
    flush_scroll(&mut out, pending);
    out
}

fn flush_scroll(out: &mut Vec<InputEvent>, pending: Option<(MouseEvent, i32)>) {
    let Some((mouse, net)) = pending else { return };
    let kind = if net > 0 {
        MouseEventKind::ScrollDown
    } else {
        MouseEventKind::ScrollUp
    };
    for _ in 0..net.unsigned_abs() {
        out.push(InputEvent::Mouse(MouseEvent { kind, ..mouse }));
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tui/input.rs"]
mod tests;
