//! 用 kitty 图形协议显示图片。
//!
//! 图片只上传一次，之后靠「占位符」显示：一种特殊的字符，附加符号里写着这一格是图片的第几行
//! 第几列，前景色是图片编号，图片的透明处透出这一格的底色。它们就是普通的格子，所以滚动、
//! 被浮层盖住、tmux 里切换窗口都和文字一样，不用管图片在屏幕上的位置。

use crate::core::escape::{base64, tmux_passthrough, ImageTransport};
use crate::ui::core::image::{Image, ImageData, MAX_CELLS};
use std::fmt::Write as _;
use std::io::{self, Write};

pub(super) const PLACEHOLDER: char = '\u{10EEEE}';
/// 同时留在终端里的图片数，超过就覆盖最久没用的。编号写在 256 色的颜色号里，不能超过 255。
const MAX_IMAGES: usize = 200;
/// 协议规定每段数据最多这么长。
const CHUNK: usize = 4096;

pub(super) struct ImageStore {
    transport: ImageTransport,
    /// 图片编号的最高字节。同一个终端窗口里可能还有别的程序，或另一个 tmux 窗格里的 nekode
    /// 在用图片，靠它错开。
    namespace: u8,
    slots: Vec<Slot>,
    /// 用过的最大编号，退出时要一直删到它。
    highest: u8,
    frame: u64,
}

struct Slot {
    image: u64,
    last_used: u64,
}

impl ImageStore {
    pub(super) fn new(transport: ImageTransport) -> Self {
        Self {
            transport,
            namespace: (std::process::id() % 254) as u8 + 1,
            slots: Vec::new(),
            highest: 0,
            frame: 0,
        }
    }

    pub(super) fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// 清屏可能把终端里的图片一起清掉，之后要重新上传，编号从头开始。
    pub(super) fn forget_uploads(&mut self) {
        self.slots.clear();
    }

    /// 确保图片已经在终端里，返回它在前景色里的编号；放不下时返回 `None`。
    pub(super) fn upload(&mut self, image: &Image, out: &mut impl Write) -> io::Result<Option<u8>> {
        let last_used = self.frame;
        let found = self.slots.iter().position(|slot| slot.image == image.id());
        if let Some(index) = found {
            self.slots[index].last_used = last_used;
            return Ok(Some(index as u8 + 1));
        }

        let slot = Slot {
            image: image.id(),
            last_used,
        };
        let index = if self.slots.len() < MAX_IMAGES {
            self.slots.push(slot);
            self.slots.len() - 1
        } else {
            let unused = self.slots.iter().enumerate();
            let unused = unused.filter(|(_, slot)| slot.last_used < last_used);
            let Some((index, _)) = unused.min_by_key(|(_, slot)| slot.last_used) else {
                return Ok(None);
            };
            self.slots[index] = slot;
            index
        };
        let number = index as u8 + 1;
        self.highest = self.highest.max(number);
        self.send_image(number, image, out)?;
        Ok(Some(number))
    }

    fn send_image(&self, number: u8, image: &Image, out: &mut impl Write) -> io::Result<()> {
        let ImageData::Rgba {
            width,
            height,
            zlib,
        } = image.data();
        // a=T,U=1：上传并登记为由占位符显示；q=2：出错也不要回应，回应会被当成按键。
        // p=1：登记的编号。Ghostty 在同一编号换图时不删旧的登记，不写明就会多出一条，
        // 显示时可能按旧图的行列数去裁新图，看到的是一片空白。
        let id = self.full_id(number);
        let (cols, rows) = (image.cols, image.rows);
        let mut keys =
            format!("a=T,U=1,q=2,t=d,f=32,o=z,i={id},p=1,s={width},v={height},c={cols},r={rows},");
        let payload = base64(zlib);
        let mut chunks = payload.as_bytes().chunks(CHUNK).peekable();
        while let Some(chunk) = chunks.next() {
            let more = u8::from(chunks.peek().is_some());
            let mut sequence = format!("\x1b_G{keys}m={more};");
            sequence.push_str(std::str::from_utf8(chunk).expect("base64 is ASCII"));
            sequence.push_str("\x1b\\");
            self.send(&sequence, out)?;
            keys = "q=2,".to_string();
        }
        Ok(())
    }

    /// 退出前删掉上传过的图片，不留在终端的内存里。
    pub(super) fn delete_all(&mut self, out: &mut impl Write) -> io::Result<()> {
        for number in 1..=self.highest {
            let id = self.full_id(number);
            self.send(&format!("\x1b_Ga=d,d=I,q=2,i={id}\x1b\\"), out)?;
        }
        self.slots.clear();
        self.highest = 0;
        Ok(())
    }

    fn send(&self, sequence: &str, out: &mut impl Write) -> io::Result<()> {
        match self.transport {
            ImageTransport::Direct => out.write_all(sequence.as_bytes()),
            ImageTransport::TmuxPassthrough => out.write_all(tmux_passthrough(sequence).as_bytes()),
        }
    }

    fn full_id(&self, number: u8) -> u32 {
        u32::from(self.namespace) << 24 | u32::from(number)
    }

    /// 显示图片第 `row` 行第 `col` 列的占位符；超出协议能表示的范围时返回 `None`。
    pub(super) fn placeholder(&self, row: u16, col: u16) -> Option<String> {
        let mut symbol = String::from(PLACEHOLDER);
        for number in [row, col, self.namespace.into()] {
            let mark = DIACRITICS.get(number as usize)?;
            symbol.write_char(char::from_u32(*mark)?).ok()?;
        }
        Some(symbol)
    }
}

