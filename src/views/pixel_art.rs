//! 把图片变成像素画。
//!
//! 直接缩小会把描边和高光糊成灰色。这里每个大像素从原图对应的一小块里选一种颜色，不做平均：
//! 1. 四周是纯色背景就抠掉，再裁到有内容的地方
//! 2. 从整张图里选出几十种颜色
//! 3. 每一块投票选色，和周围反差大的颜色票更重，细线和高光才留得下来
//! 4. 抹掉零星的杂点，去掉飘在外面的碎块

use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};
use rustc_hash::FxHashMap;

/// 每个大像素的每条边取这么多个样。原图没那么细时取少一点，快一倍，看不出差别。
const SAMPLES: std::ops::RangeInclusive<u32> = 4..=6;
/// 和背景色差不到这么多就算背景。浅肤色和浅色背景只差 0.05 左右，不能再大。
const BACKGROUND_TOLERANCE: f32 = 0.03;
/// 背景里的渐变和条纹，和最多的那种颜色最多差这么多。
const BACKGROUND_SPREAD: f32 = 0.04;
/// 过渡色最多有几个像素宽。
const FRINGE: u32 = 3;
/// 四边至少有这么多是背景色才抠，否则当成照片，整张保留。
const MIN_BACKGROUND_SHARE: f32 = 0.35;
/// 反差大的颜色多得多少票。
const CONTRAST_BOOST: f32 = 9.0;
/// 杂点和周围的色差超过这么多就是细节（比如眼睛的高光），留着。
const DETAIL: f32 = 0.16;
/// 和主体不相连、又不到整个图案这么多分之一的，是没抠干净的碎块。
const SCRAP_SHARE: usize = 5000;

/// Oklab 颜色。在这里算出来的色差和人眼看到的差不多。
type Lab = [f32; 3];

