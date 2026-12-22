//! 编辑器占着屏幕时，别的库写到 stderr 的字会弄花画面，先转到文件里。

use std::io;
use std::path::Path;

/// 丢弃时换回原来的 stderr。
#[derive(Debug)]
pub struct DivertedStderr {
    #[cfg(unix)]
    original: std::os::fd::OwnedFd,
}

#[cfg(unix)]
impl DivertedStderr {
    pub fn to(log: Option<&Path>) -> io::Result<Self> {
        use std::os::fd::AsFd;
        let mut options = std::fs::OpenOptions::new();
        let file = match log {
            Some(log) => options.create(true).append(true).open(log)?,
            None => options.write(true).open("/dev/null")?,
        };
        let original = io::stderr().as_fd().try_clone_to_owned()?;
        point_stderr_to(file.as_fd())?;
        Ok(Self { original })
    }
}

#[cfg(unix)]
impl Drop for DivertedStderr {
    fn drop(&mut self) {
        use std::os::fd::AsFd;
        let _ = point_stderr_to(self.original.as_fd());
    }
}

#[cfg(unix)]
fn point_stderr_to(target: std::os::fd::BorrowedFd<'_>) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: 两个描述符都开着，dup2 只改变 stderr 指向哪里。
    match unsafe { libc::dup2(target.as_raw_fd(), libc::STDERR_FILENO) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(not(unix))]
impl DivertedStderr {
    pub fn to(_log: Option<&Path>) -> io::Result<Self> {
        Ok(Self {})
    }
}
