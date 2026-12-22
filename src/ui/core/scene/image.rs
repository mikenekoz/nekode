//! 画到终端格子里的图片。

use std::sync::atomic::{AtomicU64, Ordering};

/// 图片最多占几列几行：终端的协议只能给这么多行列编号。
pub const MAX_CELLS: u16 = 297;

/// 占 `cols` × `rows` 个格子的图片。内容不变，要换内容就换一张。
#[derive(Debug)]
pub struct Image {
    id: u64,
    pub cols: u16,
    pub rows: u16,
    data: ImageData,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImageData {
    /// zlib 压缩过的像素，每个像素依次是红、绿、蓝、不透明度。
    Rgba {
        width: u32,
        height: u32,
        zlib: Vec<u8>,
    },
}

impl Image {
    pub fn from_rgba(cols: u16, rows: u16, (width, height): (u32, u32), pixels: &[u8]) -> Self {
        // 界面上的图大片同色，最快的一档就能压得很小。
        const FASTEST: u8 = 1;
        let zlib = miniz_oxide::deflate::compress_to_vec_zlib(pixels, FASTEST);
        Self::new(
            cols,
            rows,
            ImageData::Rgba {
                width,
                height,
                zlib,
            },
        )
    }

    fn new(cols: u16, rows: u16, data: ImageData) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            cols,
            rows,
            data,
        }
    }

    /// 每张图都不同，用来认出已经传给终端的图。
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn data(&self) -> &ImageData {
        &self.data
    }

    pub fn looks_like(&self, other: &Self) -> bool {
        (self.cols, self.rows, &self.data) == (other.cols, other.rows, &other.data)
    }
}
