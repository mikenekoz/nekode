use super::*;

#[test]
fn the_last_save_wins_even_when_quitting_right_after() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    let (tx, rx) = channel();
    let runtime = AsyncRuntime::new(tx, None).unwrap();
    // 先写的大，后写的小：同时写的话，先写的会后写完。
    for text in ["big\n".repeat(500_000), "small".to_string()] {
        let rope = Rope::from_str(&text);
        runtime.write_file(path.clone(), Revision::default(), rope, Expected::Anything);
    }
    drop(runtime);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "small");
    let saved = rx
        .iter()
        .filter(|message| matches!(message, AppMessage::FileSaved { success, .. } if *success));
    assert_eq!(saved.count(), 2);
}

#[test]
fn a_file_that_cannot_be_read_again_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, [0xff, 0xfe]).unwrap();
    let (tx, rx) = channel();
    let runtime = AsyncRuntime::new(tx, None).unwrap();
    runtime.reload_file(ReloadRequest {
        path,
        cause: crate::kernel::editor::ReloadCause::ExternalSync,
        request_id: 1,
    });
    let message = rx.recv_timeout(std::time::Duration::from_secs(10));
    assert!(matches!(message, Ok(AppMessage::ReloadFailed { .. })));
}

fn write(runtime: &AsyncRuntime, path: &Path, text: &str, expected: Expected) {
    let rope = Rope::from_str(text);
    runtime.write_file(path.to_path_buf(), Revision::default(), rope, expected);
}

/// 等 `count` 次存盘有结果，看各写进去了没有。
fn written(messages: &Receiver<AppMessage>, count: usize) -> Vec<bool> {
    let results = messages.iter().filter_map(|message| match message {
        AppMessage::FileSaved { success, .. } => Some(success),
        AppMessage::SaveRefused { .. } => Some(false),
        _ => None,
    });
    results.take(count).collect()
}

#[test]
fn saving_twice_quickly_does_not_overwrite_another_programs_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    let read = || std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "old").unwrap();
    let seen = SeenVersion::now(&path);
    let (tx, rx) = channel();
    let runtime = AsyncRuntime::new(tx, None).unwrap();

    // 没有别的程序动过，两次都写得进去。
    write(&runtime, &path, "mine", Expected::Seen(seen.clone()));
    write(&runtime, &path, "mine again", Expected::LastWrite);
    assert_eq!(written(&rx, 2), [true, true]);
    assert_eq!(read(), "mine again");

    // 在两次之间改了。
    std::fs::write(&path, "from another program").unwrap();
    write(&runtime, &path, "mine", Expected::LastWrite);
    assert_eq!(written(&rx, 1), [false]);

    // 在第一次之前就改了，后面排着的都不写。
    write(&runtime, &path, "mine", Expected::Seen(seen));
    write(&runtime, &path, "mine", Expected::LastWrite);
    write(&runtime, &path, "mine", Expected::LastWrite);
    assert_eq!(written(&rx, 3), [false; 3]);
    assert_eq!(read(), "from another program");

    // 用户答应了覆盖，之后又照常核对。
    write(&runtime, &path, "mine", Expected::Anything);
    write(&runtime, &path, "mine again", Expected::LastWrite);
    assert_eq!(written(&rx, 2), [true, true]);
    assert_eq!(read(), "mine again");
}
