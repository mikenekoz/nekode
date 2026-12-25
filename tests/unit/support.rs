//! 单元测试共用的辅助。

use crate::core::color::TerminalPalette;
use crate::ui::core::terminal_theme::theme_for_terminal;
use crate::ui::core::theme::Theme;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// 改环境变量用。环境变量整个进程共用，所以持有期间别的同类测试都等着；离开作用域时恢复原值。
pub(crate) struct TestEnv {
    saved: Vec<(&'static str, Option<OsString>)>,
    _lock: MutexGuard<'static, ()>,
}

impl TestEnv {
    pub(crate) fn lock() -> Self {
        Self {
            saved: Vec::new(),
            _lock: ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner()),
        }
    }

    pub(crate) fn set(&mut self, name: &'static str, value: impl AsRef<OsStr>) {
        self.save(name);
        std::env::set_var(name, value);
    }

    pub(crate) fn remove(&mut self, name: &'static str) {
        self.save(name);
        std::env::remove_var(name);
    }

    fn save(&mut self, name: &'static str) {
        self.saved.push((name, std::env::var_os(name)));
    }
}

impl Drop for TestEnv {
    fn drop(&mut self) {
        // 同一个变量可能改过几次，倒着恢复才能回到最初的值。
        while let Some((name, value)) = self.saved.pop() {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

/// 写一个可执行脚本，目录不存在就建好。
pub(crate) fn write_executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}

/// 临时目录里的 git 仓库。持有期间不许别的测试改环境变量，否则找不到 git。
pub(crate) struct TestRepo {
    pub(crate) root: std::path::PathBuf,
    _dir: tempfile::TempDir,
    _env: TestEnv,
}

impl TestRepo {
    /// 建好仓库，写入 `files`，提交一次。
    pub(crate) fn with_files(files: &[(&str, &str)]) -> Self {
        let env = TestEnv::lock();
        let dir = tempfile::tempdir().unwrap();
        let repo = Self {
            root: dir.path().canonicalize().unwrap(),
            _dir: dir,
            _env: env,
        };
        repo.git(&["init", "-q"]);
        for (name, text) in files {
            repo.write(name, text);
        }
        repo.commit_all();
        repo
    }

    /// 部分克隆一份，文件内容都还没下载。返回它的根目录。
    pub(crate) fn partial_clone(&self) -> std::path::PathBuf {
        self.git(&["config", "uploadpack.allowFilter", "true"]);
        self.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
        let clone = self.root.join(".git/partial");
        let from = format!("file://{}", self.root.display());
        let to = clone.to_str().unwrap();
        self.git(&["clone", "-q", "--filter=blob:none", "-n", &from, to]);
        clone
    }

    /// 缓存放在仓库的 `.git` 里，不碰用户自己的，用完一起删掉。返回放在哪里。
    pub(crate) fn use_own_cache(&mut self) -> std::path::PathBuf {
        let home = self.root.join(".git/home");
        std::fs::create_dir_all(&home).unwrap();
        self._env.set("HOME", &home);
        self._env.set("XDG_CACHE_HOME", home.join(".cache"));
        crate::kernel::services::adapters::settings::app_cache_dir().unwrap()
    }

    pub(crate) fn write(&self, name: &str, text: &str) {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub(crate) fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(name)).unwrap()
    }

    pub(crate) fn commit_all(&self) {
        self.git(&["add", "."]);
        self.git(&["commit", "-qm", "test", "--allow-empty"]);
    }

    /// git 说了什么，去掉末尾的换行。
    pub(crate) fn ask_git(&self, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout)
            .unwrap()
            .trim_end()
            .to_string()
    }

    pub(crate) fn git(&self, args: &[&str]) {
        let output = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    }
}

/// 知道背景颜色时的主题。默认主题的底色都是终端自己的，看不出有没有画上去。
pub(crate) fn dark_theme() -> Theme {
    theme_for_terminal(&TerminalPalette {
        foreground: Some((0xd0, 0xd0, 0xd0)),
        background: Some((0x20, 0x20, 0x20)),
        ansi: Default::default(),
    })
}
