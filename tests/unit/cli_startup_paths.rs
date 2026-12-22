use super::{resolve_startup_paths, tick_interval};
use std::path::PathBuf;
use std::time::Duration;
use tempfile::{tempdir, TempDir};

/// 当前目录，里面有 `workspace/a.txt`。
fn workspace() -> (TempDir, PathBuf) {
    let dir = tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    std::fs::create_dir(cwd.join("workspace")).unwrap();
    std::fs::write(cwd.join("workspace/a.txt"), "hello\n").unwrap();
    (dir, cwd)
}

#[test]
fn directories_become_the_workspace_root() {
    let (_dir, cwd) = workspace();
    let absolute = cwd.join("workspace");
    for (arg, root) in [
        (None::<&str>, &cwd),
        (Some("workspace"), &absolute),
        (absolute.to_str(), &absolute),
    ] {
        let startup = resolve_startup_paths(&cwd, arg).unwrap();
        assert_eq!((&startup.root, startup.open_file), (root, None), "{arg:?}");
    }
}

#[test]
fn a_file_opens_in_the_current_directory_when_it_is_inside() {
    let (_dir, cwd) = workspace();
    let file = cwd.join("workspace/a.txt");

    let startup = resolve_startup_paths(&cwd, Some("workspace/a.txt")).unwrap();
    assert_eq!((startup.root, startup.open_file), (cwd, Some(file)));
}

#[test]
fn a_file_elsewhere_opens_in_its_own_directory() {
    let (_dir, cwd) = workspace();
    let (_other, elsewhere) = workspace();
    let file = elsewhere.join("workspace/a.txt");

    let startup = resolve_startup_paths(&cwd, file.to_str()).unwrap();
    assert_eq!(startup.root, elsewhere.join("workspace"));
    assert_eq!(startup.open_file, Some(file));
}

#[test]
fn a_file_that_does_not_exist_yet_can_be_opened() {
    let (_dir, cwd) = workspace();
    let (_other, elsewhere) = workspace();
    let outside = elsewhere.join("workspace/new.txt");
    for (arg, root, file) in [
        ("new.txt", &cwd, cwd.join("new.txt")),
        ("workspace/new.txt", &cwd, cwd.join("workspace/new.txt")),
        (
            outside.to_str().unwrap(),
            &elsewhere.join("workspace"),
            outside.clone(),
        ),
    ] {
        let startup = resolve_startup_paths(&cwd, Some(arg)).unwrap();
        assert_eq!(
            (&startup.root, startup.open_file),
            (root, Some(file)),
            "{arg}"
        );
    }
}

#[test]
fn a_missing_folder_is_an_error() {
    let (_dir, cwd) = workspace();
    for arg in ["nope/new.txt", "nope/"] {
        let err = resolve_startup_paths(&cwd, Some(arg)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{arg}");
    }
}

/// macOS 的文件系统不收这样的名字。
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_utf8_can_be_opened() {
    use std::os::unix::ffi::OsStrExt;
    let (_dir, cwd) = workspace();
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
    std::fs::write(cwd.join(name), "hello\n").unwrap();
    let startup = resolve_startup_paths(&cwd, Some(name)).unwrap();
    assert_eq!(startup.open_file, Some(cwd.join(name)));
}

#[test]
fn nothing_going_on_means_fewer_wakeups() {
    let after = |millis| tick_interval(Duration::from_millis(millis)).as_millis();
    // 跳到定义的高亮留 1.1 秒，要按时去掉。
    assert_eq!([after(0), after(1200)], [50, 50]);
    assert_eq!([after(5_000), after(60_000)], [250, 250]);
}
