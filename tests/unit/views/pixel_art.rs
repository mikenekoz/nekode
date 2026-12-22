use super::*;

const WHITE: Rgba<u8> = Rgba([250, 250, 250, 255]);
const RED: Rgba<u8> = Rgba([200, 30, 30, 255]);
const BLACK: Rgba<u8> = Rgba([10, 10, 10, 255]);

fn is_near(a: Rgba<u8>, b: Rgba<u8>) -> bool {
    a[3] == b[3] && distance(to_lab(&a), to_lab(&b)) < 0.03
}

/// `size` 见方的白底，中间是 `from..to` 的方块。
fn square_on_white(size: u32, from: u32, to: u32, color: Rgba<u8>) -> RgbaImage {
    RgbaImage::from_fn(size, size, |x, y| {
        let inside = (from..to).contains(&x) && (from..to).contains(&y);
        if inside {
            color
        } else {
            WHITE
        }
    })
}

#[test]
fn colors_survive_the_round_trip() {
    for color in [WHITE, RED, BLACK, Rgba([57, 197, 187, 255])] {
        let back = to_rgba(to_lab(&color));
        for (a, b) in back.0.into_iter().zip(color.0) {
            assert!(a.abs_diff(b) <= 1, "{color:?} became {back:?}");
        }
    }
}

#[test]
fn a_plain_background_is_cut_away() {
    let art = cut_out(square_on_white(100, 20, 60, RED));
    assert_eq!(art.dimensions(), (40, 40));
    assert!(art.pixels().all(|&p| p == RED));
}

#[test]
fn the_background_color_stays_inside_the_figure() {
    // 红框里有一小块白，比如眼睛的高光，不是背景。
    let mut source = square_on_white(200, 50, 150, RED);
    for (x, y) in (0..8).flat_map(|x| (0..8).map(move |y| (x, y))) {
        source.put_pixel(90 + x, 90 + y, WHITE);
    }
    let art = cut_out(source);
    assert_eq!(*art.get_pixel(44, 44), WHITE);
}

#[test]
fn pictures_without_a_plain_background_are_kept_whole() {
    let photo = RgbaImage::from_fn(60, 40, |x, y| Rgba([x as u8 * 4, y as u8 * 6, 90, 255]));
    assert_eq!(cut_out(photo.clone()), photo);
    let plain = RgbaImage::from_pixel(30, 30, RED);
    assert_eq!(cut_out(plain.clone()), plain);
    let empty = RgbaImage::new(5, 5);
    assert_eq!(cut_out(empty.clone()), empty);
}

#[test]
fn thin_lines_stay_dark_and_unbroken() {
    // 每个大像素宽 1.5，斜着的黑线宽 2：它总是跨在两格上，但每一行都要看得见。
    let source = RgbaImage::from_fn(150, 150, |x, y| {
        match (60 + y / 5..62 + y / 5).contains(&x) {
            true => BLACK,
            false => WHITE,
        }
    });
    let art = pixelate(&source, (100, 100), 16);
    let [black, white] = [BLACK, WHITE].map(|color| to_lab(&color)[0]);
    for y in 0..100 {
        let darkest = (0..100).map(|x| to_lab(art.get_pixel(x, y))[0]);
        let darkest = darkest.fold(f32::MAX, f32::min);
        assert!(darkest < (black + white) / 2.0, "row {y}: {darkest}");
    }
}

#[test]
fn raindrops_disappear_but_eyes_keep_their_highlights() {
    let skin = to_lab(&Rgba([205, 189, 192, 255]));
    let (white, black) = (to_lab(&WHITE), to_lab(&BLACK));
    let mut dots = vec![Some(skin); 100 * 100];
    let mut paint = |xs: Range<usize>, ys: Range<usize>, color| {
        ys.for_each(|y| dots[y * 100 + xs.start..y * 100 + xs.end].fill(Some(color)));
    };
    paint(20..22, 20..22, white);
    // 黑眼珠里的高光，和贴着眼线的眼白。
    paint(50..70, 50..70, black);
    paint(60..62, 60..62, white);
    paint(70..72, 60..62, white);
    // 一大块亮的不是雨滴。
    paint(10..30, 80..90, white);
    // 贴着一缕浅色头发的雨滴：雨滴去掉，头发留着。
    let hair = to_lab(&Rgba([165, 115, 95, 255]));
    let strand = to_lab(&Rgba([185, 135, 112, 255]));
    paint(70..95, 5..45, hair);
    paint(80..81, 10..40, strand);
    paint(81..82, 20..22, white);
    remove_sparks(&mut dots, 100);
    let at = |x: usize, y: usize| dots[y * 100 + x].unwrap();
    assert_eq!(at(20, 20), skin);
    assert_eq!(at(60, 60), white);
    assert_eq!(at(70, 60), white);
    assert_eq!(at(20, 85), white);
    assert_eq!(at(81, 20), hair);
    assert_eq!(at(80, 20), strand);
}