fn to_lab(&Rgba([r, g, b, _]): &Rgba<u8>) -> Lab {
    let linear = |channel: u8| {
        let c = f32::from(channel) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (linear(r), linear(g), linear(b));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn to_rgba([l, a, b]: Lab) -> Rgba<u8> {
    let cube = |x: f32| x * x * x;
    let long = cube(l + 0.396_337_78 * a + 0.215_803_76 * b);
    let medium = cube(l - 0.105_561_346 * a - 0.063_854_17 * b);
    let short = cube(l - 0.089_484_18 * a - 1.291_485_5 * b);
    let channel = |c: f32| {
        let c = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (c * 255.0).round().clamp(0.0, 255.0) as u8
    };
    Rgba([
        channel(4.076_741_7 * long - 3.307_711_6 * medium + 0.230_969_94 * short),
        channel(-1.268_438 * long + 2.609_757_4 * medium - 0.341_319_38 * short),
        channel(-0.004_196_086_3 * long - 0.703_418_6 * medium + 1.707_614_7 * short),
        255,
    ])
}

fn distance_squared(a: Lab, b: Lab) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn distance(a: Lab, b: Lab) -> f32 {
    distance_squared(a, b).sqrt()
}

/// 把相近的颜色归到一起，返回每一堆的平均颜色和像素数。
fn histogram(colors: impl Iterator<Item = Lab>, step: f32) -> Vec<(Lab, f32)> {
    let mut bins: FxHashMap<[i16; 3], (Lab, f32)> = FxHashMap::default();
    for color in colors {
        let bin = color.map(|c| (c / step).round() as i16);
        let (sum, count) = bins.entry(bin).or_default();
        for (sum, c) in sum.iter_mut().zip(color) {
            *sum += c;
        }
        *count += 1.0;
    }
    let mut bins: Vec<_> = bins.into_iter().collect();
    // 哈希表的顺序不固定，排好序结果才每次一样。
    bins.sort_by_key(|(bin, _)| *bin);
    bins.into_iter()
        .map(|(_, (sum, count))| (sum.map(|c| c / count), count))
        .collect()
}

/// 四边上最多的颜色，连同和它相近的几种（背景常有渐变和条纹）。
fn background_colors(pixels: &RgbaImage) -> Vec<Lab> {
    let (w, h) = pixels.dimensions();
    let rows = [0, h - 1]
        .into_iter()
        .flat_map(|y| (0..w).map(move |x| (x, y)));
    let columns = [0, w - 1]
        .into_iter()
        .flat_map(|x| (0..h).map(move |y| (x, y)));
    let edge = rows
        .chain(columns)
        .map(|(x, y)| to_lab(pixels.get_pixel(x, y)));
    let bins = histogram(edge, 0.03);
    let total: f32 = bins.iter().map(|(_, count)| count).sum();
    let Some(&(main, _)) = bins.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return Vec::new();
    };
    let near: Vec<_> = bins
        .into_iter()
        .filter(|(color, count)| {
            distance(*color, main) < BACKGROUND_SPREAD && count / total > 0.004
        })
        .collect();
    let share = near.iter().map(|(_, count)| count).sum::<f32>() / total;
    if share < MIN_BACKGROUND_SHARE {
        return Vec::new();
    }
    near.into_iter().map(|(color, _)| color).collect()
}

/// 把背景变成透明。从四边往里漫延，画里面的同色部分不受影响；四面被围住的大块背景也抠掉。
fn cut_background(pixels: &mut RgbaImage) {
    if pixels.pixels().any(|p| p[3] < 128) {
        return;
    }
    let background = background_colors(pixels);
    if background.is_empty() {
        return;
    }
    let (w, h) = pixels.dimensions();
    let off: Vec<f32> = pixels
        .pixels()
        .map(|p| {
            let color = to_lab(p);
            let distances = background.iter().map(|&b| distance_squared(color, b));
            distances.fold(f32::MAX, f32::min).sqrt()
        })
        .collect();
    let mut seen = vec![false; off.len()];
    let min_hole = off.len() / 400;
    for start in 0..off.len() {
        if seen[start] || off[start] >= BACKGROUND_TOLERANCE {
            continue;
        }
        seen[start] = true;
        let mut region = vec![start];
        let mut touches_edge = false;
        let mut next = 0;
        while let Some(&index) = region.get(next) {
            next += 1;
            let (x, y) = (index as u32 % w, index as u32 / w);
            touches_edge |= x == 0 || y == 0 || x == w - 1 || y == h - 1;
            let neighbors = [
                (x > 0).then(|| index - 1),
                (x + 1 < w).then(|| index + 1),
                (y > 0).then(|| index - w as usize),
                (y + 1 < h).then(|| index + w as usize),
            ];
            for neighbor in neighbors.into_iter().flatten() {
                if !seen[neighbor] && off[neighbor] < BACKGROUND_TOLERANCE {
                    seen[neighbor] = true;
                    region.push(neighbor);
                }
            }
        }
        let average = region.iter().map(|&i| off[i]).sum::<f32>() / region.len() as f32;
        let is_hole = region.len() > min_hole && average < BACKGROUND_TOLERANCE / 2.0;
        if touches_edge || is_hole {
            for index in region {
                pixels.get_pixel_mut(index as u32 % w, index as u32 / w)[3] = 0;
            }
        }
    }
    for _ in 0..FRINGE {
        trim_fringe(pixels, &off);
    }
}

/// 描边和背景之间有一圈过渡色，留着就是一圈白点。`off` 是每个像素和背景的色差：
/// 挨着背景、又明显比旁边的像素更接近背景的，就是过渡色。
fn trim_fringe(pixels: &mut RgbaImage, off: &[f32]) {
    let (w, h) = pixels.dimensions();
    let near = |x: u32, y: u32, reach: u32| {
        let rows = y.saturating_sub(reach)..(y + reach + 1).min(h);
        rows.flat_map(move |ny| {
            (x.saturating_sub(reach)..(x + reach + 1).min(w)).map(move |nx| (nx, ny))
        })
    };
    let is_visible = |x: u32, y: u32| pixels.get_pixel(x, y)[3] > 0;
    let fringe: Vec<(u32, u32)> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| is_visible(x, y) && near(x, y, 1).any(|(nx, ny)| !is_visible(nx, ny)))
        .filter(|&(x, y)| {
            let inside = near(x, y, 2).filter(|&(nx, ny)| is_visible(nx, ny));
            let most = inside.map(|(nx, ny)| off[(ny * w + nx) as usize]);
            off[(y * w + x) as usize] < 0.6 * most.fold(0.0, f32::max)
        })
        .collect();
    for (x, y) in fringe {
        pixels.get_pixel_mut(x, y)[3] = 0;
    }
}

