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
fn thin_outlines_stay_dark_instead_of_turning_gray() {
    // 每个大像素 8 × 8，黑线只有 3 宽：平均的话是一条灰线。
    let source = RgbaImage::from_fn(80, 80, |x, _| match x {
        42..45 => BLACK,
        _ => WHITE,
    });
    let art = pixelate(&source, (10, 10), 8);
    for y in 0..10 {
        assert!(
            is_near(*art.get_pixel(5, y), BLACK),
            "{:?}",
            art.get_pixel(5, y)
        );
        assert!(is_near(*art.get_pixel(4, y), WHITE));
    }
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