/// 第 n 个附加符号表示数字 n。顺序由协议规定，见 kitty 的 rowcolumn-diacritics.txt。
#[rustfmt::skip]
const DIACRITICS: [u32; MAX_CELLS as usize] = [
    0x0305, 0x030d, 0x030e, 0x0310, 0x0312, 0x033d, 0x033e, 0x033f,
    0x0346, 0x034a, 0x034b, 0x034c, 0x0350, 0x0351, 0x0352, 0x0357,
    0x035b, 0x0363, 0x0364, 0x0365, 0x0366, 0x0367, 0x0368, 0x0369,
    0x036a, 0x036b, 0x036c, 0x036d, 0x036e, 0x036f, 0x0483, 0x0484,
    0x0485, 0x0486, 0x0487, 0x0592, 0x0593, 0x0594, 0x0595, 0x0597,
    0x0598, 0x0599, 0x059c, 0x059d, 0x059e, 0x059f, 0x05a0, 0x05a1,
    0x05a8, 0x05a9, 0x05ab, 0x05ac, 0x05af, 0x05c4, 0x0610, 0x0611,
    0x0612, 0x0613, 0x0614, 0x0615, 0x0616, 0x0617, 0x0657, 0x0658,
    0x0659, 0x065a, 0x065b, 0x065d, 0x065e, 0x06d6, 0x06d7, 0x06d8,
    0x06d9, 0x06da, 0x06db, 0x06dc, 0x06df, 0x06e0, 0x06e1, 0x06e2,
    0x06e4, 0x06e7, 0x06e8, 0x06eb, 0x06ec, 0x0730, 0x0732, 0x0733,
    0x0735, 0x0736, 0x073a, 0x073d, 0x073f, 0x0740, 0x0741, 0x0743,
    0x0745, 0x0747, 0x0749, 0x074a, 0x07eb, 0x07ec, 0x07ed, 0x07ee,
    0x07ef, 0x07f0, 0x07f1, 0x07f3, 0x0816, 0x0817, 0x0818, 0x0819,
    0x081b, 0x081c, 0x081d, 0x081e, 0x081f, 0x0820, 0x0821, 0x0822,
    0x0823, 0x0825, 0x0826, 0x0827, 0x0829, 0x082a, 0x082b, 0x082c,
    0x082d, 0x0951, 0x0953, 0x0954, 0x0f82, 0x0f83, 0x0f86, 0x0f87,
    0x135d, 0x135e, 0x135f, 0x17dd, 0x193a, 0x1a17, 0x1a75, 0x1a76,
    0x1a77, 0x1a78, 0x1a79, 0x1a7a, 0x1a7b, 0x1a7c, 0x1b6b, 0x1b6d,
    0x1b6e, 0x1b6f, 0x1b70, 0x1b71, 0x1b72, 0x1b73, 0x1cd0, 0x1cd1,
    0x1cd2, 0x1cda, 0x1cdb, 0x1ce0, 0x1dc0, 0x1dc1, 0x1dc3, 0x1dc4,
    0x1dc5, 0x1dc6, 0x1dc7, 0x1dc8, 0x1dc9, 0x1dcb, 0x1dcc, 0x1dd1,
    0x1dd2, 0x1dd3, 0x1dd4, 0x1dd5, 0x1dd6, 0x1dd7, 0x1dd8, 0x1dd9,
    0x1dda, 0x1ddb, 0x1ddc, 0x1ddd, 0x1dde, 0x1ddf, 0x1de0, 0x1de1,
    0x1de2, 0x1de3, 0x1de4, 0x1de5, 0x1de6, 0x1dfe, 0x20d0, 0x20d1,
    0x20d4, 0x20d5, 0x20d6, 0x20d7, 0x20db, 0x20dc, 0x20e1, 0x20e7,
    0x20e9, 0x20f0, 0x2cef, 0x2cf0, 0x2cf1, 0x2de0, 0x2de1, 0x2de2,
    0x2de3, 0x2de4, 0x2de5, 0x2de6, 0x2de7, 0x2de8, 0x2de9, 0x2dea,
    0x2deb, 0x2dec, 0x2ded, 0x2dee, 0x2def, 0x2df0, 0x2df1, 0x2df2,
    0x2df3, 0x2df4, 0x2df5, 0x2df6, 0x2df7, 0x2df8, 0x2df9, 0x2dfa,
    0x2dfb, 0x2dfc, 0x2dfd, 0x2dfe, 0x2dff, 0xa66f, 0xa67c, 0xa67d,
    0xa6f0, 0xa6f1, 0xa8e0, 0xa8e1, 0xa8e2, 0xa8e3, 0xa8e4, 0xa8e5,
    0xa8e6, 0xa8e7, 0xa8e8, 0xa8e9, 0xa8ea, 0xa8eb, 0xa8ec, 0xa8ed,
    0xa8ee, 0xa8ef, 0xa8f0, 0xa8f1, 0xaab0, 0xaab2, 0xaab3, 0xaab7,
    0xaab8, 0xaabe, 0xaabf, 0xaac1, 0xfe20, 0xfe21, 0xfe22, 0xfe23,
    0xfe24, 0xfe25, 0xfe26, 0x10a0f, 0x10a38, 0x1d185, 0x1d186, 0x1d187,
    0x1d188, 0x1d189, 0x1d1aa, 0x1d1ab, 0x1d1ac, 0x1d1ad, 0x1d242, 0x1d243,
    0x1d244,
];

#[cfg(test)]
#[path = "../../../tests/unit/ui/backend/graphics.rs"]
mod tests;
