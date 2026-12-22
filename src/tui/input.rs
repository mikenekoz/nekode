//! 从终端读输入：等待、取出积压的事件、合并滚轮。

use super::crossterm::into_input_event;
use crate::core::event::{InputEvent, MouseEvent, MouseEventKind};
use std::io;
use std::os::unix::io::RawFd;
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

/// 标准输入接着管道时，写的一头关了不等于终端没了：按键是从 `/dev/tty` 读的。
fn is_pipe(fd: RawFd) -> bool {
    // SAFETY: `stat` 全零是有效的值，`fstat` 只往里写。
    unsafe {
        let mut stat: libc::stat = std::mem::zeroed();
        libc::fstat(fd, &mut stat) == 0 && stat.st_mode & libc::S_IFMT == libc::S_IFIFO
    }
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
    ready > 0 && stdin.revents & libc::POLLHUP != 0 && !is_pipe(libc::STDIN_FILENO)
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
