use super::*;
use crate::views::PictureDrawing;
use std::path::Path;
use std::time::{Duration, Instant};

fn state(runtime: &tokio::runtime::Runtime, path: &Path) -> MascotState {
    let mut state = MascotState::new(None, runtime.handle().clone(), None);
    state.set_path(Some(path.into()));
    state
}

/// 在 `dir` 里放一张纯色的图。
fn picture_in(dir: &Path, color: [u8; 4]) -> PathBuf {
    let path = dir.join("mine.png");
    let picture = RgbaImage::from_pixel(40, 40, image::Rgba(color));
    picture.save(&path).unwrap();
    path
}

fn load(state: &mut MascotState) -> &LoadedPicture {
    let deadline = Instant::now() + Duration::from_secs(20);
    while state.get((20, 10), None).is_none() {
        assert!(Instant::now() < deadline, "picture never loaded");
        std::thread::sleep(Duration::from_millis(1));
        state.poll();
    }
    state.get((20, 10), None).unwrap()
}

#[test]
fn the_setting_is_a_path_and_nothing_is_shown_without_one() {
    assert_eq!(picture_path(" "), None);
    assert_eq!(picture_path("none"), None);
    let path = picture_path("/pictures/a b.png");
    assert_eq!(path, Some("/pictures/a b.png".into()));
    let path = picture_path("~/a.png").unwrap();
    assert!(path.is_absolute() && path.ends_with("a.png"), "{path:?}");

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut state = MascotState::new(None, runtime.handle().clone(), None);
    assert!(state.get((20, 10), None).is_none());
    assert!(!state.is_set() && !state.is_drawing());
}

#[test]
fn the_picture_is_drawn_and_a_broken_one_is_reported() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = picture_in(dir.path(), [200, 30, 30, 255]);
    let mut state = state(&runtime, &path);
    let picture = load(&mut state).as_ref().unwrap();
    assert_eq!((picture.cols, picture.rows), (20, 10));
    let PictureDrawing::Blocks(cells) = &picture.drawing else {
        panic!("blocks");
    };
    assert!(cells.iter().flatten().all(|half| half.unwrap().0 > 180));

    std::fs::write(&path, "not a picture").unwrap();
    state.set_path(Some(path));
    assert!(load(&mut state).is_err());
}

#[test]
fn nothing_is_drawn_while_a_file_is_being_opened() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = picture_in(dir.path(), [200, 30, 30, 255]);
    let mut state = state(&runtime, &path);
    state.hold(true);
    assert!(state.get((20, 10), None).is_none());
    assert!(!state.is_drawing());

    // 打不开的话还是要看到启动页。
    state.hold(false);
    assert!(load(&mut state).is_ok());
}

fn key(path: &Path, space: (u16, u16)) -> MascotKey {
    MascotKey {
        path: path.into(),
        space,
        cell_pixels: None,
    }
}

#[test]
fn a_saved_drawing_is_used_until_the_picture_or_the_window_changes() {
    let dir = tempfile::tempdir().unwrap();
    let cache = DiskCache::new(dir.path().join("cache"));
    let count = || std::fs::read_dir(dir.path().join("cache")).unwrap().count();

    let path = picture_in(dir.path(), [200, 30, 30, 255]);
    let red = key(&path, (20, 10)).art(Some(&cache)).unwrap();
    assert_eq!(count(), 1);
    let again = key(&path, (20, 10)).art(Some(&cache)).unwrap();
    assert_eq!((again == red, count()), (true, 1));
    key(&path, (30, 15)).art(Some(&cache)).unwrap();
    assert_eq!(count(), 2);

    // 路径没变，内容换了。
    picture_in(dir.path(), [30, 30, 200, 255]);
    let blue = key(&path, (20, 10)).art(Some(&cache)).unwrap();
    assert_eq!((blue != red, count()), (true, 3));
}

#[test]
fn the_saved_drawing_is_really_read_and_a_broken_one_is_redrawn() {
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("cache");
    let cache = DiskCache::new(saved.clone());
    let key = key(&picture_in(dir.path(), [200, 30, 30, 255]), (20, 10));
    let drawn = key.art(Some(&cache)).unwrap();
    let file = std::fs::read_dir(saved).unwrap().next().unwrap();
    let file = file.unwrap().path();

    let marked = RgbaImage::from_pixel(drawn.width(), drawn.height(), image::Rgba([1, 2, 3, 255]));
    marked.save_with_format(&file, ImageFormat::Png).unwrap();
    assert!(key.art(Some(&cache)).unwrap() == marked);

    std::fs::write(&file, "broken").unwrap();
    assert!(key.art(Some(&cache)).unwrap() == drawn);
    let repaired = image::load_from_memory(&std::fs::read(&file).unwrap()).unwrap();
    assert!(repaired.into_rgba8() == drawn);
}
