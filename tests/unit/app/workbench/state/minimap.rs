use super::*;
use crate::core::color::SyntaxColorGroup;
use crate::views::MinimapInk;
use ropey::Rope;
use std::collections::BTreeMap;

const KEY: TileKey = (TabId::new(1), 0);

fn source(text: &str) -> TileSource {
    TileSource {
        rope: Rope::from_str(text),
        syntax: None,
        marks: BTreeMap::new(),
        changes: BTreeMap::new(),
        ink: MinimapInk {
            text: (1, 2, 3),
            syntax: [(1, 2, 3); SyntaxColorGroup::COUNT],
            tab_size: 4,
        },
    }
}

fn wait(state: &mut MinimapState) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.tiles.values().any(|tile| tile.is_rendering) {
        assert!(Instant::now() < deadline, "tile never finished");
        std::thread::sleep(Duration::from_millis(1));
        state.poll();
    }
}

fn first_cell(tile: Option<&MinimapTile>) -> Option<char> {
    match tile? {
        MinimapTile::Dots(cells) => Some(cells[0].0),
        MinimapTile::Pixels(_) => None,
    }
}

#[test]
fn the_old_tile_stays_until_typing_stops_and_the_new_one_is_ready() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut state = MinimapState::new(false, runtime.handle().clone(), None);
    state.begin_frame(KEY.0, 1);
    // 第一次不用等停止输入。
    assert!(state.tile(KEY, 1, None, || source("xxxx")).is_none());
    wait(&mut state);
    let old = first_cell(state.tile(KEY, 1, None, || unreachable!()));
    assert_eq!(old, Some('\u{2801}'));

    state.begin_frame(KEY.0, 2);
    let shown = first_cell(state.tile(KEY, 2, None, || unreachable!()));
    assert_eq!(shown, old);
    assert!(!state.poll());
    std::thread::sleep(LOCAL_SETTLE_TIME);
    assert!(state.poll(), "asks for another frame once typing stops");

    state.begin_frame(KEY.0, 2);
    let shown = first_cell(state.tile(KEY, 2, None, || source("xxxxxxxx")));
    assert_eq!(shown, old);
    wait(&mut state);
    let new = first_cell(state.tile(KEY, 2, None, || unreachable!()));
    assert_eq!(new, Some('\u{2809}'));
}

#[test]
fn tiles_not_shown_for_long_are_dropped() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut state = MinimapState::new(false, runtime.handle().clone(), None);
    for index in 0..MAX_TILES + 5 {
        state.begin_frame(KEY.0, 1);
        state.tile((KEY.0, index), 1, None, || source("x"));
    }
    wait(&mut state);
    assert!(state.tiles.len() <= MAX_TILES);
    assert!(state.tiles.contains_key(&(KEY.0, MAX_TILES + 4)));
    assert!(!state.tiles.contains_key(&KEY));
}

#[test]
fn over_a_network_the_picture_waits_longer_for_typing_to_stop() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut state = MinimapState::new(true, runtime.handle().clone(), None);
    state.begin_frame(KEY.0, 1);
    state.tile(KEY, 1, None, || source("xxxx"));
    wait(&mut state);
    state.begin_frame(KEY.0, 2);
    std::thread::sleep(LOCAL_SETTLE_TIME);
    state.tile(KEY, 2, None, || unreachable!("still typing"));
    assert!(!state.poll());
}
