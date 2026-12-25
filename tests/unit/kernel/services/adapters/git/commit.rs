use super::*;
use crate::test_support::TestRepo;

type Shown = (String, Option<String>, FileChange);

fn changes(repo: &GitRepo, name: &str) -> Vec<Shown> {
    let commit = repo.commit(name).unwrap();
    let show = |path: &PathBuf| path.to_str().unwrap().to_string();
    let changes = repo.changes_in(&commit).unwrap();
    let changes = changes.iter();
    let changes = changes.map(|change| {
        let old = change.old_path.as_ref().map(show);
        (show(&change.path), old, change.change)
    });
    changes.collect()
}

fn plain(name: &str, change: FileChange) -> Shown {
    (name.to_string(), None, change)
}

#[test]
fn a_commit_is_found_by_any_name_and_describes_itself() {
    let test = TestRepo::with_files(&[("a.txt", "a\n")]);
    test.write("a.txt", "b\n");
    test.git(&["commit", "-qam", "修复 a\n\nWhy it broke.\n\n- one"]);
    test.git(&["tag", "v1"]);
    let repo = GitRepo::containing(&test.root).unwrap();
    let hash = test.ask_git(&["rev-parse", "HEAD"]);
    let commit = repo.commit(&hash[..7]).unwrap();
    assert_eq!(commit.hash, hash);
    assert!(hash.starts_with(&commit.short));
    assert_eq!(commit.author, "t");
    assert_eq!(commit.subject, "修复 a");
    assert_eq!(commit.body, "Why it broke.\n\n- one");
    assert_eq!(commit.base, Some(test.ask_git(&["rev-parse", "HEAD~1"])));
    assert!(!commit.is_merge);
    assert_eq!(repo.commit("v1").unwrap().hash, hash);

    // 像选项的、不是提交的、一段范围，都不算。
    for name in ["", "nothing", "--all", "-1", "HEAD:a.txt", "HEAD~1..HEAD"] {
        assert_eq!(repo.commit(name), None, "{name:?}");
    }
}

#[test]
fn changes_are_compared_with_the_commit_before() {
    let long = "a long enough line to be recognised\n";
    let test = TestRepo::with_files(&[
        ("edited one.txt", "old\n"),
        ("gone.txt", "gone\n"),
        ("before.txt", long),
        ("same.txt", "same\n"),
    ]);
    test.write("edited one.txt", "new\n");
    test.write("sub/新的.txt", "new\n");
    test.git(&["rm", "-q", "gone.txt"]);
    test.git(&["mv", "before.txt", "after.txt"]);
    test.commit_all();
    // 之后又改了什么都不影响。
    test.write("edited one.txt", "later\n");
    let repo = GitRepo::containing(&test.root).unwrap();
    let renamed = Some("before.txt".to_string());
    assert_eq!(
        changes(&repo, "HEAD"),
        [
            ("after.txt".to_string(), renamed, FileChange::Renamed),
            plain("edited one.txt", FileChange::Modified),
            plain("gone.txt", FileChange::Deleted),
            plain("sub/新的.txt", FileChange::Added),
        ]
    );
    let commit = repo.commit("HEAD").unwrap();
    let files = repo.changes_in(&commit).unwrap();
    let text = |blob: &Option<Blob>| blob.as_ref().map(|blob| repo.text_of(blob).unwrap());
    let texts = files
        .iter()
        .map(|file| (text(&file.before), text(&file.after)));
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [
            (some(long), some(long)),
            (some("old\n"), some("new\n")),
            (some("gone\n"), None),
            (None, some("new\n")),
        ]
    );

    // 第一次提交没有可比的，全都是新的。
    let first = changes(&repo, "HEAD~1");
    assert_eq!(first.len(), 4);
    assert!(first.iter().all(|file| file.2 == FileChange::Added));
}

#[test]
fn a_merge_shows_what_it_brought_into_the_first_parent() {
    let test = TestRepo::with_files(&[("a.txt", "a\n")]);
    test.git(&["checkout", "-q", "-b", "side"]);
    test.write("side.txt", "side\n");
    test.commit_all();
    test.git(&["checkout", "-q", "-"]);
    test.write("ours.txt", "ours\n");
    test.commit_all();
    test.git(&["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let repo = GitRepo::containing(&test.root).unwrap();
    assert!(repo.commit("HEAD").unwrap().is_merge);
    assert_eq!(
        changes(&repo, "HEAD"),
        [plain("side.txt", FileChange::Added)]
    );
}

#[test]
fn what_is_not_text_is_told_apart() {
    let test = TestRepo::with_files(&[("a.bin", "a\0b")]);
    let repo = GitRepo::containing(&test.root).unwrap();
    let commit = repo.commit("HEAD").unwrap();
    let files = repo.changes_in(&commit).unwrap();
    assert_eq!(repo.text_of(files[0].after.as_ref().unwrap()), None);
    let module = Blob::new(SUBMODULE, "1234").unwrap();
    let text = repo.text_of(&module);
    assert_eq!(text.as_deref(), Some("Subproject commit 1234\n"));
}
