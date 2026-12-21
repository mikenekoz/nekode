//! 单元测试共用的辅助。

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
#[cfg(unix)]
pub(crate) fn write_executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}
