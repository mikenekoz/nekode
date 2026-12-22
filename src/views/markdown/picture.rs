//! 自己占一行的图片：`![说明](地址)`，或者 HTML 的 `<img src="地址">`。

use super::inline;
use crate::views::doc::{DocLine, DocSpanKind};
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownPicture {
    pub row: usize,
    /// 说明文字在行内的字节范围。
    alt: Range<usize>,
    target: String,
}

impl MarkdownPicture {
    pub(super) fn parse(row: usize, line: &str) -> Option<Self> {
        let (alt, target) = markdown(line).or_else(|| html(line))?;
        let target = decode_percent(target);
        (!target.is_empty()).then_some(Self { row, alt, target })
    }

    /// 图片在磁盘上的位置，相对路径从 `dir` 算起。网上的图片没有。
    pub fn path(&self, dir: &Path) -> Option<PathBuf> {
        (!self.is_online()).then(|| dir.join(&self.target))
    }

    fn is_online(&self) -> bool {
        self.target.contains("://") || self.target.starts_with("data:")
    }

    /// 图片上面的一行说明，没有写就用文件名。
    pub(super) fn render(&self, line: &mut DocLine, source: &str) {
        line.copy(source, self.alt.clone());
        if self.alt.is_empty() {
            let name = self.target.rsplit('/').next().unwrap_or_default();
            line.decorate(name, 0);
        }
        if self.is_online() {
            line.decorate(" (online picture, not shown)", source.len());
        }
        line.mark(0, DocSpanKind::Quote);
    }
}

type AltAndTarget<'a> = (Range<usize>, &'a str);

fn markdown(line: &str) -> Option<AltAndTarget<'_>> {
    let text = line.trim_end();
    let start = text.len() - text.trim_start().len();
    let (alt, target, end) = inline::picture(text, start)?;
    if end < text.len() {
        return None;
    }
    // 地址后面可以跟着一个标题：`(a.png "标题")`。
    let target = text[target].trim();
    let target = target.split_once(" \"").map_or(target, |(path, _)| path);
    let target = target.trim_start_matches('<').trim_end_matches('>');
    Some((alt, target.trim()))
}

/// 一行里只有标签，其中正好一个是图片，比如 `<p align="center"><img src="a.png"></p>`。
fn html(line: &str) -> Option<AltAndTarget<'_>> {
    let mut rest = line.trim();
    while let Some(tag) = rest.strip_prefix('<') {
        rest = tag[tag.find('>')? + 1..].trim_start();
    }
    if !rest.is_empty() || line.matches("<img ").count() != 1 {
        return None;
    }
    let tag = line.find("<img ")?;
    let tag = tag..tag + line[tag..].find('>')?;
    let attribute = |name: &str| {
        let start = tag.start + line[tag.clone()].find(name)? + name.len();
        let end = start + line[start..tag.end].find('"')?;
        Some(start..end)
    };
    let alt = attribute(" alt=\"").unwrap_or(0..0);
    Some((alt, &line[attribute(" src=\"")?]))
}

/// 把 `%20` 这样的写法换回原来的字。不成对的原样留下。
fn decode_percent(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let digits = after.get(..2).filter(|_| byte == b'%');
        let digits = digits.and_then(|digits| std::str::from_utf8(digits).ok());
        let decoded = digits.and_then(|digits| u8::from_str_radix(digits, 16).ok());
        bytes.push(decoded.unwrap_or(byte));
        rest = if decoded.is_some() {
            &after[2..]
        } else {
            after
        };
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_string())
}
