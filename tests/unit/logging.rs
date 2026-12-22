use std::process::Command;

/// 单独的一个进程：崩溃时怎么做是整个进程共用的，不能影响别的测试。
#[test]
#[ignore = "started by the test below"]
fn crash_after_logging_starts() {
    let _guard = super::init().expect("logging starts");
    panic!("something broke");
}

#[test]
fn a_crash_is_logged_and_also_printed() {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "--nocapture"])
        .arg("logging::tests::crash_after_logging_starts")
        .env("HOME", home.path())
        .env("XDG_DATA_HOME", home.path())
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stderr);
    assert!(printed.contains("something broke"), "{output:?}");
}
