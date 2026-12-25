//! 部分克隆的仓库里，历史上的文件内容要用时才下载。git 自己会缺一个下一个，每个都要连一次
//! 服务器，几万个文件得几个小时；这里先找出缺哪些，一次下完。

use super::{git, git_command, GitRepo};
use std::ffi::{OsStr, OsString};
use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// 在后台运行的 git 命令，几个线程可以一起用，随时可以全部叫停。
#[derive(Debug, Default)]
pub struct Job {
    is_stopped: AtomicBool,
    running: Mutex<Vec<Child>>,
}

impl Job {
    /// 不等它结束就返回。
    pub fn stop(&self) {
        let running = self.running();
        self.is_stopped.store(true, Ordering::Relaxed);
        for child in running.iter() {
            // 好好说一声，它会带着下载的进程一起退出，不留下半个文件。
            // SAFETY: 还没有 `wait` 过，进程号不会是别人的。
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
        }
    }

    fn running(&self) -> MutexGuard<'_, Vec<Child>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 运行到结束。`input` 从标准输入给它，它说的每一行交给 `hear`。
    pub(super) fn run(
        &self,
        command: &mut Command,
        input: &[u8],
        mut hear: impl FnMut(&str),
    ) -> io::Result<()> {
        let stopped = || io::Error::new(io::ErrorKind::Interrupted, "stopped");
        let (id, stdin, stderr) = {
            let mut running = self.running();
            if self.is_stopped.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            let command = command.stdin(Stdio::piped()).stdout(Stdio::null());
            let mut child = command.stderr(Stdio::piped()).spawn()?;
            let started = (child.id(), child.stdin.take(), child.stderr.take());
            running.push(child);
            started
        };
        if let Some(mut stdin) = stdin {
            // 它提前退出时写不进去，原因在它说的话里。
            let _ = stdin.write_all(input);
        }
        let mut failure = None;
        let mut line = Vec::new();
        // 进度是写在同一行上的，用回车隔开。
        let said = stderr.into_iter().map(BufReader::new);
        for byte in said.flat_map(Read::bytes) {
            match byte? {
                b'\r' | b'\n' => {
                    let said = String::from_utf8_lossy(&line).into_owned();
                    hear(&said);
                    if said.starts_with("fatal:") || said.starts_with("error:") {
                        failure.get_or_insert(said);
                    }
                    line.clear();
                }
                byte => line.push(byte),
            }
        }
        let child = {
            let mut running = self.running();
            let at = running.iter().position(|child| child.id() == id);
            at.map(|at| running.swap_remove(at))
        };
        let status = child.map(|mut child| child.wait()).transpose()?;
        if self.is_stopped.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        match status.is_some_and(|status| status.success()) {
            true => Ok(()),
            false => Err(io::Error::other(
                failure.unwrap_or_else(|| "git failed".to_string()),
            )),
        }
    }
}

impl GitRepo {
    /// 把 `trees` 里还没下载的文件内容一次下完；给了 `paths` 就只要这些文件的。
    /// 平常的仓库什么都不缺，马上返回。`hear` 收到的是下载了百分之几。
    pub(super) fn download(
        &self,
        job: &Job,
        trees: &[&str],
        paths: &[&Path],
        mut hear: impl FnMut(Option<u8>),
    ) -> io::Result<()> {
        let Some(remote) = self.lazy_remote() else {
            return Ok(());
        };
        let missing = self.missing(trees, paths);
        if missing.is_empty() {
            return Ok(());
        }
        hear(None);
        let mut command = git_command(&self.root);
        command
            // 只要这些内容，别的事一概不做。
            .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
            .args(["-c", "fetch.writeCommitGraph=false"])
            .args(["-c", "fetch.negotiationAlgorithm=noop"])
            .args(["fetch", &remote, "--no-tags", "--no-write-fetch-head"])
            .args(["--recurse-submodules=no", "--filter=blob:none"])
            .args(["--progress", "--stdin"]);
        job.run(&mut command, missing.as_bytes(), |line| {
            if let Some(percent) = percent_received(line) {
                hear(Some(percent));
            }
        })
    }

    /// 缺的内容到哪里去下载；不是部分克隆就没有。
    fn lazy_remote(&self) -> Option<String> {
        let args = ["config", "--type=bool", "--get-regexp"];
        let args = args.into_iter().chain([r"^remote\..*\.promisor$"]);
        let output = String::from_utf8(git(&self.root, args)?).ok()?;
        let mut names = output.lines().filter_map(|line| {
            let name = line.strip_suffix(" true")?;
            name.strip_prefix("remote.")?.strip_suffix(".promisor")
        });
        names.next().map(str::to_string)
    }

    /// 还没下载的内容，一行一个。
    fn missing(&self, trees: &[&str], paths: &[&Path]) -> String {
        let args = ["--literal-pathspecs", "rev-list", "--objects", "--no-walk"];
        let mut args: Vec<OsString> = args.map(OsString::from).into();
        args.push("--missing=print".into());
        // 写提交的话，限定了路径时会漏掉没改过这些文件的那次，所以要写成树。
        args.extend(trees.iter().map(|tree| format!("{tree}^{{tree}}").into()));
        args.push("--".into());
        args.extend(paths.iter().map(|path| path.as_os_str().to_os_string()));
        let output = git::<&OsStr>(&self.root, args.iter().map(OsString::as_os_str));
        let output = output.unwrap_or_default();
        let output = String::from_utf8_lossy(&output);
        let missing = output.lines().filter_map(|line| line.strip_prefix('?'));
        missing.map(|id| format!("{id}\n")).collect()
    }
}

/// `Receiving objects:  45% (8239/18310), 4.20 MiB` 说的是百分之几。
fn percent_received(line: &str) -> Option<u8> {
    let rest = line.strip_prefix("Receiving objects:")?;
    rest.split_once('%')?.0.trim().parse().ok()
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/git/download.rs"]
mod tests;
