//! 对文件系统的改动：写、建、移、复制、删。都会阻塞，只在后台线程里调用。

use crate::kernel::services::ports::lsp::char_edits;
use crate::kernel::services::ports::{LspPositionEncoding, LspResourceOp, LspTextEdit};
use ropey::Rope;
use std::fs::{self, File};
use std::io::{self, BufWriter, ErrorKind, Seek, Write};
use std::path::{Path, PathBuf};

pub(super) fn write_rope(path: &Path, rope: &Rope) -> io::Result<()> {
    write_or_restore(path, |file| {
        let mut writer = BufWriter::new(file);
        for chunk in rope.chunks() {
            writer.write_all(chunk.as_bytes())?;
        }
        writer.flush()
    })
}

/// 换掉文件的内容。写到一半失败（多半是磁盘满了）就把原来的写回去。
fn write_or_restore(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let old = fs::read(path);
    let mut file = File::create(path)?;
    let Err(error) = write(&mut file) else {
        return Ok(());
    };
    let restored = old.and_then(|old| {
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(&old)
    });
    Err(match restored {
        Ok(()) => error,
        Err(_) => io::Error::new(
            error.kind(),
            format!("{error}; the file on disk is incomplete now"),
        ),
    })
}

pub(super) fn copy(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    if from == to {
        return Ok(());
    }
    if is_same_entry(from, to) {
        let message = "source and destination are the same file";
        return Err(io::Error::new(ErrorKind::InvalidInput, message));
    }
    place(from, to, overwrite, copy_tree)
}

pub(super) fn rename(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    rename_with(from, to, overwrite, |from, to| fs::rename(from, to))
}

fn rename_with(
    from: &Path,
    to: &Path,
    overwrite: bool,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    if from == to {
        return Ok(());
    }
    if is_same_entry(from, to) {
        return rename(from, to);
    }
    let mut is_copied = false;
    place(from, to, overwrite, |from, to| match rename(from, to) {
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {
            is_copied = true;
            copy_tree(from, to)
        }
        result => result,
    })?;
    match is_copied {
        true => remove(from),
        false => Ok(()),
    }
}

/// `path` 旁边一个还没人用的名字：`a.c` 的副本叫 `a copy.c`、`a copy 2.c`……
pub fn free_copy_name(path: &Path) -> PathBuf {
    let extension = path.extension().filter(|_| !path.is_dir());
    let stem = match extension {
        Some(_) => path.file_stem(),
        None => path.file_name(),
    };
    let mut number = 1;
    loop {
        let mut name = stem.unwrap_or_default().to_os_string();
        name.push(" copy");
        if number > 1 {
            name.push(format!(" {number}"));
        }
        if let Some(extension) = extension {
            name.push(".");
            name.push(extension);
        }
        let candidate = path.with_file_name(name);
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        number += 1;
    }
}

/// 两个路径是不是指同一个文件。macOS 默认不区分大小写，`a.rs` 改成 `A.rs` 时看起来
/// “目标已存在”，其实就是它自己，绝不能当成别的文件删掉。
pub fn is_same_entry(a: &Path, b: &Path) -> bool {
    let lowercase = |path: &Path| path.to_string_lossy().to_lowercase();
    lowercase(a) == lowercase(b) && file_id(a).is_some_and(|id| file_id(b) == Some(id))
}

fn file_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::symlink_metadata(path).ok()?;
    Some((metadata.dev(), metadata.ino()))
}