/// 裁掉四周全透明的部分。
fn crop_to_content(pixels: RgbaImage) -> RgbaImage {
    let visible = pixels.enumerate_pixels().filter(|(_, _, p)| p[3] >= 128);
    let bounds = visible.fold(None, |bounds, (x, y, _)| {
        let (left, top, right, bottom) = bounds.unwrap_or((x, y, x, y));
        Some((left.min(x), top.min(y), right.max(x), bottom.max(y)))
    });
    match bounds {
        Some((left, top, right, bottom)) => {
            imageops::crop_imm(&pixels, left, top, right - left + 1, bottom - top + 1).to_image()
        }
        None => pixels,
    }
}

/// 选出最能代表整张图的 `count` 种颜色（k-means）。
fn choose_palette(colors: impl Iterator<Item = Lab>, count: usize) -> Vec<Lab> {
    // 面积开方再比，小块的鲜艳颜色才分得到名额。
    let bins: Vec<(Lab, f32)> = histogram(colors, 0.02)
        .into_iter()
        .map(|(color, count)| (color, count.sqrt()))
        .collect();
    let Some(&(first, _)) = bins.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
        return Vec::new();
    };
    let mut palette = vec![first];
    let mut nearest: Vec<f32> = bins.iter().map(|b| distance_squared(b.0, first)).collect();
    while palette.len() < count {
        let score = |i: usize| nearest[i] * bins[i].1;
        let Some(next) = (0..bins.len()).max_by(|&a, &b| score(a).total_cmp(&score(b))) else {
            break;
        };
        if nearest[next] < 0.0002 {
            break;
        }
        palette.push(bins[next].0);
        for (near, bin) in nearest.iter_mut().zip(&bins) {
            *near = near.min(distance_squared(bin.0, bins[next].0));
        }
    }
    for _ in 0..12 {
        let mut sums = vec![([0.0; 3], 0.0); palette.len()];
        for &(color, weight) in &bins {
            let (sum, total) = &mut sums[closest(&palette, color)];
            for (sum, c) in sum.iter_mut().zip(color) {
                *sum += c * weight;
            }
            *total += weight;
        }
        for (color, (sum, total)) in palette.iter_mut().zip(sums) {
            if total > 0.0 {
                *color = sum.map(|c| c / total);
            }
        }
    }
    palette
}

fn closest(palette: &[Lab], color: Lab) -> usize {
    let distances = palette.iter().map(|&p| distance_squared(p, color));
    let nearest = distances.enumerate().min_by(|a, b| a.1.total_cmp(&b.1));
    nearest.map_or(0, |(index, _)| index)
}

/// 去掉背景、裁好边的图。
pub fn cut_out(source: RgbaImage) -> RgbaImage {
    let mut figure = source.clone();
    cut_background(&mut figure);
    let is_empty = figure.pixels().all(|p| p[3] < 128);
    // 整张都像背景，说明判断错了。
    crop_to_content(if is_empty { source } else { figure })
}

/// 画成 `width` × `height` 个大像素，最多用 `colors` 种颜色。
pub fn pixelate(source: &RgbaImage, (width, height): (u32, u32), colors: usize) -> RgbaImage {
    let detail = source.width().div_ceil(width);
    let per_dot = detail.clamp(*SAMPLES.start(), *SAMPLES.end());
    let fine = imageops::resize(
        source,
        width * per_dot,
        height * per_dot,
        FilterType::Triangle,
    );
    let labs: Vec<Option<Lab>> = fine
        .pixels()
        .map(|p| (p[3] >= 128).then(|| to_lab(p)))
        .collect();
    let palette = choose_palette(labs.iter().flatten().copied(), colors);
    let index: Vec<Option<u8>> = labs
        .iter()
        .map(|lab| lab.map(|lab| closest(&palette, lab) as u8))
        .collect();

    let samples = |x: u32, y: u32| {
        let rows = y * per_dot..(y + 1) * per_dot;
        rows.flat_map(move |sy| {
            let row = sy * width * per_dot;
            (x * per_dot..(x + 1) * per_dot).map(move |sx| (row + sx) as usize)
        })
    };
    // 每一块的平均亮度，用来判断一种颜色和周围反差大不大。
    let mut lightness = vec![None; (width * height) as usize];
    for y in 0..height {
        for x in 0..width {
            let (sum, count) = samples(x, y)
                .filter_map(|i| labs[i])
                .fold((0.0, 0.0), |(sum, count), lab| (sum + lab[0], count + 1.0));
            lightness[(y * width + x) as usize] = (count > 0.0).then(|| sum / count);
        }
    }
    let around = |x: u32, y: u32| {
        let (mut sum, mut count) = (0.0, 0.0);
        for ny in y.saturating_sub(1)..(y + 2).min(height) {
            for nx in x.saturating_sub(1)..(x + 2).min(width) {
                if let Some(l) = lightness[(ny * width + nx) as usize] {
                    sum += l;
                    count += 1.0;
                }
            }
        }
        sum / f32::max(count, 1.0)
    };

    let mut chosen: Vec<Option<u8>> = Vec::with_capacity(lightness.len());
    for y in 0..height {
        for x in 0..width {
            let around = around(x, y);
            let mut votes = vec![0.0; palette.len()];
            let mut opaque = 0;
            for color in samples(x, y).filter_map(|i| index[i]) {
                opaque += 1;
                let contrast = (palette[color as usize][0] - around).abs();
                votes[color as usize] += 1.0 + CONTRAST_BOOST * contrast;
            }
            let winner = (0..votes.len()).max_by(|&a, &b| votes[a].total_cmp(&votes[b]));
            let is_visible = opaque * 2 >= per_dot * per_dot;
            chosen.push(winner.filter(|_| is_visible).map(|w| w as u8));
        }
    }
    remove_specks(&mut chosen, width as usize, &palette);
    drop_scraps(&mut chosen, width as usize);

    let mut out = RgbaImage::new(width, height);
    for (pixel, color) in out.pixels_mut().zip(chosen) {
        if let Some(color) = color {
            *pixel = to_rgba(palette[color as usize]);
        }
    }
    out
}

