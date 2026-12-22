//! 把文字拆成字素（看起来的一个字）。

use unicode_segmentation::UnicodeSegmentation;

/// 和 `graphemes(true)` 结果一样，但代码里最常见的普通字符不用查表，很长的行也拆得快。
pub fn graphemes(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let bytes = rest.as_bytes();
        let len = match simple_len(bytes) {
            // 后面也是普通字符，才能肯定没有东西和它合在一起。
            Some(len) if len == bytes.len() || simple_len(&bytes[len..]).is_some() => len,
            _ => rest.graphemes(true).next()?.len(),
        };
        let (grapheme, after) = rest.split_at(len);
        rest = after;
        Some(grapheme)
    })
}

/// 开头的字符从不和别的字符合在一起时，它占几个字节：可见的 ASCII，或者 U+4000 到 U+9FFF 的汉字。
fn simple_len(bytes: &[u8]) -> Option<usize> {
    match bytes.first()? {
        b' '..=b'~' => Some(1),
        0xE4..=0xE9 => Some(3),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/core/grapheme.rs"]
mod tests;
