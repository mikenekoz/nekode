use super::*;
use tempfile::tempdir;

fn workspace(dir: &Path, name: &str, files: &[&str]) -> PathBuf {
    let root = dir.join(name);
    std::fs::create_dir_all(&root).unwrap();
    for file in files {
        std::fs::write(root.join(file), "").unwrap();
    }
    root
}

fn listed(recent: &RecentFiles) -> Vec<String> {
    recent
        .existing()
        .map(|file| file.display().to_string())
        .collect()
}

#[test]
fn most_recent_first_without_duplicates_and_survives_restart() {
    let dir = tempdir().unwrap();
    let storage = Some(dir.path().join("cache/recent_files.json"));
    let root = workspace(dir.path(), "a", &["one.rs", "two.rs"]);

    let mut recent = RecentFiles::load(root.clone(), storage.clone());
    recent.record(&root.join("one.rs"));
    recent.record(&root.join("two.rs"));
    recent.record(&root.join("one.rs"));
    assert_eq!(listed(&recent), ["one.rs", "two.rs"]);

    let reloaded = RecentFiles::load(root, storage);
    assert_eq!(listed(&reloaded), ["one.rs", "two.rs"]);
}

#[test]
fn workspaces_do_not_overwrite_each_other() {
    let dir = tempdir().unwrap();
    let storage = Some(dir.path().join("recent_files.json"));
    let a = workspace(dir.path(), "a", &["a.rs"]);
    let b = workspace(dir.path(), "b", &["b.rs"]);

    // 两个进程都已启动，之后各自写入。
    let mut recent_a = RecentFiles::load(a.clone(), storage.clone());
    let mut recent_b = RecentFiles::load(b.clone(), storage.clone());
    recent_a.record(&a.join("a.rs"));
    recent_b.record(&b.join("b.rs"));

    assert_eq!(listed(&RecentFiles::load(a, storage.clone())), ["a.rs"]);
    assert_eq!(listed(&RecentFiles::load(b, storage)), ["b.rs"]);
}

#[test]
fn deleted_and_outside_files_are_not_listed() {
    let dir = tempdir().unwrap();
    let root = workspace(dir.path(), "a", &["one.rs", "two.rs"]);
    let mut recent = RecentFiles::load(root.clone(), None);
    recent.record(&root.join("one.rs"));
    recent.record(&root.join("two.rs"));
    recent.record(&dir.path().join("outside.rs"));
    std::fs::remove_file(root.join("two.rs")).unwrap();
    assert_eq!(listed(&recent), ["one.rs"]);
}

#[test]
fn corrupt_storage_is_treated_as_empty() {
    let dir = tempdir().unwrap();
    let storage = dir.path().join("recent_files.json");
    std::fs::write(&storage, "{not json").unwrap();
    let root = workspace(dir.path(), "a", &["one.rs"]);
    let mut recent = RecentFiles::load(root.clone(), Some(storage.clone()));
    assert!(listed(&recent).is_empty());
    recent.record(&root.join("one.rs"));
    assert_eq!(listed(&RecentFiles::load(root, Some(storage))), ["one.rs"]);
}
