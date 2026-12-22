use super::*;
use crate::test_support::TestEnv;

fn run(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
}

#[test]
fn changed_files_are_compared_with_the_last_commit() {
    // 别的测试会临时改掉 PATH，那时找不到 git。
    let _env = TestEnv::lock();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    assert_eq!(GitRepo::containing(&root), None);
    let write = |name: &str, text: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    run(&root, &["init", "-q"]);
    write("same.txt", "same");
    write("sub/edited 1.txt", "old\n");
    write("gone.txt", "gone");
    write("before.txt", "a long enough line to be recognised\n");
    write("bin.dat", "a\0b");

    // 还没有提交过：全是新的，也没有旧内容。
    let repo = GitRepo::containing(&root.join("sub")).unwrap();
    assert_eq!(repo.root, root);
    assert!(repo
        .changed_files()
        .iter()
        .all(|f| f.change == FileChange::Added));
    assert_eq!(repo.committed_text(&root.join("same.txt")), None);

    let unborn = repo.head_stamp();
    run(&root, &["add", "."]);
    run(&root, &["commit", "-qm", "one"]);
    assert_ne!(repo.head_stamp(), unborn);
    assert_eq!(repo.changed_files(), []);

    write("sub/edited 1.txt", "new\n");
    write("sub/new.txt", "");
    write("staged.txt", "staged");
    std::fs::remove_file(root.join("gone.txt")).unwrap();
    run(&root, &["mv", "before.txt", "after.txt"]);
    run(&root, &["add", "staged.txt"]);
    let files = repo.changed_files();
    let files = files.iter().map(|file| {
        let name = |path: &Path| {
            path.strip_prefix(&root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string()
        };
        let old = file.old_path.as_deref().map(name);
        (name(&file.path), file.change, old)
    });
    let some = |name: &str| Some(name.to_string());
    assert_eq!(
        files.collect::<Vec<_>>(),
        [
            ("after.txt".into(), FileChange::Renamed, some("before.txt")),
            ("gone.txt".into(), FileChange::Deleted, some("gone.txt")),
            ("staged.txt".into(), FileChange::Added, None),
            (
                "sub/edited 1.txt".into(),
                FileChange::Modified,
                some("sub/edited 1.txt")
            ),
            ("sub/new.txt".into(), FileChange::Added, None),
        ]
    );

    let old = |name: &str| repo.committed_text(&root.join(name));
    assert_eq!(old("sub/edited 1.txt").as_deref(), Some("old\n"));
    assert_eq!(old("gone.txt").as_deref(), Some("gone"));
    assert_eq!(old("bin.dat"), None, "not text");
    assert_eq!(old("sub/new.txt"), None);
    assert_eq!(repo.committed_text(Path::new("/elsewhere")), None);
}
