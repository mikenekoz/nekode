//! 图片查看器和浮层预览里的图片：在后台解码、缩放，好了再画。

use super::Background;
use crate::core::wakeup::WakeupSender;
use crate::views::Picture;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::path::{Path, PathBuf};
use tokio::runtime::Handle;

/// 最近看过的留几张，来回翻时不用重新解码。
const MAX_LOADED: usize = 6;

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

type LoadedPicture = Result<Picture, String>;

pub(in crate::app::workbench) struct PictureState {
    /// 查看器正在显示的图片。
    pub(in crate::app::workbench) viewing: Option<PathBuf>,
    /// 最近用过的排在最后；`None` 表示还在加载。
    loaded: Vec<(PictureKey, Option<LoadedPicture>)>,
    background: Background<(PictureKey, LoadedPicture)>,
}

impl PictureState {
    pub(in crate::app::workbench) fn new(executor: Handle, wakeup: Option<WakeupSender>) -> Self {
        Self {
            viewing: None,
            loaded: Vec::new(),
            background: Background::new(executor, wakeup),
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
                    let picture = decode(&key.path);
                    let picture = picture.map(|p| Picture::fit(&p, space, cell_pixels));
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
        changed
    }
}

fn decode(path: &Path) -> Result<DynamicImage, String> {
    let load = || {
        // 扩展名可能不对，以文件内容为准。
        let reader = ImageReader::open(path)?.with_guessed_format()?;
        let mut decoder = reader.into_decoder()?;
        // 手机拍的照片靠这个标记转正。
        let orientation = decoder.orientation()?;
        let mut picture = DynamicImage::from_decoder(decoder)?;
        picture.apply_orientation(orientation);
        Ok(picture)
    };
    load().map_err(|error: image::ImageError| error.to_string())
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/picture.rs"]
mod tests;
