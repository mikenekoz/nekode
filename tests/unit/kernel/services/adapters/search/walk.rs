use super::*;

#[test]
fn ignored_hidden_and_generated_files_are_left_out() {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [
        (".gitignore", "*.log\nout/\n"),
        ("b.rs", ""),
        ("a/c.rs", ""),
        ("run.log", ""),
        ("out/x.rs", ""),
        (".hidden/x.rs", ""),
        ("node_modules/x.js", ""),
        ("build/CACHEDIR.TAG", ""),
        ("build/x.rs", ""),
    ] {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    assert_eq!(list_files(dir.path(), || false), ["a/c.rs", "b.rs"]);
}

#[test]
fn listing_stops_as_soon_as_nobody_wants_it() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..50 {
        std::fs::write(dir.path().join(index.to_string()), "").unwrap();
    }
    let asked = std::cell::Cell::new(0);
    let is_cancelled = || asked.replace(asked.get() + 1) >= 10;
    assert!(list_files(dir.path(), is_cancelled).len() <= 10);
    assert_eq!(asked.get(), 11);
}
