use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::stderr::DivertedStderr;
use std::path::PathBuf;

pub trait TerminalOps: Send + Sync + 'static {
    fn setup(&self) -> io::Result<()>;
    fn restore(&self) -> io::Result<()>;
    fn enable_keyboard(&self, protocol: KeyboardProtocol) -> io::Result<()>;
}

/// 按键上报方式。传统编码分不清 `Ctrl+Shift+F` 与 `Ctrl+F`，另两种可以。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyboardProtocol {
    #[default]
    Legacy,
    /// kitty 键盘协议，只开第 1 级（消歧义）：普通文字与输入法照旧，也不上报按键松开。
    Kitty,
    /// xterm modifyOtherKeys，tmux 只认这种。
    ModifyOtherKeys,
}

impl KeyboardProtocol {
    pub(super) fn enable_sequence(self) -> &'static str {
        match self {
            Self::Legacy => "",
            Self::Kitty => "\x1b[>1u",
            Self::ModifyOtherKeys => "\x1b[>4;2m",
        }
    }

    pub(super) fn disable_sequence(self) -> &'static str {
        match self {
            Self::Legacy => "",
            Self::Kitty => "\x1b[<1u",
            Self::ModifyOtherKeys => "\x1b[>4;0m",
        }
    }
}

/// 保存、恢复窗口标题。先清空再恢复：不支持恢复的终端至少不会留着编辑器的标题。
const SAVE_TITLE: &str = "\x1b[22;2t";
const RESTORE_TITLE: &str = "\x1b]2;\x1b\\\x1b[23;2t";

#[derive(Debug, Default)]
pub struct CrosstermTerminalOps {
    keyboard: Mutex<KeyboardProtocol>,
    /// 占着屏幕期间 stderr 写到哪个文件，没有就丢掉。
    stderr_log: Option<PathBuf>,
    stderr: Mutex<Option<DivertedStderr>>,
}

impl CrosstermTerminalOps {
    fn new(stderr_log: Option<PathBuf>) -> Self {
        Self {
            stderr_log,
            ..Self::default()
        }
    }

    fn swap_keyboard(&self, protocol: KeyboardProtocol) -> KeyboardProtocol {
        let mut current = self.keyboard.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::replace(&mut current, protocol)
    }
}

/// 把终端恢复成原来的样子，哪一步失败了都接着做后面的，返回第一个错误。
///
/// 先让终端不再报告鼠标，再退出原始模式（`leave_raw_mode`）：反过来的话，这中间送到的
/// 报告会显示在命令行上，还会被当成用户打的字。
fn give_back(
    out: &mut impl Write,
    keyboard: KeyboardProtocol,
    leave_raw_mode: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    use crossterm::{
        cursor,
        event::{DisableBracketedPaste, DisableFocusChange, DisableMouseCapture},
        execute,
        style::Print,
        terminal::{EndSynchronizedUpdate, LeaveAlternateScreen},
    };

    let written = execute!(
        out,
        EndSynchronizedUpdate,
        DisableMouseCapture,
        DisableFocusChange,
        // 键盘协议的状态按屏幕保存，必须在离开备用屏幕之前撤销。
        Print(keyboard.disable_sequence()),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Print(RESTORE_TITLE),
        cursor::SetCursorStyle::DefaultUserShape
    );
    let left = leave_raw_mode();
    written.and(left)
}

/// 还没读的输入也丢掉，那是退出之前的鼠标报告。
fn leave_raw_mode() -> io::Result<()> {
    // SAFETY: 只传标准输入的描述符；它不是终端时出错返回，没有别的影响。
    unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
    crossterm::terminal::disable_raw_mode()
}