/// `(x, y)` 和它周围一圈，不出边界。
fn block_around(
    (x, y): (usize, usize),
    (width, height): (usize, usize),
) -> impl Iterator<Item = (usize, usize)> {
    let rows = y.saturating_sub(1)..(y + 2).min(height);
    rows.flat_map(move |ny| (x.saturating_sub(1)..(x + 2).min(width)).map(move |nx| (nx, ny)))
}

/// 周围没有同色的像素，如果颜色也不突出，就换成周围最多的那种；孤零零飘在外面的去掉。
/// 轮廓上的零星颜色是和背景混出来的，不算细节，一律换掉。
fn remove_specks(chosen: &mut [Option<u8>], width: usize, palette: &[Lab]) {
    let before = chosen.to_vec();
    let height = before.len() / width;
    for y in 0..height {
        for x in 0..width {
            let Some(own) = before[y * width + x] else {
                continue;
            };
            let mut counts: Vec<(u8, u32)> = Vec::new();
            let mut same = 0;
            let mut is_outline = false;
            let around = block_around((x, y), (width, height));
            for (nx, ny) in around.filter(|&near| near != (x, y)) {
                let Some(color) = before[ny * width + nx] else {
                    is_outline |= nx == x || ny == y;
                    continue;
                };
                same += u32::from(color == own);
                match counts.iter_mut().find(|(known, _)| *known == color) {
                    Some((_, count)) => *count += 1,
                    None => counts.push((color, 1)),
                }
            }
            if counts.iter().map(|(_, count)| count).sum::<u32>() <= 1 {
                chosen[y * width + x] = None;
                continue;
            }
            let Some(&(common, count)) = counts.iter().max_by_key(|(_, count)| *count) else {
                continue;
            };
            let is_detail = distance(palette[own as usize], palette[common as usize]) > DETAIL;
            let is_speck = match is_outline {
                true => same <= 1 && count >= 2,
                false => same == 0 && count >= 3 && !is_detail,
            };
            if is_speck {
                chosen[y * width + x] = Some(common);
            }
        }
    }
}

/// 去掉和主体不相连的小碎块。
fn drop_scraps(chosen: &mut [Option<u8>], width: usize) {
    let size = (width, chosen.len() / width);
    let smallest = chosen.iter().flatten().count() / SCRAP_SHARE;
    let mut seen: Vec<bool> = chosen.iter().map(Option::is_none).collect();
    for start in 0..chosen.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut piece = vec![start];
        let mut next = 0;
        while let Some(&index) = piece.get(next) {
            next += 1;
            for (x, y) in block_around((index % width, index / width), size) {
                let near = y * width + x;
                if !seen[near] {
                    seen[near] = true;
                    piece.push(near);
                }
            }
        }
        if piece.len() < smallest {
            piece.into_iter().for_each(|index| chosen[index] = None);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/views/pixel_art.rs"]
mod tests;
