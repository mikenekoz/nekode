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
        runtime.write_file(0, path.clone(), Revision::default(), rope, None);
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
        pane: 0,
        path,
        cause: crate::kernel::editor::ReloadCause::ExternalSync,
        request_id: 1,
    });
    let message = rx.recv_timeout(std::time::Duration::from_secs(10));
    assert!(matches!(message, Ok(AppMessage::ReloadFailed { .. })));
}
