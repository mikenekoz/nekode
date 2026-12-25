use super::*;
use crate::test_support::TestRepo;

/// 打开，并且等全部代码抄好。
fn copy(workspace: &Path, name: &str, store: &Path) -> (Snapshot, Option<File>) {
    let snapshot = Snapshot::open(workspace, name, store).unwrap();
    let in_use = snapshot.copy(|_| {}).unwrap();
    (snapshot, in_use)
}

fn names(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

#[test]
fn everything_in_the_commit_is_copied_and_the_repository_stays_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let test = TestRepo::with_files(&[
        // `git archive` 会漏掉它。
        (".gitattributes", "tests export-ignore\n"),
        ("src/a.txt", "old\n"),
        ("tests/a.txt", "test\n"),
        ("run.sh", "echo\n"),
    ]);
    fs::set_permissions(test.root.join("run.sh"), PermissionsExt::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("src/a.txt", test.root.join("link")).unwrap();
    test.commit_all();
    test.write("src/a.txt", "new\n");
    test.write("later.txt", "later\n");
    test.git(&["add", "later.txt"]);
    let state = || {
        let index = fs::read(test.root.join(".git/index")).unwrap();
        (index, test.ask_git(&["status", "--porcelain"]))
    };
    let before = state();
    let files_before = names(&test.root.join(".git"));

    let store = tempfile::tempdir().unwrap();
    let (snapshot, _in_use) = copy(&test.root, "HEAD", store.path());
    let read = |name: &str| fs::read_to_string(snapshot.root.join(name)).unwrap();
    assert_eq!(
        names(&snapshot.root),
        [".gitattributes", "link", "run.sh", "src", "tests"]
    );
    assert_eq!(read("src/a.txt"), "old\n");
    assert_eq!(read("tests/a.txt"), "test\n");
    let link = fs::read_link(snapshot.root.join("link")).unwrap();
    assert_eq!(link, Path::new("src/a.txt"));
    let mode = fs::metadata(snapshot.root.join("run.sh")).unwrap();
    assert_eq!(mode.permissions().mode() & 0o111, 0o111);
    assert_eq!(snapshot.root.file_name(), test.root.file_name());
    assert_eq!(snapshot.copied_workspace, snapshot.root);

    assert_eq!(state(), before);
    assert_eq!(names(&test.root.join(".git")), files_before);
    assert_eq!(names(store.path()).len(), 1, "nothing unfinished is left");
}

#[test]
fn a_workspace_inside_the_repository_stays_inside() {
    let test = TestRepo::with_files(&[("a.txt", "a\n")]);
    test.write("sub/b.txt", "b\n");
    test.commit_all();
    let store = tempfile::tempdir().unwrap();
    let open = |name| copy(&test.root.join("sub"), name, store.path()).0;
    let now = open("HEAD");
    assert_eq!(now.copied_workspace, now.root.join("sub"));
    assert!(now.copied_workspace.is_dir());
    // 那时还没有这个文件夹。
    let then = open("HEAD~1");
    assert_eq!(then.copied_workspace, then.root);
    assert_ne!(now.root, then.root);
}

#[test]
fn a_file_knows_what_it_was_before_the_commit() {
    let long = "a long enough line to be recognised\n";
    let test = TestRepo::with_files(&[("old.txt", long), ("same.txt", "same\n")]);
    test.git(&["mv", "old.txt", "new.txt"]);
    test.write("new.txt", &format!("{long}more\n"));
    test.write("added.txt", "added\n");
    test.commit_all();
    let store = tempfile::tempdir().unwrap();
    let snapshot = Snapshot::open(&test.root, "HEAD", store.path()).unwrap();
    let before = |name: &str| snapshot.text_before(&snapshot.root.join(name));
    assert_eq!(before("new.txt").as_deref(), Some(long));
    assert_eq!(before("added.txt"), None);
    assert_eq!(before("same.txt"), None);
    assert_eq!(snapshot.text_before(&test.root.join("new.txt")), None);
    // 不等拷贝也看得到整个文件，没改过的也行。
    assert!(!snapshot.root.exists());
    let after = |name: &str| snapshot.text_after(&snapshot.root.join(name));
    assert_eq!(after("new.txt"), Some(format!("{long}more\n")));
    assert_eq!(after("same.txt").as_deref(), Some("same\n"));
    assert_eq!(after("old.txt"), None);
}

#[test]
fn a_copy_is_used_again_and_mistakes_are_explained() {
    let test = TestRepo::with_files(&[("a.txt", "a\n")]);
    let store = tempfile::tempdir().unwrap();
    let open = |name| Snapshot::open(&test.root, name, store.path());
    let first = copy(&test.root, "HEAD", store.path()).0.root;
    // 语言服务器编译出来的东西还在，不用从头再来。
    fs::write(first.join("built"), "").unwrap();
    let (again, in_use) = copy(&test.root, "HEAD", store.path());
    assert_eq!(again.root, first);
    assert!(in_use.is_some());
    assert!(first.join("built").exists());

    let failure = |result: Result<Snapshot, String>| result.unwrap_err();
    assert_eq!(failure(open("nope")), "No such commit: nope");
    let outside = Snapshot::open(store.path(), "HEAD", store.path());
    assert_eq!(failure(outside), "This folder is not in a git repository");
}

#[test]
fn old_copies_are_removed_unless_someone_is_looking() {
    let store = tempfile::tempdir().unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    let add = |name: &str, age: Duration| {
        let entry = store.path().join(name);
        fs::create_dir_all(entry.join("repo/src")).unwrap();
        let file = File::create(entry.join(IN_USE)).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
        file
    };
    add("a", Duration::ZERO);
    add("b", day);
    add("c", day * 2);
    add("ancient", day * 30);
    add("broken.1-0.tmp", LOCKED_BY * 2);
    add("starting.1-1.tmp", Duration::ZERO);
    let (held, copying) = (add("held", day * 40), add("copying.1-2.tmp", day));
    held.lock_shared().unwrap();
    copying.lock_shared().unwrap();

    remove_unused(store.path(), 5, day * 7).unwrap();
    let working = ["copying.1-2.tmp", "held", "starting.1-1.tmp"];
    let left = |others: &[&str]| {
        let mut left = [others, &working].concat();
        left.sort();
        assert_eq!(names(store.path()), left);
    };
    left(&["a", "b", "c"]);
    remove_unused(store.path(), 2, day * 7).unwrap();
    left(&["a", "b"]);
    drop((held, copying));
    remove_unused(store.path(), 2, day * 7).unwrap();
    assert_eq!(names(store.path()), ["a", "b", "starting.1-1.tmp"]);
}
