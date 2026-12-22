use super::*;
use tempfile::{tempdir, TempDir};

/// 缓存文件夹，和还没建的新设置文件。
fn old_home() -> (TempDir, PathBuf, PathBuf) {
    let home = tempdir().unwrap();
    let (cache, settings) = (
        home.path().join("cache"),
        home.path().join("config/nekode/setting.json"),
    );
    std::fs::create_dir(&cache).unwrap();
    (home, cache, settings)
}

fn write(cache: &Path, dir: &str, name: &str, content: &str) -> PathBuf {
    let file = cache.join(dir).join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, content).unwrap();
    file
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn settings_move_out_of_the_cache_folder_once() {
    let (_home, cache, settings) = old_home();
    adopt_old_settings(&cache, &settings).unwrap();
    assert!(!settings.exists(), "没有旧设置时什么都不做");

    let old = write(&cache, CACHE_DIR, SETTINGS_FILE, "old");
    write(&cache, OLD_CACHE_DIR, SETTINGS_FILE, "older");
    adopt_old_settings(&cache, &settings).unwrap();
    assert_eq!(read(&settings), "old");
    assert!(!old.exists());

    write(&cache, CACHE_DIR, SETTINGS_FILE, "from an older version");
    adopt_old_settings(&cache, &settings).unwrap();
    assert_eq!(read(&settings), "old", "已经有新的就不覆盖");
}

#[test]
fn files_from_before_the_rename_are_copied_once() {
    let (_home, cache, settings) = old_home();
    let old_settings = write(&cache, OLD_CACHE_DIR, SETTINGS_FILE, "old");
    let old_recent = write(&cache, OLD_CACHE_DIR, RECENT_FILES_FILE, "old");
    write(&cache, OLD_CACHE_DIR, "plugins.json", "someone else's");

    adopt_old_settings(&cache, &settings).unwrap();
    copy_old_cache(&cache).unwrap();
    let new = cache.join(CACHE_DIR);
    assert_eq!(read(&settings), "old");
    assert_eq!(read(&new.join(RECENT_FILES_FILE)), "old");
    assert_eq!(
        (read(&old_settings), read(&old_recent)),
        ("old".into(), "old".into())
    );
    assert!(!new.join(SETTINGS_FILE).exists());
    assert!(!new.join("plugins.json").exists());

    std::fs::write(new.join(RECENT_FILES_FILE), "new").unwrap();
    copy_old_cache(&cache).unwrap();
    assert_eq!(
        read(&new.join(RECENT_FILES_FILE)),
        "new",
        "已经抄过就不再覆盖"
    );
}
