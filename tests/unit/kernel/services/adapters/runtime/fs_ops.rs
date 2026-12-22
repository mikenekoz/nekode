use super::*;
use crate::kernel::services::ports::{LspPosition, LspRange};
use std::path::PathBuf;
use tempfile::{tempdir, TempDir};

fn dir_with(files: &[(&str, &str)]) -> TempDir {
    let dir = tempdir().unwrap();
    for (name, content) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    dir
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn edit(line: u32, start: u32, end: u32, new_text: &str) -> LspTextEdit {
    let at = |character| LspPosition { line, character };
    LspTextEdit {
        range: LspRange {
            start: at(start),
            end: at(end),
        },
        new_text: new_text.to_string(),
    }
}

#[test]
fn text_edits_follow_the_encoding_and_do_not_shift_each_other() {
    use LspPositionEncoding::{Utf16, Utf8};

    let cases = [
        ("a😀b\n", Utf16, vec![edit(0, 3, 4, "c")], "a😀c\n"),
        ("a😀b\n", Utf8, vec![edit(0, 5, 6, "c")], "a😀c\n"),
        ("a\r\nb\r\n", Utf16, vec![edit(0, 1, 1, "X")], "aX\r\nb\r\n"),
        (
            "abcdef\n",
            Utf16,
            vec![edit(0, 0, 2, "Y"), edit(0, 2, 4, "X")],
            "YXef\n",
        ),
    ];
    for (before, encoding, edits, after) in cases {
        let dir = dir_with(&[("a.txt", before)]);
        let path = dir.path().join("a.txt");
        apply_text_edits(&path, &edits, encoding).unwrap();
        assert_eq!(read(&path).unwrap(), after);
    }
}

#[test]
fn a_copy_gets_a_name_nobody_uses() {
    let dir = dir_with(&[
        ("a.c", ""),
        ("b.c", ""),
        ("b copy.c", ""),
        (".env", ""),
        ("Makefile", ""),
        ("v1.2/x", ""),
    ]);
    let cases = [
        ("a.c", "a copy.c"),
        ("b.c", "b copy 2.c"),
        (".env", ".env copy"),
        ("Makefile", "Makefile copy"),
        ("v1.2", "v1.2 copy"),
    ];
    for (name, copy) in cases {
        let path = dir.path().join(name);
        assert_eq!(free_copy_name(&path), dir.path().join(copy));
    }
}

#[test]
fn an_existing_destination_is_only_replaced_when_asked() {
    type Transfer = fn(&Path, &Path, bool) -> io::Result<()>;
    for (transfer, keeps_source) in [(rename as Transfer, false), (copy as Transfer, true)] {
        let dir = dir_with(&[("from", "FROM"), ("to", "TO")]);
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));

        let error = transfer(&from, &to, false).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(read(&from).as_deref(), Some("FROM"));
        assert_eq!(read(&to).as_deref(), Some("TO"));

        transfer(&from, &to, true).unwrap();
        assert_eq!(read(&to).as_deref(), Some("FROM"));
        assert_eq!(from.exists(), keeps_source);
    }
}

#[test]
fn changing_only_the_case_of_a_name_never_deletes_the_file() {
    let dir = dir_with(&[("readme.md", "text")]);
    let (from, to) = (dir.path().join("readme.md"), dir.path().join("README.md"));
    for overwrite in [false, true] {
        rename(&from, &to, overwrite).unwrap();
        assert_eq!(read(&to).as_deref(), Some("text"));
        rename(&to, &from, overwrite).unwrap();
    }

    // 区分大小写的文件系统上这是两个文件，复制自然成功。
    if copy(&from, &to, true).is_err() {
        assert_eq!(read(&from).as_deref(), Some("text"));
    }
}

#[test]
fn a_directory_cannot_be_placed_inside_itself() {
    let dir = dir_with(&[("a/file", "text")]);
    let (from, to) = (dir.path().join("a"), dir.path().join("a/b"));
    assert!(rename(&from, &to, true).is_err());
    assert!(copy(&from, &to, true).is_err());
    assert_eq!(read(&from.join("file")).as_deref(), Some("text"));
}

