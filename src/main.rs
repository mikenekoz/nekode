use std::{
    env,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

mod logging;

use nekode::app::{EventResult, Workbench};
use nekode::core::env::flag;
use nekode::core::escape::ImageTransport;
use nekode::core::event::InputEvent;
use nekode::core::isolate::ends_program;
use nekode::core::wakeup::{wakeup_pipe, WakeupReceiver, WakeupSender};
use nekode::kernel::services::adapters::settings::adopt_old_files;
use nekode::kernel::services::adapters::{AppMessage, AsyncRuntime, GitRepo};
use nekode::tui::host::HostTerminal;
use nekode::tui::input::{read_keys_from_terminal, read_pending_input, wait_for_input};
use nekode::tui::input_source::{self, InputSource, Letters};
use nekode::tui::osc52::Osc52Env;
use nekode::tui::window::WindowStatus;
use nekode::tui::{self, terminal_guard::TerminationSignal};
use nekode::ui::backend::terminal::{RatatuiTerminal, TerminalFeatures};
use nekode::ui::core::color_support::{resolve_terminal_color_support, TerminalColors};

const USAGE: &str = "Usage: nekode [path]\n       nekode --review <commit>";
const REVIEW: &str = "--review";

const TICK_INTERVAL: Duration = Duration::from_millis(50);
/// 这么久没有动静，就隔久一点再看一次，省电。
const QUIET_AFTER: Duration = Duration::from_secs(5);
const QUIET_TICK_INTERVAL: Duration = Duration::from_millis(250);

/// 已经 `quiet` 这么久没有输入，屏幕也没变过。
fn tick_interval(quiet: Duration) -> Duration {
    match quiet < QUIET_AFTER {
        true => TICK_INTERVAL,
        false => QUIET_TICK_INTERVAL,
    }
}

#[derive(Debug)]
struct StartupPaths {
    root: PathBuf,
    open_file: Option<PathBuf>,
    /// 打开之后看哪次提交。
    commit: Option<String>,
}

fn main() -> io::Result<()> {
    // 文件名不一定是 UTF-8。
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    if let [flag, source] = &args[..] {
        if flag == input_source::FLAG {
            input_source::run_switch(&source.to_string_lossy());
            return Ok(());
        }
    }

    let logging_guard = logging::init();
    if cfg!(debug_assertions) {
        if let Some(guard) = &logging_guard {
            eprintln!("Log dir: {}", guard.log_dir().display());
        }
    }

    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}\n\nIf no path is provided, nekode opens the current directory.\nThe path can be a directory or a file. A file that does not exist yet is\ncreated when you save it.\n\nWith --review, it shows what a commit changed, next to all the code as it was\nthen. The commit can be a hash, a branch, a tag, or something like HEAD~2.");
        return Ok(());
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("nekode {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let (review, paths) = match &args[..] {
        [flag] if flag == REVIEW => {
            eprintln!("error: {REVIEW} needs a commit\n\n{USAGE}");
            std::process::exit(2);
        }
        [flag, name, rest @ ..] if flag == REVIEW => (Some(name.to_string_lossy()), rest),
        paths => (None, paths),
    };
    if paths.len() > usize::from(review.is_none()) {
        eprintln!("error: too many arguments\n\n{USAGE}");
        std::process::exit(2);
    }
    let path = paths.first().map(Path::new);
    let is_option = |path: &&Path| path.to_string_lossy().starts_with('-') && !path.exists();
    if let Some(option) = path.filter(is_option) {
        eprintln!("error: unknown option {}\n\n{USAGE}", option.display());
        std::process::exit(2);
    }

    let cwd = std::env::current_dir().unwrap_or_else(|e| {
        eprintln!("error: cannot determine current directory: {e}");
        std::process::exit(1);
    });

    // 写错了就直接说，不用等界面打开。
    let commit = review.map(|name| {
        commit_to_review(&cwd, &name).unwrap_or_else(|error| {
            eprintln!("error: {error}");
            std::process::exit(1);
        })
    });

    if !flag("NEKODE_DISABLE_SETTINGS") {
        if let Err(error) = adopt_old_files() {
            tracing::warn!(%error, "could not bring over the files of an older version");
        }
    }

    let mut startup = resolve_startup_paths(&cwd, path).unwrap_or_else(|e| {
        let path = path.unwrap_or(Path::new("."));
        eprintln!("error: cannot open {}: {e}", path.display());
        std::process::exit(1);
    });
    startup.commit = commit;

    if let Err(error) = read_keys_from_terminal() {
        eprintln!("error: no terminal to read keys from: {error}");
        std::process::exit(1);
    }

    tracing::info!(
        root = %startup.root.display(),
        open_file = ?startup.open_file,
        "starting"
    );

    let stderr_log = logging_guard.as_ref();
    let stderr_log = stderr_log.map(|guard| guard.log_dir().join("stderr.log"));
    let guard = tui::terminal_guard::TerminalGuard::new(stderr_log)
        .inspect_err(|e| tracing::error!(error = ?e, "terminal setup failed"))?;
    let restorer = guard.restorer();

    {
        let prev = std::panic::take_hook();
        let restorer = restorer.clone();
        let main = std::thread::current().id();
        let log_dir = logging_guard
            .as_ref()
            .map(|guard| guard.log_dir().to_owned());
        std::panic::set_hook(Box::new(move |info| {
            let ends_program = ends_program(main);
            if ends_program {
                let _ = restorer.restore();
            }
            prev(info);
            if let Some(dir) = log_dir.as_ref().filter(|_| ends_program) {
                eprintln!("Log dir: {}", dir.display());
            }
        }));
    }

    let (term_tx, term_rx) = mpsc::channel::<TerminationSignal>();
    let _ = tui::terminal_guard::install_termination_signals(restorer.clone(), term_tx);

    let mut host = HostTerminal::discover(!flag("NEKODE_DISABLE_TERM_PROBE"));
    let (capabilities, keyboard) = (&host.capabilities, host.keyboard);
    let images = image_transport(&host);
    tracing::info!(?capabilities, ?keyboard, ?images, "terminal capabilities");
    if let Err(e) = guard.enable_keyboard(keyboard) {
        tracing::warn!(error = ?e, "keyboard protocol setup failed");
    }

    let features = TerminalFeatures {
        styled_underline: capabilities.styled_underline,
        images,
        is_remote: Osc52Env::detect().is_ssh,
    };
    let mut terminal = RatatuiTerminal::new(io::stdout(), features)
        .inspect_err(|e| tracing::error!(error = ?e, "terminal init failed"))?;
    let mut window = WindowStatus::new(capabilities.native_progress);
    let result = run_app(&mut terminal, &mut host, &mut window, startup, &term_rx);
    drop(terminal);
    let _ = window.update(&mut io::stdout(), "", None);
    let _ = restorer
        .restore()
        .inspect_err(|e| tracing::error!(error = ?e, "terminal restore failed"));
    drop(guard);
    drop(host);
    if let Err(e) = result {
        tracing::error!(error = ?e, "application error");
        if let Some(guard) = &logging_guard {
            eprintln!("Log dir: {}", guard.log_dir().display());
        }
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
    Ok(())
}

fn image_transport(host: &HostTerminal) -> Option<ImageTransport> {
    host.images().filter(|_| !flag("NEKODE_DISABLE_IMAGES"))
}

/// 打开的工作区，以及换工作区时要沿用的东西。
struct Session {
    workbench: Workbench,
    messages: mpsc::Receiver<AppMessage>,
    /// 正在看历史提交时，原来的窗口等在后面。
    behind: Option<(Workbench, mpsc::Receiver<AppMessage>)>,
    colors: TerminalColors,
    wakeup: WakeupSender,
    input_source: InputSource,
    /// 终端窗口在不在最前面。
    is_in_front: bool,
    /// 上次有输入或者屏幕变了的时候。后台每隔两秒看一次 git，没有变化就不算。
    last_active: Instant,
}

impl Session {
    fn open(root: &Path, colors: TerminalColors, wakeup: WakeupSender) -> io::Result<Self> {
        let (tx, messages) = mpsc::channel();
        let mut workbench = Workbench::new(root, AsyncRuntime::new(tx, Some(wakeup.clone()))?)?;
        workbench.set_terminal_colors(colors);
        Ok(Self {
            workbench,
            messages,
            behind: None,
            colors,
            wakeup,
            input_source: InputSource::new(Osc52Env::detect().is_ssh),
            is_in_front: true,
            last_active: Instant::now(),
        })
    }

    fn restart(&mut self, root: &Path, host: &HostTerminal) -> io::Result<()> {
        self.refresh_colors(host);
        self.workbench.save_for_next_time();
        let restores_session = self.workbench.remembers_session();
        let next = Self::open(root, self.colors, self.wakeup.clone())?;
        // 换工作区时正按着命令，打字用的输入法还等着换回去。
        let input_source = std::mem::replace(self, next).input_source;
        self.input_source = input_source;
        if restores_session {
            self.workbench.restore_session();
        }
        tracing::info!("workspace restarted");
        Ok(())
    }

    /// 打开已经准备好的历史提交。
    fn view_commit(&mut self) -> io::Result<()> {
        let (tx, messages) = mpsc::channel();
        let runtime = AsyncRuntime::new(tx, Some(self.wakeup.clone()))?;
        let mut workbench = self.workbench.open_commit(runtime)?;
        workbench.set_terminal_colors(self.colors);
        let workbench = std::mem::replace(&mut self.workbench, workbench);
        let messages = std::mem::replace(&mut self.messages, messages);
        // 从一次提交换到另一次时，等在后面的还是原来那个。
        if !workbench.is_viewing_commit() {
            self.behind = Some((workbench, messages));
        }
        Ok(())
    }

    /// 看完历史提交，回到原来的窗口。
    fn leave_commit(&mut self) {
        let Some((workbench, messages)) = self.behind.take() else {
            return;
        };
        let window = std::mem::replace(&mut self.workbench, workbench);
        self.messages = messages;
        self.workbench.return_from(window);
        self.workbench.set_terminal_colors(self.colors);
    }

    /// 等在后面的窗口也要处理后台送来的东西，不然会越攒越多。
    fn tick_behind(&mut self) {
        if let Some((workbench, messages)) = &mut self.behind {
            for message in messages.try_iter() {
                workbench.handle_message(message);
            }
            workbench.tick();
        }
    }

    /// 终端可能换了主题，或随系统切换了深浅色。
    fn refresh_colors(&mut self, host: &HostTerminal) {
        if let Some(palette) = host.ask_palette() {
            self.colors.palette = palette;
        }
    }

    /// 按命令时用英文输入法，打字时、离开这个窗口时换回原来的。
    fn follow_letters(&mut self) {
        let takes_text = match self.is_in_front {
            true => self.workbench.takes_text(),
            false => Some(true),
        };
        self.input_source
            .update(takes_text.map(|takes_text| match takes_text {
                true => Letters::Text,
                false => Letters::Commands,
            }));
    }

    /// 处理积压的输入和后台消息。要求退出或重启时立刻返回，剩下的不再处理。
    fn process(&mut self, woken: bool, host: &mut HostTerminal) -> io::Result<EventResult> {
        let mut changed = false;
        loop {
            let events = read_pending_input()?;
            if events.is_empty() {
                break;
            }
            host.on_input();
            self.last_active = Instant::now();
            for event in &events {
                match event {
                    InputEvent::FocusGained => self.is_in_front = true,
                    InputEvent::FocusLost => self.is_in_front = false,
                    _ => {}
                }
                match self.workbench.handle_input(event) {
                    EventResult::Ignored => {}
                    EventResult::Consumed => changed = true,
                    leave => return Ok(leave),
                }
            }
        }

        if woken {
            changed |= self.workbench.poll_background();
        }
        if self.workbench.take_palette_refresh_request() {
            self.refresh_colors(host);
            self.workbench.set_terminal_colors(self.colors);
            changed = true;
        }
        while let Ok(message) = self.messages.try_recv() {
            self.workbench.handle_message(message);
            changed = true;
            if let Some(exit) = self.workbench.take_exit() {
                return Ok(exit);
            }
        }

        if let Some(exit) = self.workbench.take_exit() {
            return Ok(exit);
        }

        Ok(if changed {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        })
    }
}

fn run_app(
    terminal: &mut RatatuiTerminal,
    host: &mut HostTerminal,
    window: &mut WindowStatus,
    startup: StartupPaths,
    term_rx: &mpsc::Receiver<TerminationSignal>,
) -> io::Result<()> {
    let (wakeup_tx, wakeup_rx) = wakeup_pipe()?;
    let colors = TerminalColors {
        support: resolve_terminal_color_support(host.capabilities.true_color),
        palette: host.capabilities.palette,
    };
    let mut session = Session::open(&startup.root, colors, wakeup_tx)?;
    match startup.open_file {
        Some(path) => session.workbench.edit_file(path),
        None => session.workbench.restore_session(),
    }
    if let Some(commit) = startup.commit {
        session.workbench.review_commit(commit, None);
    }
    let result = run_session(&mut session, terminal, host, window, term_rx, &wakeup_rx);
    // 正常退出、收到信号、终端窗口被关掉，都会走到这里。
    session.workbench.save_for_next_time();
    if let Some((workbench, _)) = &mut session.behind {
        workbench.save_for_next_time();
    }
    result
}

fn run_session(
    session: &mut Session,
    terminal: &mut RatatuiTerminal,
    host: &mut HostTerminal,
    window: &mut WindowStatus,
    term_rx: &mpsc::Receiver<TerminationSignal>,
    wakeup_rx: &WakeupReceiver,
) -> io::Result<()> {
    let mut dirty = true;
    let mut last_tick = Instant::now();

    loop {
        if let Ok(signal) = term_rx.try_recv() {
            tracing::info!(?signal, "termination signal received");
            return Ok(());
        }

        if host.was_swapped() {
            terminal.set_images(image_transport(host));
            dirty = true;
        }
        if dirty {
            let workbench = &mut session.workbench;
            terminal.draw(|backend, area| workbench.render(backend, area))?;
            window.update(
                &mut io::stdout(),
                &workbench.window_title(),
                workbench.background_progress(),
            )?;
            dirty = workbench.flush_post_render_sync();
        }

        session.follow_letters();

        let interval = tick_interval(session.last_active.elapsed());
        let mut timeout = interval.saturating_sub(last_tick.elapsed());
        if let Some(at) = session.workbench.next_scroll_at() {
            timeout = timeout.min(at.saturating_duration_since(Instant::now()));
        }
        let woken = wait_for_input(timeout, wakeup_rx.raw_fd())?;
        if woken {
            wakeup_rx.drain();
        }

        let outcome = match session.process(woken, host) {
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                tracing::info!("terminal is gone");
                return Ok(());
            }
            outcome => outcome?,
        };
        match outcome {
            EventResult::Quit => return Ok(()),
            EventResult::Restart(root) => {
                session.restart(&root, host)?;
                dirty = true;
                last_tick = Instant::now();
            }
            EventResult::ViewCommit => {
                if let Err(error) = session.view_commit() {
                    session.workbench.give_up_commit(&error);
                }
                dirty = true;
            }
            EventResult::LeaveCommit => {
                session.leave_commit();
                dirty = true;
            }
            EventResult::Consumed => dirty = true,
            EventResult::Ignored => {}
        }
        dirty |= session.workbench.advance_scroll();

        if dirty {
            session.last_active = Instant::now();
        }
        if last_tick.elapsed() >= tick_interval(session.last_active.elapsed()) {
            last_tick = Instant::now();
            dirty |= session.workbench.tick();
            session.tick_behind();
            let elapsed_ms = last_tick.elapsed().as_millis() as u64;
            if elapsed_ms > 5 {
                tracing::debug!(elapsed_ms, "tick() slow");
            }
        }
    }
}

