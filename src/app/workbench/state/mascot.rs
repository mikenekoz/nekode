//! 启动页上的图片：自带的角色，或者设置里指定的图。在后台画成像素画，好了再显示。
//! 画好的存到磁盘上，图片和窗口大小没变就直接用。

use super::picture::{decode, LoadedPicture};
use super::Background;
use crate::core::color::Rgb;
use crate::core::wakeup::WakeupSender;
use crate::kernel::services::adapters::DiskCache;
use crate::views::{pixel_art, Picture, ART_VERSION};
use image::{DynamicImage, ImageFormat, RgbaImage};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::path::PathBuf;
use tokio::runtime::Handle;

/// 自带角色的底图，跟随主题色的部分是黑的。
const BASE: &[u8] = include_bytes!("../../../../assets/mascot.png");
/// 每个像素里主题色占多少。
const ACCENT: &[u8] = include_bytes!("../../../../assets/mascot-accent.png");

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::app::workbench) enum MascotSource {
    #[default]
    BuiltIn,
    File(PathBuf),
    Hidden,
}

impl MascotSource {
    /// 设置里的写法：留空是自带的，`none` 是不显示，其余是图片路径。
    pub(in crate::app::workbench) fn parse(setting: &str) -> Self {
        match setting.trim() {
            "" => Self::BuiltIn,
            "none" => Self::Hidden,
            path => {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                let in_home = path.strip_prefix("~/").zip(home);
                Self::File(in_home.map_or_else(|| path.into(), |(rest, home)| home.join(rest)))
            }
        }
    }

    fn load(&self, accent: Rgb) -> Result<DynamicImage, String> {
        match self {
            Self::BuiltIn => tinted(accent).map_err(|error| error.to_string()),
            Self::File(path) => decode(path),
            Self::Hidden => Err("hidden".to_string()),
        }
    }

    /// [`Self::load`] 的结果取决于哪些内容，就把哪些算进去。
    fn hash_content(&self, accent: Rgb, hasher: &mut DefaultHasher) -> std::io::Result<()> {
        match self {
            Self::BuiltIn => (BASE, ACCENT, accent).hash(hasher),
            Self::File(path) => std::fs::read(path)?.hash(hasher),
            Self::Hidden => {}
        }
        Ok(())
    }
}

/// 自带的角色，发梢、眼睛和发夹染成 `accent`。
fn tinted((red, green, blue): Rgb) -> image::ImageResult<DynamicImage> {
    let mut picture = image::load_from_memory(BASE)?.to_rgba8();
    let share = image::load_from_memory(ACCENT)?.to_luma8();
    for (pixel, share) in picture.pixels_mut().zip(share.pixels()) {
        for (channel, accent) in pixel.0.iter_mut().zip([red, green, blue]) {
            let added = u16::from(share[0]) * u16::from(accent) / 255;
            *channel = channel.saturating_add(added as u8);
        }
    }
    Ok(picture.into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MascotKey {
    source: MascotSource,
    accent: Rgb,
    space: (u16, u16),
    cell_pixels: Option<(u16, u16)>,
}

impl MascotKey {
    fn draw(&self, cache: Option<&DiskCache>) -> LoadedPicture {
        let art = self.art(cache)?;
        Ok(Picture::from_pixel_art(&art, self.space, self.cell_pixels))
    }

    fn art(&self, cache: Option<&DiskCache>) -> Result<RgbaImage, String> {
        let mut hasher = DefaultHasher::new();
        (ART_VERSION, self.space, self.cell_pixels).hash(&mut hasher);
        let hashed = self.source.hash_content(self.accent, &mut hasher);
        hashed.map_err(|error| error.to_string())?;
        let hash = hasher.finish();
        // 存的文件坏了就当没有，重画。
        let saved = cache.and_then(|cache| cache.get(hash));
        if let Some(art) = saved.and_then(|png| image::load_from_memory(&png).ok()) {
            return Ok(art.into_rgba8());
        }
        let source = self.source.load(self.accent)?;
        let art = pixel_art(source, self.space, self.cell_pixels);
        let mut png = Cursor::new(Vec::new());
        if let Some(cache) = cache.filter(|_| art.write_to(&mut png, ImageFormat::Png).is_ok()) {
            cache.put(hash, png.get_ref());
        }
        Ok(art)
    }
}

pub(in crate::app::workbench) struct MascotState {
    source: MascotSource,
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
            source: MascotSource::default(),
            cache,
            is_on_hold: false,
            current: None,
            background: Background::new(executor, wakeup),
        }
    }

    pub(in crate::app::workbench) fn set_source(&mut self, source: MascotSource) {
        self.source = source;
        // 同一个路径下的图可能换过，重新读。
        self.current = None;
    }

    pub(in crate::app::workbench) fn hold(&mut self, is_on_hold: bool) {
        self.is_on_hold = is_on_hold;
    }

    pub(in crate::app::workbench) fn is_hidden(&self) -> bool {
        self.source == MascotSource::Hidden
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
        accent: Rgb,
    ) -> Option<&LoadedPicture> {
        let key = MascotKey {
            source: self.source.clone(),
            accent,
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
