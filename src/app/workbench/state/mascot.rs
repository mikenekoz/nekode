//! 启动页上的看板娘：设置里指定的图片，在后台画成像素画，好了再显示。没指定就没有。
//! 画好的存到磁盘上，图片和窗口大小没变就直接用。

use super::picture::{decode, LoadedPicture};
use super::Background;
use crate::core::wakeup::WakeupSender;
use crate::kernel::services::adapters::DiskCache;
use crate::views::{pixel_art, Picture, ART_VERSION};
use image::{ImageFormat, RgbaImage};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::path::PathBuf;
use tokio::runtime::Handle;

/// 设置里的写法是图片路径；留空或者写 `none` 就不显示。
pub(in crate::app::workbench) fn picture_path(setting: &str) -> Option<PathBuf> {
    let path = Some(setting.trim()).filter(|path| !matches!(*path, "" | "none"))?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let in_home = path.strip_prefix("~/").zip(home);
    Some(in_home.map_or_else(|| path.into(), |(rest, home)| home.join(rest)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MascotKey {
    path: PathBuf,
    space: (u16, u16),
    cell_pixels: Option<(u16, u16)>,
}

impl MascotKey {
    fn draw(&self, cache: Option<&DiskCache>) -> LoadedPicture {
        let art = self.art(cache)?;
        Ok(Picture::from_pixel_art(&art, self.space, self.cell_pixels))
    }

    fn art(&self, cache: Option<&DiskCache>) -> Result<RgbaImage, String> {
        let content = std::fs::read(&self.path).map_err(|error| error.to_string())?;
        let mut hasher = DefaultHasher::new();
        (ART_VERSION, self.space, self.cell_pixels, content).hash(&mut hasher);
        let hash = hasher.finish();
        // 存的文件坏了就当没有，重画。
        let saved = cache.and_then(|cache| cache.get(hash));
        if let Some(art) = saved.and_then(|png| image::load_from_memory(&png).ok()) {
            return Ok(art.into_rgba8());
        }
        let art = pixel_art(decode(&self.path)?, self.space, self.cell_pixels);
        let mut png = Cursor::new(Vec::new());
        if let Some(cache) = cache.filter(|_| art.write_to(&mut png, ImageFormat::Png).is_ok()) {
            cache.put(hash, png.get_ref());
        }
        Ok(art)
    }
}

pub(in crate::app::workbench) struct MascotState {
    path: Option<PathBuf>,
    /// 没有就每次都重画。
    cache: Option<DiskCache>,
    /// 正在打开文件，启动页马上就看不到了，先不画：画一张要占几十 MB 内存。
    is_on_hold: bool,
    /// `None` 表示还在画。
    current: Option<(MascotKey, Option<LoadedPicture>)>,
    background: Background<(MascotKey, LoadedPicture)>,
}

impl MascotState {
    pub(in crate::app::workbench) fn new(
        cache: Option<DiskCache>,
        executor: Handle,
        wakeup: Option<WakeupSender>,
    ) -> Self {
        Self {
            path: None,
            cache,
            is_on_hold: false,
            current: None,
            background: Background::new(executor, wakeup),
        }
    }

    pub(in crate::app::workbench) fn set_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
        // 同一个路径下的图可能换过，重新读。
        self.current = None;
    }

    pub(in crate::app::workbench) fn hold(&mut self, is_on_hold: bool) {
        self.is_on_hold = is_on_hold;
    }

    pub(in crate::app::workbench) fn is_set(&self) -> bool {
        self.path.is_some()
    }

    #[cfg(test)]
    pub(in crate::app::workbench) fn is_drawing(&self) -> bool {
        matches!(self.current, Some((_, None)))
    }

    /// 放进 `space`（列数、行数）以内的像素画；还没画好时返回 `None`。
    pub(in crate::app::workbench) fn get(
        &mut self,
        space: (u16, u16),
        cell_pixels: Option<(u16, u16)>,
    ) -> Option<&LoadedPicture> {
        let key = MascotKey {
            path: self.path.clone()?,
            space,
            cell_pixels,
        };
        if self.current.as_ref().is_none_or(|(known, _)| *known != key) {
            if self.is_on_hold {
                return None;
            }
            self.current = Some((key.clone(), None));
            let cache = self.cache.clone();
            self.background.spawn(move || {
                let picture = key.draw(cache.as_ref());
                (key, picture)
            });
        }
        self.current.as_ref()?.1.as_ref()
    }

    /// 收下画好的图。返回要不要重画。
    pub(in crate::app::workbench) fn poll(&mut self) -> bool {
        let mut changed = false;
        for (key, picture) in self.background.finished() {
            if let Some((_, slot)) = self.current.as_mut().filter(|(known, _)| *known == key) {
                *slot = Some(picture);
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/mascot.rs"]
mod tests;
