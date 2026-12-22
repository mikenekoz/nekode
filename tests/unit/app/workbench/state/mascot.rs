use super::*;
use crate::views::PictureDrawing;
use std::time::{Duration, Instant};

const GREEN: Rgb = (142, 192, 124);

fn state(runtime: &tokio::runtime::Runtime, source: MascotSource) -> MascotState {
    let mut state = MascotState::new(None, runtime.handle().clone(), None);
    state.set_source(source);
    state
}

fn load(state: &mut MascotState) -> &LoadedPicture {
    let deadline = Instant::now() + Duration::from_secs(20);
    while state.get((20, 10), None, GREEN).is_none() {
        assert!(Instant::now() < deadline, "picture never loaded");
        std::thread::sleep(Duration::from_millis(1));
        state.poll();
    }
    state.get((20, 10), None, GREEN).unwrap()
}

#[test]
fn the_setting_is_empty_none_or_a_path() {
    assert_eq!(MascotSource::parse(" "), MascotSource::BuiltIn);
    assert_eq!(MascotSource::parse("none"), MascotSource::Hidden);
    let file = MascotSource::parse("/pictures/a b.png");
    assert_eq!(file, MascotSource::File("/pictures/a b.png".into()));
    let MascotSource::File(path) = MascotSource::parse("~/a.png") else {
        panic!("a path");
    };
    assert!(path.is_absolute() && path.ends_with("a.png"), "{path:?}");
}

#[test]
fn the_built_in_character_takes_the_theme_color() {
    let hair_tips = |accent| {
        let picture = tinted(accent).unwrap().into_rgba8();
        let share = image::load_from_memory(ACCENT).unwrap().to_luma8();
        let most = share.enumerate_pixels().max_by_key(|(_, _, p)| p[0]);
        let (x, y, _) = most.unwrap();
        *picture.get_pixel(x, y)
    };
    let [red, _, blue, _] = hair_tips((255, 0, 0)).0;
    assert!(red > blue + 100);
    let [red, _, blue, _] = hair_tips((0, 0, 255)).0;
    assert!(blue > red + 100);
}

#[test]
fn a_picture_of_your_own_replaces_the_character() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mine.png");
    image::RgbaImage::from_pixel(40, 40, image::Rgba([200, 30, 30, 255]))
        .save(&path)
        .unwrap();
    let mut state = state(&runtime, MascotSource::File(path.clone()));
    let picture = load(&mut state).as_ref().unwrap();
    assert_eq!((picture.cols, picture.rows), (20, 10));
    let PictureDrawing::Blocks(cells) = &picture.drawing else {
        panic!("blocks");
    };
    assert!(cells.iter().flatten().all(|half| half.unwrap().0 > 180));

    std::fs::write(&path, "not a picture").unwrap();
    state.set_source(MascotSource::File(path));
    assert!(load(&mut state).is_err());
}

#[test]
fn nothing_is_drawn_while_a_file_is_being_opened() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut state = state(&runtime, MascotSource::BuiltIn);
    state.hold(true);
    assert!(state.get((20, 10), None, GREEN).is_none());
    assert!(!state.is_drawing());

    // 打不开的话还是要看到启动页。
    state.hold(false);
    assert!(load(&mut state).is_ok());
}

fn key(source: MascotSource, accent: Rgb, space: (u16, u16)) -> MascotKey {
    MascotKey {
        source,
        accent,
        space,
        cell_pixels: None,
    }
}

#[test]
fn a_saved_drawing_is_used_until_the_picture_or_the_window_changes() {
    let dir = tempfile::tempdir().unwrap();
    let cache = DiskCache::new(dir.path().join("cache"));
    let path = dir.path().join("mine.png");
    let paint = |color| {
        let picture = RgbaImage::from_pixel(40, 40, image::Rgba(color));
        picture.save(&path).unwrap();
    };
    let count = || std::fs::read_dir(dir.path().join("cache")).unwrap().count();
    let mine = |accent, space| key(MascotSource::File(path.clone()), accent, space);

    paint([200, 30, 30, 255]);
    let red = mine(GREEN, (20, 10)).art(Some(&cache)).unwrap();
    assert_eq!(count(), 1);
    // 换主题不影响自己的图。
    let again = mine((0, 0, 255), (20, 10)).art(Some(&cache)).unwrap();
    assert_eq!((again == red, count()), (true, 1));
    mine(GREEN, (30, 15)).art(Some(&cache)).unwrap();
    assert_eq!(count(), 2);

    // 路径没变，内容换了。
    paint([30, 30, 200, 255]);
    let blue = mine(GREEN, (20, 10)).art(Some(&cache)).unwrap();
    assert_eq!((blue != red, count()), (true, 3));
}

#[test]
fn the_saved_drawing_is_really_read_and_a_broken_one_is_redrawn() {
    let dir = tempfile::tempdir().unwrap();
    let cache = DiskCache::new(dir.path().into());
    let key = key(MascotSource::BuiltIn, GREEN, (20, 10));
    let drawn = key.art(Some(&cache)).unwrap();
    let file = std::fs::read_dir(dir.path()).unwrap().next().unwrap();
    let file = file.unwrap().path();

    let marked = RgbaImage::from_pixel(drawn.width(), drawn.height(), image::Rgba([1, 2, 3, 255]));
    marked.save_with_format(&file, ImageFormat::Png).unwrap();
    assert!(key.art(Some(&cache)).unwrap() == marked);

    std::fs::write(&file, "broken").unwrap();
    assert!(key.art(Some(&cache)).unwrap() == drawn);
    let repaired = image::load_from_memory(&std::fs::read(&file).unwrap()).unwrap();
    assert!(repaired.into_rgba8() == drawn);
}
