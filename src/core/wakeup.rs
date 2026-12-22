//! Self-pipe wakeup mechanism for event-driven main loop.
//!
//! Provides a `WakeupSender` (Clone, write end) and `WakeupReceiver` (read end)
//! backed by an OS pipe. The sender writes a single byte to wake up a thread
//! blocked in `libc::poll()`.

use std::io;
use std::os::unix::io::RawFd;
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// Write end of the wakeup pipe. Cloneable — hand out copies to any thread
/// that needs to wake the main loop. The underlying fd is reference-counted
/// and only closed when the last clone is dropped.
#[derive(Clone, Debug)]
pub struct WakeupSender {
    fd: Arc<OwnedFd>,
}

/// Read end of the wakeup pipe. Exposes `raw_fd()` for use with `libc::poll()`
/// and `drain()` to consume all pending wakeup bytes.
pub struct WakeupReceiver {
    fd: OwnedFd,
}

/// RAII wrapper for a raw fd that closes on drop.
#[derive(Debug)]
struct OwnedFd(RawFd);

impl Drop for OwnedFd {
    fn drop(&mut self) {
        // SAFETY: fd is a valid pipe end created by pipe().
        unsafe {
            libc::close(self.0);
        }
    }
}

/// 往主循环送东西的通道，送到就叫醒它。
#[derive(Debug)]
pub struct WakingSender<T> {
    sender: Sender<T>,
    wakeup: Option<WakeupSender>,
}

impl<T> WakingSender<T> {
    pub fn new(sender: Sender<T>, wakeup: Option<WakeupSender>) -> Self {
        Self { sender, wakeup }
    }

    /// 对方已经不要了就什么也不做。
    pub fn send(&self, item: T) {
        if self.sender.send(item).is_ok() {
            if let Some(wakeup) = &self.wakeup {
                wakeup.wake();
            }
        }
    }

    pub fn wakeup(&self) -> Option<WakeupSender> {
        self.wakeup.clone()
    }
}

impl<T> Clone for WakingSender<T> {
    fn clone(&self) -> Self {
        Self::new(self.sender.clone(), self.wakeup.clone())
    }
}

/// Create a wakeup pipe pair.
///
/// Both ends are non-blocking: `drain()` never waits for more, and `wake()`
/// never waits for room.
pub fn wakeup_pipe() -> io::Result<(WakeupSender, WakeupReceiver)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: fds is a valid 2-element array.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let [read_end, write_end] = fds.map(OwnedFd);
    for fd in [&read_end, &write_end] {
        // SAFETY: fd is a valid fd just created by pipe().
        let result = unsafe {
            let flags = libc::fcntl(fd.0, libc::F_GETFL);
            libc::fcntl(fd.0, libc::F_SETFL, flags | libc::O_NONBLOCK)
        };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    let sender = WakeupSender {
        fd: Arc::new(write_end),
    };
    Ok((sender, WakeupReceiver { fd: read_end }))
}

impl WakeupSender {
    /// Write a single byte to wake the polling thread.
    /// Errors (EAGAIN, BrokenPipe) are silently ignored — the wakeup is
    /// best-effort and the pipe may already be full or the receiver dropped.
    pub fn wake(&self) {
        // SAFETY: fd is a valid pipe write end; buf is a valid 1-byte slice.
        unsafe {
            libc::write(self.fd.0, [1u8].as_ptr().cast(), 1);
        }
    }
}

impl WakeupReceiver {
    /// Return the raw fd for use with `libc::poll()`.
    pub fn raw_fd(&self) -> RawFd {
        self.fd.0
    }

    /// Drain all pending bytes from the pipe (non-blocking).
    pub fn drain(&self) {
        let mut buf = [0u8; 64];
        loop {
            // SAFETY: fd is a valid non-blocking pipe read end; buf is valid.
            let n = unsafe { libc::read(self.fd.0, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }
}