/// 用 `put` 把 `from` 放到 `to`。`to` 已经有东西时，允许覆盖才换掉它；没放成就保持原样。
fn place(
    from: &Path,
    to: &Path,
    overwrite: bool,
    put: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let refuse = |message| Err(io::Error::new(ErrorKind::InvalidInput, message));
    if !to.parent().is_some_and(Path::is_dir) {
        return refuse("destination folder does not exist");
    }
    let (real_from, real_to) = (real_place(from)?, real_place(to)?);
    if fs::symlink_metadata(from)?.is_dir() && real_to.starts_with(&real_from) {
        return refuse("cannot place a directory inside itself");
    }
    if real_from.starts_with(&real_to) {
        return refuse("cannot replace a folder with something inside it");
    }

    let old = match fs::symlink_metadata(to) {
        Ok(_) if overwrite => {
            let mut name = std::ffi::OsString::from(".");
            name.push(to.file_name().unwrap_or_default());
            name.push(format!(".{}.old", std::process::id()));
            let aside = to.with_file_name(name);
            fs::rename(to, &aside)?;
            Some(aside)
        }
        Ok(_) => {
            let message = "destination exists";
            return Err(io::Error::new(ErrorKind::AlreadyExists, message));
        }
        Err(_) => None,
    };
    let placed = put(from, to);
    match (&placed, old) {
        (Ok(()), Some(old)) => {
            if let Err(error) = remove(&old) {
                tracing::warn!(%error, path = %old.display(), "cannot delete what was replaced");
            }
        }
        (Ok(()), None) => {}
        (Err(_), Some(old)) => {
            let _ = remove(to);
            fs::rename(old, to)?;
        }
        // 别的程序刚好在这里放了东西，不能当成自己没放完的删掉。
        (Err(error), None) if error.kind() == ErrorKind::AlreadyExists => {}
        (Err(_), None) => drop(remove(to)),
    }
    placed
}

/// `path` 本身实际在哪里：只弄清它所在的文件夹，它自己是符号链接也不跟过去。
fn real_place(path: &Path) -> io::Result<PathBuf> {
    let folder = path.parent().unwrap_or(path).canonicalize()?;
    Ok(folder.join(path.file_name().unwrap_or_default()))
}

/// 目录连同里面的内容一起删；符号链接只删链接本身。
pub(super) fn remove(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_symlink() {
        return copy_symlink(from, to);
    }
    if !kind.is_dir() {
        return fs::copy(from, to).map(|_| ());
    }
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy_tree(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

fn copy_symlink(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

/// 执行语言服务器要求的改动。规范规定 `overwrite` 优先于 `ignore_if_exists`。
pub(super) fn apply_resource_op(op: &LspResourceOp) -> io::Result<()> {
    match op {
        LspResourceOp::CreateFile {
            path,
            overwrite,
            ignore_if_exists,
        } => {
            create_parent(path)?;
            if *overwrite {
                return File::create(path).map(|_| ());
            }
            match File::create_new(path) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists && *ignore_if_exists => {
                    Ok(())
                }
                result => result.map(|_| ()),
            }
        }
        LspResourceOp::RenameFile {
            old_path,
            new_path,
            overwrite,
            ignore_if_exists,
        } => {
            create_parent(new_path)?;
            match rename(old_path, new_path, *overwrite) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists && *ignore_if_exists => {
                    Ok(())
                }
                result => result,
            }
        }
        LspResourceOp::DeleteFile {
            path,
            recursive,
            ignore_if_not_exists,
        } => {
            let result = if *recursive || !path.is_dir() {
                remove(path)
            } else {
                fs::remove_dir(path)
            };
            match result {
                Err(error) if error.kind() == ErrorKind::NotFound && *ignore_if_not_exists => {
                    Ok(())
                }
                result => result,
            }
        }
    }
}

fn create_parent(path: &Path) -> io::Result<()> {
    path.parent().map_or(Ok(()), fs::create_dir_all)
}

/// 改动没有打开的文件。
pub(super) fn apply_text_edits(
    path: &Path,
    edits: &[LspTextEdit],
    encoding: LspPositionEncoding,
) -> io::Result<()> {
    let mut rope = Rope::from_str(&fs::read_to_string(path)?);
    // 从后往前改，前面的位置就不会被推走。
    for (range, text) in char_edits(&rope, edits, encoding).into_iter().rev() {
        let start = range.start;
        rope.remove(range);
        rope.insert(start, &text);
    }
    write_rope(path, &rope)
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/runtime/fs_ops.rs"]
mod tests;
