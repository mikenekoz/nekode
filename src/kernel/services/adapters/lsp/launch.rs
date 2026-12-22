//! 去哪里找语言服务器，用什么参数启动。

use crate::kernel::services::ports::{LspClientKey, LspServerKind};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LaunchPlan {
    /// 没找到时为空。
    pub command: Option<PathBuf>,
    pub args: &'static [&'static str],
    pub install_hint: &'static str,
}

/// 先看工程自带的，再看 `PATH` 和各语言惯用的安装位置。
pub(super) fn launch_plan(workspace_root: &Path, key: &LspClientKey) -> LaunchPlan {
    let root = key.root.as_path();
    let (command, args, install_hint): (_, &[&str], _) = match key.server {
        LspServerKind::RustAnalyzer => (
            find_in_path("rust-analyzer")
                .or_else(|| cargo_bin("rust-analyzer"))
                .or_else(|| rustup_which(root, "rust-analyzer")),
            &[],
            "install rust-analyzer (e.g. `rustup component add rust-analyzer`)",
        ),
        LspServerKind::Gopls => (
            find_in_path("gopls").or_else(|| go_bin("gopls")),
            &[],
            "install gopls (e.g. `go install golang.org/x/tools/gopls@latest`)",
        ),
        LspServerKind::Pyright => (
            node_modules_bin(workspace_root, root, "pyright-langserver")
                .or_else(|| venv_bin(workspace_root, root, "pyright-langserver"))
                .or_else(|| find_in_path("pyright-langserver")),
            &["--stdio"],
            "install pyright-langserver (e.g. `npm i -g pyright` or `pip install pyright`)",
        ),
        LspServerKind::TypeScriptLanguageServer => (
            node_modules_bin(workspace_root, root, "typescript-language-server")
                .or_else(|| find_in_path("typescript-language-server")),
            &["--stdio"],
            "install typescript-language-server (e.g. `npm i -g typescript-language-server typescript`)",
        ),
        LspServerKind::Clangd => (
            find_in_path("clangd"),
            &["--fallback-style=WebKit"],
            "install clangd (usually from llvm/clang toolchain packages)",
        ),
        LspServerKind::Jdtls => (
            find_in_path("jdtls"),
            &[],
            "install jdtls (Eclipse JDT Language Server) and ensure `jdtls` is in PATH",
        ),
    };
    LaunchPlan {
        command,
        args,
        install_hint,
    }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    executable_in(&env_dirs("PATH"), name)
}

/// `cargo install` 的位置。
fn cargo_bin(name: &str) -> Option<PathBuf> {
    let home = env_dir("CARGO_HOME").or_else(|| Some(env_dir("HOME")?.join(".cargo")))?;
    executable_in(&[home.join("bin")], name)
}

/// `go install` 的位置。
fn go_bin(name: &str) -> Option<PathBuf> {
    let mut dirs = Vec::from_iter(env_dir("GOBIN"));
    dirs.extend(env_dirs("GOPATH").iter().map(|dir| dir.join("bin")));
    dirs.extend(env_dir("HOME").map(|home| home.join("go/bin")));
    executable_in(&dirs, name)
}

fn rustup_which(root: &Path, name: &str) -> Option<PathBuf> {
    let output = std::process::Command::new("rustup")
        .args(["which", name])
        .current_dir(root)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let path = PathBuf::from(stdout.lines().next()?.trim());
    is_executable(&path).then_some(path)
}

fn node_modules_bin(workspace_root: &Path, root: &Path, name: &str) -> Option<PathBuf> {
    let dirs = dirs_up_to(workspace_root, root).map(|dir| dir.join("node_modules/.bin"));
    executable_in(&dirs.collect::<Vec<_>>(), name)
}

/// Python 虚拟环境里的命令。
fn venv_bin(workspace_root: &Path, root: &Path, name: &str) -> Option<PathBuf> {
    let bin = if cfg!(windows) { "Scripts" } else { "bin" };
    let dirs = dirs_up_to(workspace_root, root)
        .flat_map(|dir| [".venv", "venv", ".env"].map(|venv| dir.join(venv).join(bin)));
    executable_in(&dirs.collect::<Vec<_>>(), name)
}

/// 从 `root` 往上直到工作区根目录；`root` 不在工作区里时一个都没有。
fn dirs_up_to<'a>(workspace_root: &'a Path, root: &'a Path) -> impl Iterator<Item = &'a Path> {
    root.ancestors()
        .take_while(move |dir| dir.starts_with(workspace_root))
}

fn env_dir(name: &str) -> Option<PathBuf> {
    let dir = std::env::var_os(name).filter(|dir| !dir.is_empty())?;
    Some(PathBuf::from(dir))
}

fn env_dirs(name: &str) -> Vec<PathBuf> {
    let paths = std::env::var_os(name).unwrap_or_default();
    std::env::split_paths(&paths)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect()
}

fn executable_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    let suffixes: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    dirs.iter()
        .flat_map(|dir| {
            suffixes
                .iter()
                .map(move |suffix| dir.join(format!("{name}{suffix}")))
        })
        .find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}
