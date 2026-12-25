use super::*;

fn solid(width: u32, height: u32) -> DynamicImage {
    RgbaImage::from_pixel(width, height, Rgba([10, 20, 30, 255])).into()
}

fn grid(source: &DynamicImage, space: (u16, u16), cell: Option<(u16, u16)>) -> (u16, u16) {
    let picture = Picture::fit(source, space, cell);
    (picture.cols, picture.rows)
}

#[test]
fn pictures_keep_their_shape_and_stay_inside_the_space() {
    let cell = Some((10, 20));
    // 又宽又扁的顶到左右，又高又窄的顶到上下。
    assert_eq!(grid(&solid(1000, 200), (50, 40), cell), (50, 5));
    assert_eq!(grid(&solid(200, 1000), (50, 40), cell), (16, 40));
    // 小图最多放大一倍。
    assert_eq!(grid(&solid(32, 32), (50, 40), cell), (7, 4));
    assert_eq!(grid(&solid(1, 1), (50, 40), None), (1, 1));
    for source in [solid(1, 5000), solid(5000, 1), solid(1, 1)] {
        for cell in [cell, Some((16, 34)), None] {
            let (cols, rows) = grid(&source, (3, 2), cell);
            assert!((1..=3).contains(&cols) && (1..=2).contains(&rows));
        }
    }
}

#[test]
fn wide_windows_do_not_ask_for_more_columns_than_the_terminal_can_number() {
    let (size, space) = ((3440, 1440), (400, 200));
    assert_eq!(Picture::cells(size, space, Some((8, 16))), (297, 63));
    let drawn = Picture::fit(&solid(3440, 1440), space, Some((8, 16)));
    assert_eq!((drawn.cols, drawn.rows), (297, 63));
    let (cols, _) = Picture::cells(size, space, None);
    assert_eq!(cols, 400, "colour blocks have no limit");
}

#[test]
fn without_images_each_cell_shows_two_pixels() {
    let mut source = RgbaImage::new(2, 4);
    source.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    source.put_pixel(1, 3, Rgba([0, 0, 255, 255]));
    let source = source.into();
    // 放大一倍是 4 × 8 像素，不到一格，缩成一格：上下各半。
    let picture = Picture::fit(&source, (1, 1), None);
    let PictureDrawing::Blocks(cells) = picture.drawing else {
        panic!("blocks");
    };
    assert_eq!(cells.len(), 1);

    let picture = Picture::fit(&solid(400, 400), (10, 10), None);
    assert_eq!((picture.cols, picture.rows), (10, 5));
    let PictureDrawing::Blocks(cells) = picture.drawing else {
        panic!("blocks");
    };
    assert_eq!(cells, vec![[Some((10, 20, 30)); 2]; 50]);
}

#[test]
fn huge_screens_do_not_send_huge_images() {
    let picture = Picture::fit(&solid(3000, 3000), (400, 200), Some((20, 40)));
    let PictureDrawing::Pixels(image) = picture.drawing else {
        panic!("pixels");
    };
    let crate::ui::core::image::ImageData::Rgba { width, height, .. } = image.data();
    assert!(f64::from(width * height) <= MAX_PIXELS * 1.01);
}

#[test]
fn pixel_art_is_enlarged_into_squares_in_the_bottom_right_corner() {
    let (red, blue) = (Rgba([255, 0, 0, 255]), Rgba([0, 0, 255, 255]));
    let art = RgbaImage::from_fn(2, 1, |x, _| if x == 0 { red } else { blue });
    let pixels = enlarge(&art, 3, (8, 4));
    let expected = RgbaImage::from_fn(8, 4, |x, y| match (x, y) {
        (2..5, 1..) => red,
        (5.., 1..) => blue,
        _ => Rgba([0; 4]),
    });
    assert!(pixels == expected);
}

#[test]
fn narrow_windows_do_not_make_pixel_art_coarser() {
    let source = DynamicImage::ImageRgba8(RgbaImage::from_fn(400, 300, |x, y| {
        Rgba([(x / 2) as u8, (y / 2) as u8, 90, 255])
    }));
    let cell = Some((10, 24));
    for space in [(170, 53), (78, 53), (78, 90)] {
        let art = pixel_art(source.clone(), space, cell);
        assert!(
            (140..=210).contains(&art.height()),
            "{space:?}: {}",
            art.height()
        );
        // 放大后仍然占满能用的宽或高。
        let picture = Picture::from_pixel_art(&art, space, cell);
        assert!(picture.cols + 1 >= space.0 || picture.rows + 1 >= space.1);
    }
}
