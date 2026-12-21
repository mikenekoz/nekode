//! 终端窗口的标题与进度条。

use std::io::{self, Write};

/// 后台任务的进度；没有百分比的只表示“正在忙”。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Busy,
    Percent(u8),
}

/// 记住终端上现在显示的内容，只在变化时写出。
#[derive(Debug, Default)]
pub struct WindowStatus {
    title: String,
    progress: Option<Progress>,
    /// 不认识进度序列的终端会把它当成桌面通知弹出来，必须确认支持才写。
    native_progress: bool,
}

impl WindowStatus {
    pub fn new(native_progress: bool) -> Self {
        Self {
            native_progress,
            ..Self::default()
        }
    }

    pub fn update(
        &mut self,
        out: &mut impl Write,
        title: &str,
        progress: Option<Progress>,
    ) -> io::Result<()> {
        // 文件名里可能有控制字符，原样写出会提前结束序列。
        let title: String = title.chars().filter(|ch| !ch.is_control()).collect();
        if title != self.title {
            write!(out, "\x1b]2;{title}\x1b\\")?;
            self.title = title;
        }
        if self.native_progress && progress != self.progress {
            match progress {
                Some(Progress::Busy) => write!(out, "\x1b]9;4;3\x1b\\")?,
                Some(Progress::Percent(percent)) => {
                    write!(out, "\x1b]9;4;1;{}\x1b\\", percent.min(100))?
                }
                None => write!(out, "\x1b]9;4;0\x1b\\")?,
            }
            self.progress = progress;
        }
        out.flush()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tui/window.rs"]
mod tests;
