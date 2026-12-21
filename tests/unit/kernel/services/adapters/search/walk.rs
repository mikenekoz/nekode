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
    assert_eq!(list_files(dir.path()), ["a/c.rs", "b.rs"]);
}
