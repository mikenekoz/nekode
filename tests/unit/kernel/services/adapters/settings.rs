use super::*;

#[test]
fn files_from_before_the_rename_are_copied_once() {
    let cache = tempfile::tempdir().unwrap();
    let old = cache.path().join(OLD_SETTINGS_DIR);
    let new = cache.path().join(SETTINGS_DIR);
    copy_old_files(cache.path()).unwrap();
    assert!(!new.exists(), "没有旧文件夹时什么都不做");

    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join(SETTINGS_FILE), "old").unwrap();
    std::fs::write(old.join("plugins.json"), "someone else's").unwrap();
    copy_old_files(cache.path()).unwrap();
    let read = |dir: &Path| std::fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap();
    assert_eq!(read(&new), "old");
    assert_eq!(read(&old), "old");
    assert!(!new.join("plugins.json").exists());

    std::fs::write(new.join(SETTINGS_FILE), "new").unwrap();
    copy_old_files(cache.path()).unwrap();
    assert_eq!(read(&new), "new", "已经搬过就不再覆盖");
}
