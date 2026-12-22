use super::*;
use std::time::{Duration, Instant};

fn state(runtime: &tokio::runtime::Runtime) -> PictureState {
    PictureState::new(runtime.handle().clone(), None)
}

fn load<'a>(state: &'a mut PictureState, path: &Path) -> &'a LoadedPicture {
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.get(path, (10, 10), None).is_none() {
        assert!(Instant::now() < deadline, "picture never loaded");
        std::thread::sleep(Duration::from_millis(1));
        state.poll();
    }
    state.get(path, (10, 10), None).unwrap()
}

#[test]
fn neighbors_are_the_pictures_in_the_same_folder() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    for name in ["b.PNG", "a.jpg", "notes.md", "c.webp"] {
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    let mut state = state(&runtime);
    state.view(dir.path().join("b.PNG"));
    let mut seen = Vec::new();
    for step in [1, 1, -1, -1] {
        state.view_neighbor(step);
        let name = state.viewing.as_ref().unwrap().file_name().unwrap();
        seen.push(name.to_str().unwrap().to_string());
    }
    assert_eq!(seen, ["c.webp", "a.jpg", "c.webp", "b.PNG"]);
}

#[test]
fn the_content_decides_the_format_and_viewing_again_reads_it_again() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("really-a-png.jpg");
    let picture = DynamicImage::new_rgb8(20, 10);
    picture
        .save_with_format(&path, image::ImageFormat::Png)
        .unwrap();
    let mut state = state(&runtime);
    assert_eq!(load(&mut state, &path).as_ref().unwrap().size, (20, 10));

    std::fs::write(&path, "not a picture").unwrap();
    assert!(load(&mut state, &path).is_ok());
    state.view(path.clone());
    assert!(load(&mut state, &path).is_err());
}

#[test]
fn only_recent_pictures_are_kept() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut state = state(&runtime);
    for index in 0..MAX_LOADED + 3 {
        let path = PathBuf::from(format!("/missing/{index}.png"));
        assert!(load(&mut state, &path).is_err());
    }
    assert_eq!(state.loaded.len(), MAX_LOADED);
}

#[test]
fn sizes_are_known_without_loading_the_picture() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    DynamicImage::new_rgb8(20, 10).save(&path).unwrap();
    let mut state = state(&runtime);
    let mut size = |path: &Path| loop {
        if let Some(size) = state.size(path) {
            return size.clone();
        }
        std::thread::sleep(Duration::from_millis(1));
        state.poll();
    };
    assert_eq!(size(&path), Ok((20, 10)));
    assert!(size(&dir.path().join("missing.png")).is_err());
}

#[test]
fn a_crash_while_decoding_counts_as_unreadable() {
    let crash = || -> Result<(), String> { panic!("damaged") };
    assert!(unless_broken(crash).is_err());
    assert_eq!(unless_broken(|| Ok(1)), Ok(1));
}
