//! 把图片变成像素画。
//!
//! 直接缩小会把描边和高光糊成灰色，每格只挑一种颜色又会让细线断成一截一截的。所以缩小时
//! 按反差加权：和周围差得越多的像素越算数，细线既留得下来，又是连着的。
//! 1. 四周是纯色背景就抠掉；已经抠过的图，清掉边上残留的旧背景。再裁到有内容的地方
//! 2. 按反差加权缩小
//! 3. 去掉零星的亮点，比如雨滴
//! 4. 只留几十种颜色，抹掉杂点和飘在外面的碎块

use image::{imageops, Rgba, RgbaImage};
use rustc_hash::FxHashMap;
use std::ops::Range;

/// 和背景色差不到这么多就算背景。浅肤色和浅色背景只差 0.05 左右，不能再大。
const BACKGROUND_TOLERANCE: f32 = 0.03;
/// 背景里的渐变和条纹，和最多的那种颜色最多差这么多。
const BACKGROUND_SPREAD: f32 = 0.04;
/// 抠过的图里残留的背景：和旧背景的色调最多差这么多，亮度暗这么多以内。
const LEFTOVER_TINT: f32 = 0.01;
const LEFTOVER_SHADE: Range<f32> = -0.015..0.15;
/// 过渡色最多有几个像素宽。
const FRINGE: u32 = 6;
/// 细得只剩一两个像素、和背景又差不到这么多的，是没抠干净的背景。
const THREAD_TOLERANCE: f32 = 0.15;
/// 四边至少有这么多是背景色才抠，否则当成照片，整张保留。
const MIN_BACKGROUND_SHARE: f32 = 0.35;
/// 周围至少这么亮，零星的亮点才去掉。眼睛的高光落在深色里，要留着。
const SPARK_GROUND: f32 = 0.33;
/// 比周围亮这么多才算亮点，和它一圈里至少有多少是平整的。先找淡的；特别亮的再单独找一遍，
/// 免得和旁边的浅色连成一片，看着像一大块高光。
const SPARKS: [(f32, f32); 2] = [(0.05, 1.0), (0.2, 0.6)];
/// 亮点一圈的颜色最多差这么多。眼白和扣子旁边有描边，颜色杂，不是亮点。
const SPARK_SPREAD: f32 = 0.1;
/// 亮点的长宽最多是整张图高度的这么多分之一。
const SPARK_SHARE: usize = 50;
/// 杂点和周围的色差超过这么多就是细节（比如眼睛的高光），留着。
const DETAIL: f32 = 0.16;
/// 和主体不相连、又不到整个图案这么多分之一的，是没抠干净的碎块。
const SCRAP_SHARE: usize = 2000;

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

/// 图已经抠过、但没抠干净时，边上半透明的像素里还混着旧背景的颜色。返回那种颜色。
///
/// 越透明越接近同一种颜色，才是混进去的；抠得干净的图，透明不透明都是图案自己的颜色。
fn leftover_background(pixels: &RgbaImage) -> Option<Lab> {
    let with_alpha = |range: Range<u8>| {
        let some = pixels.pixels().filter(move |p| range.contains(&p[3]));
        some.map(to_lab).collect::<Vec<_>>()
    };
    let (faint, solid) = (with_alpha(8..100), with_alpha(180..250));
    let bins = histogram(faint.iter().copied(), 0.04);
    let &(main, _) = bins.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let share = |colors: &[Lab]| {
        let near = colors.iter().filter(|&&color| distance(color, main) < 0.08);
        near.count() as f32 / colors.len().max(1) as f32
    };
    (share(&faint) > 0.5 && share(&solid) < share(&faint) / 2.0).then_some(main)
}

/// 已经抠过的图里，头发丝之间常留着小块的旧背景。它和背景色调一样，只会更暗。
fn cut_leftovers(pixels: &mut RgbaImage, background: Lab) {
    let width = pixels.width();
    let is_left = |p: &Rgba<u8>| {
        let color = to_lab(p);
        let darker = background[0] - color[0];
        let same_lightness = [background[0], color[1], color[2]];
        p[3] > 0
            && LEFTOVER_SHADE.contains(&darker)
            && distance(same_lightness, background) < LEFTOVER_TINT
    };
    let is_left: Vec<bool> = pixels.pixels().map(is_left).collect();
    let sizes = is_left.len() / 6000..is_left.len() / 200;
    // 灰色的描边也是这种颜色，但是很细，不能当成背景。
    let is_thick = thick(&is_left, width as usize);
    let is_leftover =
        |patch: &Vec<usize>| sizes.contains(&patch.len()) && patch.iter().any(|&i| is_thick[i]);
    let patches = pieces(&is_left, width as usize).into_iter();
    for index in patches.filter(is_leftover).flatten() {
        pixels.get_pixel_mut(index as u32 % width, index as u32 / width)[3] = 0;
    }
}

