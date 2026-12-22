use super::*;
use crate::test_support::TestRepo;

#[test]
fn changed_files_are_compared_with_the_last_commit() {
    let test = TestRepo::with_files(&[
        ("same.txt", "same"),
        ("sub/edited 1.txt", "old\n"),
        ("gone.txt", "gone"),
        ("before.txt", "a long enough line to be recognised\n"),
        ("bin.dat", "a\0b"),
    ]);
    let root = &test.root;
    let repo = GitRepo::containing(&root.join("sub")).unwrap();
    assert_eq!(repo.root, *root);
    assert_eq!(repo.changed_files(), []);
    let first = repo.head_stamp();

    test.write("sub/edited 1.txt", "new\n");
    test.write("sub/new.txt", "");
    test.write("staged.txt", "staged");
    std::fs::remove_file(root.join("gone.txt")).unwrap();
    test.git(&["mv", "before.txt", "after.txt"]);
    test.git(&["add", "staged.txt"]);
    let files = repo.changed_files();
    let files = files.iter().map(|file| {
        let name = |path: &Path| {
            path.strip_prefix(root)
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

    test.commit_all();
    assert_ne!(repo.head_stamp(), first);
    assert_eq!(repo.changed_files(), []);
}

#[test]
fn a_folder_outside_any_repository_and_a_repository_without_commits() {
    let test = TestRepo::with_files(&[]);
    let outside = tempfile::tempdir().unwrap();
    assert_eq!(GitRepo::containing(outside.path()), None);

    let unborn = test.root.join("unborn");
    std::fs::create_dir(&unborn).unwrap();
    test.git(&["init", "-q", "unborn"]);
    std::fs::write(unborn.join("a.txt"), "a").unwrap();
    let repo = GitRepo::containing(&unborn).unwrap();
    let files = repo.changed_files();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].change, FileChange::Added);
    assert_eq!(repo.committed_text(&unborn.join("a.txt")), None);
}

#[test]
fn conflicts_and_files_taken_out_of_the_index_are_compared_with_the_last_commit() {
    let test = TestRepo::with_files(&[("base.txt", "base"), ("kept.txt", "kept\n")]);
    test.git(&["checkout", "-q", "-b", "theirs"]);
    test.write("both.txt", "theirs\n");
    test.commit_all();
    test.git(&["checkout", "-q", "-"]);
    test.write("both.txt", "ours\n");
    test.commit_all();
    // 有冲突时 git 以失败结束。
    let merge = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["merge", "-q", "theirs"])
        .current_dir(&test.root)
        .output();
    assert!(!merge.unwrap().status.success());
    test.git(&["rm", "-q", "--cached", "kept.txt"]);
    test.write("planned.txt", "planned");
    test.git(&["add", "-N", "planned.txt"]);

    let repo = GitRepo::containing(&test.root).unwrap();
    let files = repo.changed_files();
    let files = files.iter().map(|file| {
        let name = file.path.file_name().unwrap().to_str().unwrap();
        (name, file.change, file.old_path.is_some())
    });
    assert_eq!(
        files.collect::<Vec<_>>(),
        [
            ("both.txt", FileChange::Modified, true),
            ("kept.txt", FileChange::Modified, true),
            ("planned.txt", FileChange::Added, false),
        ]
    );
}