#[test]
fn a_folder_is_not_replaced_by_something_inside_it() {
    type Transfer = fn(&Path, &Path, bool) -> io::Result<()>;
    for transfer in [rename as Transfer, copy as Transfer] {
        let dir = dir_with(&[("proj/proj/file", "text"), ("proj/other", "text")]);
        std::os::unix::fs::symlink("proj", dir.path().join("link")).unwrap();
        let to = dir.path().join("proj");
        for from in ["proj/proj", "link/proj"] {
            assert!(transfer(&dir.path().join(from), &to, true).is_err());
            assert_eq!(read(&to.join("proj/file")).as_deref(), Some("text"));
            assert_eq!(read(&to.join("other")).as_deref(), Some("text"));
        }
    }
}

#[test]
fn a_failed_overwrite_leaves_everything_as_it_was() {
    let dir = dir_with(&[("from/a", "FROM"), ("to/b", "TO")]);
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    let half = |_: &Path, to: &Path| {
        fs::create_dir(to)?;
        fs::write(to.join("a"), "FR")?;
        Err(io::Error::from(ErrorKind::StorageFull))
    };
    let error = place(&from, &to, true, half).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::StorageFull);
    assert_eq!(read(&to.join("b")).as_deref(), Some("TO"));
    assert!(!to.join("a").exists());
    assert_eq!(read(&from.join("a")).as_deref(), Some("FROM"));

    let missing = dir.path().join("missing");
    assert!(place(&from, &missing, false, half).is_err());
    assert!(!missing.exists(), "no half copy stays behind");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn a_failed_save_puts_the_old_text_back() {
    let dir = dir_with(&[("a", "the old text\n")]);
    let path = dir.path().join("a");
    let error = write_or_restore(&path, |file| {
        file.write_all(b"half of a much longer new text")?;
        Err(io::Error::from(ErrorKind::StorageFull))
    });
    assert_eq!(error.unwrap_err().kind(), ErrorKind::StorageFull);
    assert_eq!(read(&path).as_deref(), Some("the old text\n"));
}

#[test]
fn moving_to_another_disk_copies_then_deletes() {
    let dir = dir_with(&[("a/sub/file", "text")]);
    std::os::unix::fs::symlink("sub/file", dir.path().join("a/link")).unwrap();
    let (from, to) = (dir.path().join("a"), dir.path().join("b"));

    let other_disk = |_: &Path, _: &Path| Err(io::Error::from(ErrorKind::CrossesDevices));
    rename_with(&from, &to, false, other_disk).unwrap();

    assert!(!from.exists());
    assert_eq!(read(&to.join("sub/file")).as_deref(), Some("text"));
    assert_eq!(
        fs::read_link(to.join("link")).unwrap(),
        PathBuf::from("sub/file")
    );
}

#[test]
fn resource_ops_respect_their_flags() {
    let dir = dir_with(&[("old", "OLD"), ("new", "NEW")]);
    let (old, new) = (dir.path().join("old"), dir.path().join("new"));
    let create = |path: &Path, overwrite, ignore_if_exists| {
        apply_resource_op(&LspResourceOp::CreateFile {
            path: path.to_path_buf(),
            overwrite,
            ignore_if_exists,
        })
    };
    let rename = |overwrite, ignore_if_exists| {
        apply_resource_op(&LspResourceOp::RenameFile {
            old_path: old.clone(),
            new_path: new.clone(),
            overwrite,
            ignore_if_exists,
        })
    };
    let delete = |path: &Path, recursive, ignore_if_not_exists| {
        apply_resource_op(&LspResourceOp::DeleteFile {
            path: path.to_path_buf(),
            recursive,
            ignore_if_not_exists,
        })
    };

    // 目标已存在：默认报错，忽略时原样保留，覆盖优先于忽略。
    assert!(create(&new, false, false).is_err());
    create(&new, false, true).unwrap();
    assert!(rename(false, false).is_err());
    rename(false, true).unwrap();
    assert_eq!(read(&old).as_deref(), Some("OLD"));
    assert_eq!(read(&new).as_deref(), Some("NEW"));
    rename(true, true).unwrap();
    assert_eq!(read(&new).as_deref(), Some("OLD"));
    create(&new, true, true).unwrap();
    assert_eq!(read(&new).as_deref(), Some(""));

    // 缺少的上级目录会一并建好；非空目录要求递归才删。
    let nested = dir.path().join("a/b/file");
    create(&nested, false, false).unwrap();
    assert!(delete(&dir.path().join("a"), false, false).is_err());
    delete(&dir.path().join("a"), true, false).unwrap();
    assert!(delete(&nested, false, false).is_err());
    delete(&nested, false, true).unwrap();
}