impl TerminalOps for CrosstermTerminalOps {
    fn setup(&self) -> io::Result<()> {
        use crossterm::{
            cursor,
            event::{EnableBracketedPaste, EnableFocusChange, EnableMouseCapture},
            execute,
            style::Print,
            terminal::{enable_raw_mode, EnterAlternateScreen},
        };

        enable_raw_mode()?;
        execute!(
            io::stdout(),
            Print(SAVE_TITLE),
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            EnableFocusChange,
            cursor::SetCursorStyle::BlinkingBar
        )?;
        let diverted = DivertedStderr::to(self.stderr_log.as_deref());
        let diverted =
            diverted.inspect_err(|error| tracing::warn!(?error, "stderr stays on the terminal"));
        *self.stderr.lock().unwrap_or_else(|e| e.into_inner()) = diverted.ok();
        Ok(())
    }

    fn restore(&self) -> io::Result<()> {
        let keyboard = self.swap_keyboard(KeyboardProtocol::Legacy);
        let restored = give_back(&mut io::stdout(), keyboard, leave_raw_mode);
        self.stderr.lock().unwrap_or_else(|e| e.into_inner()).take();
        restored
    }

    fn enable_keyboard(&self, protocol: KeyboardProtocol) -> io::Result<()> {
        self.swap_keyboard(protocol);
        let mut stdout = io::stdout();
        stdout.write_all(protocol.enable_sequence().as_bytes())?;
        stdout.flush()
    }
}

#[derive(Clone)]
pub struct TerminalRestorer {
    restored: Arc<AtomicBool>,
    ops: Arc<dyn TerminalOps>,
}

impl TerminalRestorer {
    pub fn restore(&self) -> io::Result<()> {
        if self.restored.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.ops.restore()
    }
}

pub struct TerminalGuard {
    restorer: TerminalRestorer,
}

impl TerminalGuard {
    /// `stderr_log`：占着屏幕期间，写到 stderr 的内容改记在哪个文件里。
    pub fn new(stderr_log: Option<PathBuf>) -> io::Result<Self> {
        Self::with_ops(Arc::new(CrosstermTerminalOps::new(stderr_log)))
    }

    pub fn with_ops(ops: Arc<dyn TerminalOps>) -> io::Result<Self> {
        ops.setup()?;
        Ok(Self {
            restorer: TerminalRestorer {
                restored: Arc::new(AtomicBool::new(false)),
                ops,
            },
        })
    }

    pub fn enable_keyboard(&self, protocol: KeyboardProtocol) -> io::Result<()> {
        self.restorer.ops.enable_keyboard(protocol)
    }

    pub fn restorer(&self) -> TerminalRestorer {
        self.restorer.clone()
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = self.restorer.restore();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminationSignal {
    SigInt,
    SigTerm,
    /// 终端窗口被关掉了。
    SigHup,
}

impl TerminationSignal {
    pub fn exit_code(self) -> i32 {
        match self {
            TerminationSignal::SigInt => 130,
            TerminationSignal::SigTerm => 143,
            TerminationSignal::SigHup => 129,
        }
    }
}

pub fn install_termination_signals(
    restorer: TerminalRestorer,
    tx: std::sync::mpsc::Sender<TerminationSignal>,
) -> io::Result<std::thread::JoinHandle<()>> {
    use signal_hook::consts::signal::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;
    use std::time::Duration;

    let mut signals = Signals::new([SIGHUP, SIGINT, SIGTERM])?;
    Ok(std::thread::spawn(move || {
        for sig in signals.forever() {
            let signal = match sig {
                SIGINT => TerminationSignal::SigInt,
                SIGTERM => TerminationSignal::SigTerm,
                SIGHUP => TerminationSignal::SigHup,
                _ => continue,
            };

            let _ = tx.send(signal);

            // Grace period: if the main loop is wedged, restore + hard-exit.
            std::thread::sleep(Duration::from_secs(2));
            let _ = restorer.restore();
            std::process::exit(signal.exit_code());
        }
    }))
}

#[cfg(test)]
#[path = "../../tests/unit/tui/terminal_guard.rs"]
mod tests;
