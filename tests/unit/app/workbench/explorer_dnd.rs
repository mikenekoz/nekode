use super::*;

fn target(from: &str, from_is_dir: bool, to_dir: &str) -> Option<PathBuf> {
    move_target(Path::new(from), from_is_dir, Path::new(to_dir))
}

#[test]
fn moving_keeps_the_file_name() {
    let moved = target("/ws/src/main.rs", false, "/ws/tests");
    assert_eq!(moved, Some(PathBuf::from("/ws/tests/main.rs")));
}

#[test]
fn moving_nowhere_or_into_itself_does_nothing() {
    assert_eq!(target("/ws/tests/main.rs", false, "/ws/tests"), None);
    assert_eq!(target("/ws/foo", true, "/ws/foo"), None);
    assert_eq!(target("/ws/foo", true, "/ws/foo/bar"), None);
}