/// 抠过的图：透明底上一个红方块，边上一圈半透明，颜色按 `mixed_in` 混进旧背景。
fn cut_square(mixed_in: Option<Rgba<u8>>) -> RgbaImage {
    RgbaImage::from_fn(200, 200, |x, y| {
        let outside = [x, y].map(|c| 50u32.saturating_sub(c).max(c.saturating_sub(149)));
        let alpha = [255, 210, 120, 8, 0][outside[0].max(outside[1]).min(4) as usize];
        let share = f32::from(alpha) / 255.0;
        let mut color = RED;
        if let Some(background) = mixed_in {
            for (c, old) in color.0.iter_mut().zip(background.0) {
                *c = (f32::from(*c) * share + f32::from(old) * (1.0 - share)) as u8;
            }
        }
        color[3] = alpha;
        color
    })
}

#[test]
fn an_old_background_left_in_a_cut_picture_is_cleaned_up() {
    let gray = Rgba([177, 177, 178, 255]);
    let mut source = cut_square(Some(gray));
    // 里面还留着一块旧背景，和一条灰色的细线。
    for (x, y) in (90..98).flat_map(|x| (90..98).map(move |y| (x, y))) {
        source.put_pixel(x, y, gray);
    }
    (60..140).for_each(|x| source.put_pixel(x, 120, gray));
    cut_background(&mut source);
    assert_eq!(source.get_pixel(94, 94)[3], 0);
    assert_eq!(*source.get_pixel(100, 120), gray);
    let edge = source.pixels().filter(|p| p[3] > 0 && **p != gray);
    assert!(edge.clone().count() > 9000);
    assert!(edge.into_iter().all(|p| p[0] > 180 && p[1] < 70));
}

#[test]
fn a_cleanly_cut_picture_keeps_its_edge() {
    let art = cut_out(cut_square(None));
    // 透明度过半的才留下：四边各多一个像素。
    assert_eq!(art.dimensions(), (102, 102));
    assert!(art.pixels().all(|&p| p == RED));
}

#[test]
fn few_colors_are_used_and_the_result_is_always_the_same() {
    let source = RgbaImage::from_fn(120, 120, |x, y| Rgba([x as u8 * 2, y as u8 * 2, 128, 255]));
    let art = pixelate(&source, (30, 30), 12);
    let mut colors: Vec<_> = art.pixels().map(|p| p.0).collect();
    colors.sort_unstable();
    colors.dedup();
    assert!((8..=12).contains(&colors.len()), "{}", colors.len());
    assert_eq!(art, pixelate(&source, (30, 30), 12));
}

#[test]
fn stray_pixels_disappear() {
    let mut source = RgbaImage::new(80, 80);
    let dots = (40..80).flat_map(|x| (40..80).map(move |y| (x, y)));
    let stray = (8..16).flat_map(|x| (8..16).map(move |y| (x, y)));
    for (x, y) in dots.chain(stray) {
        source.put_pixel(x, y, RED);
    }
    let art = pixelate(&source, (10, 10), 4);
    assert_eq!(art.get_pixel(1, 1)[3], 0);
    assert!(is_near(*art.get_pixel(7, 7), RED));
}

#[test]
fn leftover_scraps_disappear_but_separate_parts_stay() {
    // 每个字符一格：主体、一颗单独的星星，和一小块没抠干净的背景。
    let mut chosen = vec![None; 200 * 100];
    let mut paint = |xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
        for y in ys {
            chosen[y * 200 + xs.start..y * 200 + xs.end].fill(Some(0));
        }
    };
    paint(50..200, 0..100);
    paint(5..10, 5..10);
    paint(20..22, 50..51);
    drop_scraps(&mut chosen, 200);
    assert_eq!(chosen[7 * 200 + 7], Some(0));
    assert_eq!(chosen[50 * 200 + 20], None);
    assert_eq!(chosen.iter().flatten().count(), 150 * 100 + 25);
}

#[test]
fn lone_colors_on_the_outline_take_the_color_beside_them() {
    let palette = [to_lab(&BLACK), to_lab(&WHITE)];
    // 左边一列是空的；轮廓上和里面各有一个白点，里面那个是高光。
    let mut chosen = vec![Some(0); 8 * 8];
    (0..8).for_each(|y| chosen[y * 8] = None);
    chosen[3 * 8 + 1] = Some(1);
    chosen[4 * 8 + 5] = Some(1);
    remove_specks(&mut chosen, 8, &palette);
    assert_eq!(chosen[3 * 8 + 1], Some(0));
    assert_eq!(chosen[4 * 8 + 5], Some(1));
}
