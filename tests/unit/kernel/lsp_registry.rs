use super::*;

fn write(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "").unwrap();
}

#[test]
fn each_file_belongs_to_the_nearest_project_of_its_language() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    let app = workspace.join("crates/app");
    write(&app.join("src/main.rs"));
    write(&app.join("Cargo.toml"));
    write(&workspace.join("package.json"));

    let roots = ProjectRoots::default();
    let root_of = |path: &Path| roots.client_key(workspace, path).unwrap().root;
    assert_eq!(root_of(&app.join("src/main.rs")), app);
    // 同一个目录里，别的语言不认 Cargo.toml。
    assert_eq!(root_of(&app.join("src/index.ts")), workspace);
    // 没有工程文件，或者根本不在工作区里，都归工作区根目录。
    assert_eq!(root_of(&workspace.join("tools/gen.rs")), workspace);
    assert_eq!(root_of(Path::new("/elsewhere/lib.rs")), workspace);
    assert_eq!(roots.client_key(workspace, Path::new("notes.txt")), None);
}

#[test]
fn a_new_project_file_is_noticed_after_a_while() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path();
    let app = workspace.join("app");
    let main = app.join("main.rs");

    let roots = ProjectRoots::default();
    let start = Instant::now();
    let root_after = |elapsed| {
        let key = roots.client_key_at(workspace, &main, start + elapsed);
        key.unwrap().root
    };
    assert_eq!(root_after(Duration::ZERO), workspace);
    write(&app.join("Cargo.toml"));
    assert_eq!(root_after(RECHECK_AFTER / 2), workspace);
    assert_eq!(root_after(RECHECK_AFTER), app);
}
