use super::*;
use crate::kernel::services::adapters::{CopyStep, Snapshot};
use crate::test_support::TestRepo;
use std::time::{Duration, Instant};

fn packs(root: &Path) -> usize {
    let packs = std::fs::read_dir(root.join(".git/objects/pack")).unwrap();
    let packs = packs.map(|entry| entry.unwrap().path());
    packs
        .filter(|path| path.extension() == Some("pack".as_ref()))
        .count()
}

/// 十个文件，后一次提交改了其中两个，删了一个。
fn origin() -> TestRepo {
    let names: Vec<String> = (0..10).map(|n| format!("file {n}.txt")).collect();
    let files: Vec<_> = names.iter().map(|name| (name.as_str(), &**name)).collect();
    let test = TestRepo::with_files(&files);
    test.write("file 1.txt", "one\n");
    test.write("file 2.txt", "two\n");
    std::fs::remove_file(test.root.join("file 3.txt")).unwrap();
    test.commit_all();
    test
}

#[test]
fn what_is_missing_is_downloaded_in_one_go() {
    let test = origin();
    let clone = test.partial_clone();
    let store = tempfile::tempdir().unwrap();
    let snapshot = Snapshot::open(&clone, "HEAD", store.path()).unwrap();
    let (repo, head) = (&snapshot.repo, snapshot.commit.hash.as_str());
    let count = |trees: &[&str]| repo.missing(trees, &[]).lines().count();
    assert_eq!(count(&[head]), 9);
    let before = packs(&clone);

    // 先只要改动前后的那几个：两个改过的各两份，删掉的一份。
    snapshot.download_changes().unwrap();
    assert_eq!(packs(&clone), before + 1);
    assert_eq!(count(&[head]), 7);
    let base = snapshot.commit.base.as_deref().unwrap();
    assert_eq!(count(&[base]), 7);

    // 再要剩下的，也只连一次。
    let mut steps = Vec::new();
    snapshot.copy(|step| steps.push(step)).unwrap();
    assert_eq!(packs(&clone), before + 2);
    assert_eq!(steps.first(), Some(&CopyStep::Downloading(None)));
    assert_eq!(steps.last(), Some(&CopyStep::Writing));
    let read = |name: &str| std::fs::read_to_string(snapshot.root.join(name)).unwrap();
    assert_eq!(read("file 1.txt"), "one\n");
    assert_eq!(read("file 9.txt"), "file 9.txt");
    assert_eq!(count(&[head]), 0);
}

#[test]
fn a_whole_repository_never_goes_online() {
    let test = origin();
    let repo = GitRepo::containing(&test.root).unwrap();
    assert_eq!(repo.lazy_remote(), None);
    let mut heard = false;
    let hear = |_| heard = true;
    repo.download(&Job::default(), &["HEAD"], &[], hear)
        .unwrap();
    assert!(!heard);
}

#[test]
fn a_failed_download_says_why() {
    let test = origin();
    let clone = test.partial_clone();
    let gone = format!("file://{}/gone", test.root.display());
    let config = ["-C", ".git/partial", "remote", "set-url", "origin", &gone];
    test.git(&config);
    let store = tempfile::tempdir().unwrap();
    let snapshot = Snapshot::open(&clone, "HEAD", store.path()).unwrap();
    let error = snapshot.download_changes().unwrap_err();
    assert!(
        error.starts_with("Could not download the changes: fatal:"),
        "{error}"
    );
    // 改动不缺了，缺的是别的文件。
    *snapshot.has_changes.lock().unwrap() = true;
    let error = snapshot.copy(|_| {}).unwrap_err();
    assert!(error.starts_with("Could not copy the code of"), "{error}");
    assert_eq!(std::fs::read_dir(store.path()).unwrap().count(), 0);
}

#[test]
fn a_job_can_be_stopped_at_any_time() {
    let job = Job::default();
    let started = Instant::now();
    std::thread::scope(|scope| {
        let running = scope.spawn(|| job.run(Command::new("sleep").arg("30"), &[], |_| {}));
        while job.running().is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
        job.stop();
        let error = running.join().unwrap().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    });
    assert!(started.elapsed() < Duration::from_secs(10));
    let next = job.run(&mut Command::new("true"), &[], |_| {});
    assert_eq!(next.unwrap_err().kind(), io::ErrorKind::Interrupted);
}

#[test]
fn commands_running_side_by_side_are_not_mixed_up() {
    let job = Job::default();
    std::thread::scope(|scope| {
        let run = |script: &'static str| {
            let job = &job;
            scope.spawn(move || job.run(Command::new("sh").args(["-c", script]), &[], |_| {}))
        };
        let slow = run("sleep 0.3");
        let bad = run("sleep 0.1; echo 'fatal: no' >&2; exit 1");
        assert_eq!(bad.join().unwrap().unwrap_err().to_string(), "fatal: no");
        slow.join().unwrap().unwrap();
    });
    assert!(job.running().is_empty());
}

#[test]
fn progress_is_read_from_what_git_says() {
    let line = "Receiving objects:  45% (8239/18310), 4.20 MiB | 1.46 MiB/s";
    assert_eq!(percent_received(line), Some(45));
    assert_eq!(percent_received("Resolving deltas:   8% (238/2958)"), None);
    assert_eq!(percent_received("remote: Total 1 (delta 0)"), None);
}

#[test]
fn reading_the_changes_and_copying_the_code_can_go_on_together() {
    let test = origin();
    let clone = test.partial_clone();
    let store = tempfile::tempdir().unwrap();
    let snapshot = Snapshot::open(&clone, "HEAD", store.path()).unwrap();
    let before = packs(&clone);
    std::thread::scope(|scope| {
        let changes = scope.spawn(|| snapshot.download_changes());
        let code = scope.spawn(|| snapshot.copy(|_| {}));
        changes.join().unwrap().unwrap();
        code.join().unwrap().unwrap();
    });
    assert_eq!(packs(&clone), before + 2, "nothing is downloaded twice");
    assert!(snapshot.root.join("file 9.txt").exists());
}
