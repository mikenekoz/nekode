//! 终端转义序列里各处共用的部分。

/// 图片数据怎么送到显示它的终端。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageTransport {
    Direct,
    /// 中间隔着 tmux，要包一层才能穿过去。
    TmuxPassthrough,
}

/// 包上这一层，tmux 就把内容原样交给外层终端（需要 `allow-passthrough on`）。
pub fn tmux_passthrough(sequence: &str) -> String {
    let doubled = sequence.replace('\x1b', "\x1b\x1b");
    format!("\x1bPtmux;{doubled}\x1b\\")
}

pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            let sextet = (bits >> (18 - 6 * i)) & 0x3f;
            let is_padding = i > chunk.len();
            out.push(if is_padding {
                '='
            } else {
                TABLE[sextet as usize] as char
            });
        }
    }
    out
}

#[cfg(test)]
#[path = "../../tests/unit/core/escape.rs"]
mod tests;