/// 把背景变成透明，连同图案边上混了背景的过渡色。
fn cut_background(pixels: &mut RgbaImage) {
    let background = if pixels.pixels().any(|p| p[3] < 128) {
        let leftover = leftover_background(pixels);
        for pixel in pixels.pixels_mut() {
            pixel[3] = if pixel[3] >= 128 { 255 } else { 0 };
        }
        Vec::from_iter(leftover)
    } else {
        background_colors(pixels)
    };
    if background.is_empty() {
        return;
    }
    let off: Vec<f32> = pixels
        .pixels()
        .map(|p| {
            let color = to_lab(p);
            let distances = background.iter().map(|&b| distance_squared(color, b));
            distances.fold(f32::MAX, f32::min).sqrt()
        })
        .collect();
    match pixels.pixels().any(|p| p[3] == 0) {
        true => cut_leftovers(pixels, background[0]),
        false => flood_background(pixels, &off),
    }
    for _ in 0..FRINGE {
        trim_fringe(pixels, &off);
    }
    drop_threads(pixels, &off);
}

/// 从四边往里漫延，画里面的同色部分不受影响；四面被围住的大块背景也抠掉。`off` 是每个像素
/// 和背景的色差。
fn flood_background(pixels: &mut RgbaImage, off: &[f32]) {
    let (w, h) = pixels.dimensions();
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

/// 去掉残留在边上的细丝：周围没有一处够厚，颜色又接近背景。`off` 同上。
fn drop_threads(pixels: &mut RgbaImage, off: &[f32]) {
    let size = (pixels.width() as usize, pixels.height() as usize);
    let is_visible: Vec<bool> = pixels.pixels().map(|p| p[3] > 0).collect();
    let is_thick = thick(&is_visible, size.0);
    let near = |index: usize| block_around((index % size.0, index / size.0), size);
    for (index, pixel) in pixels.pixels_mut().enumerate() {
        if off[index] < THREAD_TOLERANCE && !near(index).any(|(x, y)| is_thick[y * size.0 + x]) {
            pixel[3] = 0;
        }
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

/// 一条边上每个大像素盖住哪些原图像素，各盖住多少。
fn spans(pixels: u32, dots: u32) -> Vec<Vec<(u32, f32)>> {
    let step = pixels as f32 / dots as f32;
    let span = |dot: u32| {
        let (from, to) = (dot as f32 * step, (dot + 1) as f32 * step);
        let covered = from as u32..(to.ceil() as u32).min(pixels);
        let share = |p: u32| (to.min((p + 1) as f32) - from.max(p as f32)).max(0.0);
        covered.map(|p| (p, share(p))).collect()
    };
    (0..dots).map(span).collect()
}

/// 几种颜色按权重平均。
fn mix(colors: impl Iterator<Item = (Lab, f32)>) -> Option<Lab> {
    let (sum, total) = colors.fold(([0.0; 3], 0.0), |(mut sum, total), (color, weight)| {
        for (sum, c) in sum.iter_mut().zip(color) {
            *sum += c * weight;
        }
        (sum, total + weight)
    });
    (total > 0.0).then(|| sum.map(|c: f32| c / total))
}

/// 缩小成 `width` × `height` 个大像素。和周围的平均颜色差得越多的像素，占的比重越大；按色差的
/// 平方算，描边才够利落。
fn shrink(source: &RgbaImage, (width, height): (u32, u32)) -> Vec<Option<Lab>> {
    let stride = source.width();
    let (columns, rows) = (&spans(stride, width), &spans(source.height(), height));
    let pixels: Vec<(Lab, f32)> = source
        .pixels()
        .map(|p| (to_lab(p), f32::from(p[3]) / 255.0))
        .collect();
    // 每个大像素盖住的原图像素：在 `pixels` 里的位置，盖住多少。
    let covered = move |x: usize, y: usize| {
        rows[y].iter().flat_map(move |&(sy, tall)| {
            let row = columns[x].iter();
            row.map(move |&(sx, wide)| ((sy * stride + sx) as usize, wide * tall))
        })
    };
    let size = (width as usize, height as usize);
    let dots = || (0..size.1).flat_map(|y| (0..size.0).map(move |x| (x, y)));

    let average: Vec<Option<Lab>> = dots()
        .map(|(x, y)| {
            let (area, visible) = covered(x, y).fold((0.0, 0.0), |(area, visible), (at, share)| {
                (area + share, visible + share * pixels[at].1)
            });
            let colors = covered(x, y).map(|(at, share)| (pixels[at].0, share * pixels[at].1));
            mix(colors).filter(|_| visible * 2.0 >= area)
        })
        .collect();
    dots()
        .map(|(x, y)| {
            let own = average[y * size.0 + x]?;
            let near = block_around((x, y), size).filter_map(|(nx, ny)| {
                let weight = [1.0, 2.0][usize::from(nx == x)] * [1.0, 2.0][usize::from(ny == y)];
                average[ny * size.0 + nx].map(|color| (color, weight))
            });
            let around = mix(near)?;
            let colors = covered(x, y).map(|(at, share)| {
                let (color, alpha) = pixels[at];
                (color, share * alpha * distance_squared(color, around))
            });
            mix(colors).or(Some(own))
        })
        .collect()
}

/// 去掉平整的地方零星的小亮点，换成周围的颜色。原图里的雨滴缩小以后就是一粒粒白噪点。
fn remove_sparks(dots: &mut [Option<Lab>], width: usize) {
    const REACH: usize = 4;
    let size = (width, dots.len() / width);
    let at = |index: usize| (index % width, index / width);
    // 附近中等亮度的那种颜色，小亮点影响不到它。
    let ground: Vec<Option<Lab>> = (0..dots.len())
        .map(|index| {
            dots[index]?;
            let (x, y) = at(index);
            let mut near: Vec<Lab> = (y.saturating_sub(REACH)..(y + REACH + 1).min(size.1))
                .flat_map(|ny| {
                    let row = &dots[ny * width..(ny + 1) * width];
                    row[x.saturating_sub(REACH)..(x + REACH + 1).min(width)].iter()
                })
                .flatten()
                .copied()
                .collect();
            let middle = near.len() / 2;
            near.select_nth_unstable_by(middle, |a, b| a[0].total_cmp(&b[0]));
            Some(near[middle])
        })
        .collect();
    let largest = size.1 / SPARK_SHARE;
    for (contrast, flat_share) in SPARKS {
        let is_bright = |(dot, ground): (&Option<Lab>, &Option<Lab>)| {
            let lightness = dot.zip(*ground).map(|(dot, ground)| (dot[0], ground[0]));
            lightness.is_some_and(|(dot, ground)| dot - ground > contrast && ground > SPARK_GROUND)
        };
        let is_bright: Vec<bool> = dots.iter().zip(&ground).map(is_bright).collect();
        for piece in pieces(&is_bright, width) {
            let extent = |along: fn((usize, usize)) -> usize| {
                let ends = piece.iter().map(|&index| along(at(index)));
                let (low, high) =
                    ends.fold((usize::MAX, 0), |(low, high), i| (low.min(i), high.max(i)));
                high - low + 1
            };
            let Some(color) = ground[piece[0]] else {
                continue;
            };
            let around = piece
                .iter()
                .flat_map(|&index| block_around(at(index), size));
            let rim = around
                .map(|(x, y)| y * width + x)
                .filter(|&i| !is_bright[i]);
            let (flat, all) = rim.fold((0, 0), |(flat, all), i| {
                let is_flat = dots[i].is_some_and(|dot| distance(dot, color) < SPARK_SPREAD);
                (flat + usize::from(is_flat), all + 1)
            });
            if extent(|(x, _)| x).max(extent(|(_, y)| y)) <= largest
                && flat as f32 >= all as f32 * flat_share
            {
                piece.iter().for_each(|&index| dots[index] = ground[index]);
            }
        }
    }
}

/// 画成 `width` × `height` 个大像素，最多用 `colors` 种颜色。
pub fn pixelate(source: &RgbaImage, (width, height): (u32, u32), colors: usize) -> RgbaImage {
    let mut dots = shrink(source, (width, height));
    remove_sparks(&mut dots, width as usize);
    let palette = choose_palette(dots.iter().flatten().copied(), colors);
    let nearest = |color| closest(&palette, color) as u8;
    let mut chosen: Vec<Option<u8>> = dots.into_iter().map(|dot| dot.map(nearest)).collect();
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

/// 哪些格子连同周围一圈都在 `is_in` 里。
fn thick(is_in: &[bool], width: usize) -> Vec<bool> {
    let size = (width, is_in.len() / width);
    let is_thick = |index: usize| {
        block_around((index % width, index / width), size).all(|(x, y)| is_in[y * width + x])
    };
    (0..is_in.len()).map(is_thick).collect()
}

/// `is_in` 里连成一片的格子，一片一组。
fn pieces(is_in: &[bool], width: usize) -> Vec<Vec<usize>> {
    let size = (width, is_in.len() / width);
    let mut seen: Vec<bool> = is_in.iter().map(|is_in| !is_in).collect();
    let mut pieces = Vec::new();
    for start in 0..is_in.len() {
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
        pieces.push(piece);
    }
    pieces
}

/// 去掉和主体不相连的小碎块。
fn drop_scraps(chosen: &mut [Option<u8>], width: usize) {
    let is_visible: Vec<bool> = chosen.iter().map(Option::is_some).collect();
    let smallest = chosen.iter().flatten().count() / SCRAP_SHARE;
    let pieces = pieces(&is_visible, width).into_iter();
    for index in pieces.filter(|piece| piece.len() < smallest).flatten() {
        chosen[index] = None;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/views/pixel_art.rs"]
mod tests;
