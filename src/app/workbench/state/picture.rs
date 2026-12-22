//! 查看器、浮层预览和 Markdown 正文里的图片：在后台解码、缩放，好了再画。

use super::Background;
use crate::core::isolate::isolate;
use crate::core::wakeup::WakeupSender;
use crate::views::Picture;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader};
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tokio::runtime::Handle;

/// 最近看过的留几张，来回翻时不用重新解码。要比一屏正文里能放下的多。
const MAX_LOADED: usize = 40;
/// 正在显示的图片隔这么久看一眼文件变了没有。
const RECHECK: Duration = Duration::from_secs(2);

const EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

/// 按扩展名判断是不是能显示的图片。
pub(in crate::app::workbench) fn is_picture(path: &Path) -> bool {
    let extension = path.extension().and_then(|ext| ext.to_str());
    extension.is_some_and(|ext| {
        EXTENSIONS
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PictureKey {
    path: PathBuf,
    space: (u16, u16),
    cell_pixels: Option<(u16, u16)>,
}

pub(super) type LoadedPicture = Result<Picture, String>;

/// 图片文件的样子，只读文件头就知道。
#[derive(Debug, Clone, PartialEq, Eq)]
struct PictureFile {
    modified: Option<SystemTime>,
    size: Result<(u32, u32), String>,
}

#[derive(Debug)]
struct KnownFile {
    checked_at: Instant,
    /// `None` 表示还在读。
    file: Option<PictureFile>,
}

pub(in crate::app::workbench) struct PictureState {
    /// 查看器正在显示的图片。
    pub(in crate::app::workbench) viewing: Option<PathBuf>,
    /// 最近用过的排在最后；`None` 表示还在加载。
    loaded: Vec<(PictureKey, Option<LoadedPicture>)>,
    background: Background<(PictureKey, LoadedPicture)>,
    files: FxHashMap<PathBuf, KnownFile>,
    checked: Background<(PathBuf, PictureFile)>,
}

impl PictureState {
    pub(in crate::app::workbench) fn new(executor: Handle, wakeup: Option<WakeupSender>) -> Self {
        Self {
            viewing: None,
            loaded: Vec::new(),
            background: Background::new(executor.clone(), wakeup.clone()),
            files: FxHashMap::default(),
            checked: Background::new(executor, wakeup),
        }
    }

    pub(in crate::app::workbench) fn view(&mut self, path: PathBuf) {
        // 文件可能改过，重新读。
        self.loaded.retain(|(key, _)| key.path != path);
        self.viewing = Some(path);
    }

    /// 换到同一目录里按文件名排序的下一张（`step` 为 1）或上一张（-1），首尾相接。
    pub(in crate::app::workbench) fn view_neighbor(&mut self, step: isize) {
        let Some(current) = &self.viewing else {
            return;
        };
        let entries = current.parent().and_then(|dir| std::fs::read_dir(dir).ok());
        let mut pictures: Vec<PathBuf> = entries
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| is_picture(path))
            .collect();
        pictures.sort();
        if let Some(index) = pictures.iter().position(|path| path == current) {
            let next = (index as isize + step).rem_euclid(pictures.len() as isize);
            self.viewing = Some(pictures.swap_remove(next as usize));
        }
    }

    /// 图片原来的宽和高；还没读到时返回 `None`。
    pub(in crate::app::workbench) fn size(
        &mut self,
        path: &Path,
    ) -> Option<&Result<(u32, u32), String>> {
        if !self.files.contains_key(path) {
            self.check(path);
        }
        Some(&self.files[path].file.as_ref()?.size)
    }

    /// 图片正显示在屏幕上：文件要是改过，过一会儿换成新的。
    pub(in crate::app::workbench) fn keep_fresh(&mut self, path: &Path) {
        let known = self.files.get(path);
        if known.is_some_and(|known| known.checked_at.elapsed() > RECHECK) {
            self.check(path);
        }
    }

    fn check(&mut self, path: &Path) {
        let path = path.to_path_buf();
        let known = self.files.remove(&path);
        let known = KnownFile {
            checked_at: Instant::now(),
            file: known.and_then(|known| known.file),
        };
        self.files.insert(path.clone(), known);
        self.checked.spawn(move || {
            let modified = std::fs::metadata(&path).and_then(|meta| meta.modified());
            let file = PictureFile {
                modified: modified.ok(),
                size: unless_broken(|| read_size(&path)),
            };
            (path, file)
        });
    }

    /// 缩放到 `space`（列数、行数）以内的图片；还没准备好时返回 `None`。
    pub(in crate::app::workbench) fn get(
        &mut self,
        path: &Path,
        space: (u16, u16),
        cell_pixels: Option<(u16, u16)>,
    ) -> Option<&LoadedPicture> {
        let key = PictureKey {
            path: path.to_path_buf(),
            space,
            cell_pixels,
        };
        match self.loaded.iter().position(|(loaded, _)| *loaded == key) {
            Some(index) => self.loaded[index..].rotate_left(1),
            None => {
                if self.loaded.len() == MAX_LOADED {
                    self.loaded.remove(0);
                }
                self.loaded.push((key.clone(), None));
                self.background.spawn(move || {
                    let load = || Ok(Picture::fit(&decode(&key.path)?, space, cell_pixels));
                    let picture = unless_broken(load);
                    (key, picture)
                });
            }
        }
        self.loaded.last()?.1.as_ref()
    }

    /// 收下加载好的图片。返回要不要重画。
    pub(in crate::app::workbench) fn poll(&mut self) -> bool {
        let mut changed = false;
        for (key, picture) in self.background.finished() {
            let slot = self.loaded.iter_mut().find(|(loaded, _)| *loaded == key);
            if let Some((_, slot)) = slot {
                *slot = Some(picture);
                changed = true;
            }
        }
        for (path, file) in self.checked.finished() {
            let known = self.files.get_mut(&path);
            let Some(known) = known.filter(|known| known.file.as_ref() != Some(&file)) else {
                continue;
            };
            if known.file.replace(file).is_some() {
                self.loaded.retain(|(key, _)| key.path != path);
            }
            changed = true;
        }
        changed
    }
}

/// 损坏的图片可能让解码的库崩溃，那也算读不出来。
fn unless_broken<T>(load: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    isolate(load).unwrap_or_else(|| Err("The picture is damaged".to_string()))
}

/// 打开图片，读出文件头和方向。手机拍的照片靠方向标记转正。
fn open(path: &Path) -> image::ImageResult<(impl ImageDecoder, Orientation)> {
    // 扩展名可能不对，以文件内容为准。
    let reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    Ok((decoder, orientation))
}

/// 转正之后的宽和高。
fn read_size(path: &Path) -> Result<(u32, u32), String> {
    let (decoder, orientation) = open(path).map_err(|error| error.to_string())?;
    let (width, height) = decoder.dimensions();
    let is_turned = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Ok(if is_turned {
        (height, width)
    } else {
        (width, height)
    })
}

pub(super) fn decode(path: &Path) -> Result<DynamicImage, String> {
    let load = || {
        let (decoder, orientation) = open(path)?;
        let mut picture = DynamicImage::from_decoder(decoder)?;
        picture.apply_orientation(orientation);
        Ok(picture)
    };
    load().map_err(|error: image::ImageError| error.to_string())
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/picture.rs"]
mod tests;