/// 参数是目录时直接作为工作区；是文件时用当前目录，文件不在里面就用它所在的目录。
fn resolve_startup_paths(cwd: &Path, arg: Option<impl AsRef<Path>>) -> io::Result<StartupPaths> {
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let path = arg.map_or_else(|| cwd.clone(), |arg| cwd.join(arg));
    let (path, is_dir) = match std::fs::metadata(&path) {
        Ok(found) => (path.canonicalize().unwrap_or(path), found.is_dir()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            (new_file_path(&path).ok_or(error)?, false)
        }
        Err(error) => return Err(error),
    };
    if is_dir {
        return Ok(StartupPaths {
            root: path,
            open_file: None,
            commit: None,
        });
    }

    let root = match path.parent() {
        Some(parent) if !path.starts_with(&cwd) => parent.to_path_buf(),
        _ => cwd,
    };
    Ok(StartupPaths {
        root,
        open_file: Some(path),
        commit: None,
    })
}

/// 要看的提交的哈希。先认出来，之后分支再往前走也还是它。
fn commit_to_review(cwd: &Path, name: &str) -> Result<String, String> {
    let repo = GitRepo::containing(cwd).ok_or("this folder is not in a git repository")?;
    let commit = repo.commit(name);
    commit
        .map(|commit| commit.hash)
        .ok_or_else(|| format!("no such commit: {name}"))
}

/// 还没有的文件，存盘时才建。放它的文件夹得已经在了。
fn new_file_path(path: &Path) -> Option<PathBuf> {
    let is_folder = path.to_string_lossy().ends_with(std::path::is_separator);
    let name = path.file_name().filter(|_| !is_folder)?;
    Some(path.parent()?.canonicalize().ok()?.join(name))
}

#[cfg(test)]
#[path = "../tests/unit/cli_startup_paths.rs"]
mod tests;
