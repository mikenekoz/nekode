use super::*;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct MockOps {
    calls: Mutex<Vec<&'static str>>,
}

impl TerminalOps for MockOps {
    fn setup(&self) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("setup");
        Ok(())
    }

    fn restore(&self) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("restore");
        Ok(())
    }

    fn enable_keyboard(&self, _protocol: KeyboardProtocol) -> std::io::Result<()> {
        self.calls.lock().unwrap().push("keyboard");
        Ok(())
    }
}

#[test]
fn terminal_guard_restores_on_drop() {
    let ops = Arc::new(MockOps::default());
    {
        let _guard = TerminalGuard::with_ops(ops.clone()).unwrap();
    }

    assert_eq!(&*ops.calls.lock().unwrap(), &["setup", "restore"]);
}

#[test]
fn terminal_restorer_is_idempotent() {
    let ops = Arc::new(MockOps::default());
    let guard = TerminalGuard::with_ops(ops.clone()).unwrap();
    let restorer = guard.restorer();

    restorer.restore().unwrap();
    restorer.restore().unwrap();
    drop(guard);

    assert_eq!(&*ops.calls.lock().unwrap(), &["setup", "restore"]);
}

/// 写出去的内容和退出原始模式的先后。
#[derive(Clone, Default)]
struct Steps(Arc<Mutex<Vec<String>>>);

impl std::io::Write for Steps {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let text = String::from_utf8_lossy(bytes).into_owned();
        self.0.lock().unwrap().push(text);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_mouse_is_quiet_before_the_shell_can_read_again() {
    let steps = Steps::default();
    let leave_raw_mode = || {
        steps.0.lock().unwrap().push("cooked".to_string());
        Ok(())
    };
    give_back(&mut steps.clone(), KeyboardProtocol::Legacy, leave_raw_mode).unwrap();
    let steps = steps.0.lock().unwrap().concat();
    for sequence in ["\x1b[?1000l", "\x1b[?1004l", "\x1b[?1049l"] {
        assert!(steps.contains(sequence), "{steps:?}");
    }
    assert!(steps.ends_with("cooked"), "{steps:?}");
}

#[test]
fn raw_mode_ends_even_if_the_terminal_is_gone() {
    struct Gone;
    impl std::io::Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut left = false;
    let leave_raw_mode = || {
        left = true;
        Ok(())
    };
    assert!(give_back(&mut Gone, KeyboardProtocol::Legacy, leave_raw_mode).is_err());
    assert!(left);
}
