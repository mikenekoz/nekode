use super::*;

fn place(line: usize) -> Place {
    Place {
        path: PathBuf::from("a.rs"),
        line,
        column: 0,
    }
}

#[test]
fn back_and_forward_retrace_the_jumps() {
    let mut jumps = JumpHistory::default();
    jumps.leave(place(1));
    jumps.leave(place(2));
    assert_eq!(jumps.step(true, Some(place(3))), Some(place(2)));
    assert_eq!(jumps.step(true, Some(place(2))), Some(place(1)));
    assert_eq!(jumps.step(true, Some(place(1))), None);
    assert_eq!(jumps.step(false, Some(place(1))), Some(place(2)));
    assert_eq!(jumps.step(false, Some(place(2))), Some(place(3)));
    assert_eq!(jumps.step(false, Some(place(3))), None);
}

#[test]
fn a_new_jump_drops_the_forward_places() {
    let mut jumps = JumpHistory::default();
    jumps.leave(place(1));
    jumps.step(true, Some(place(2)));
    jumps.leave(place(1));
    assert_eq!(jumps.step(false, Some(place(5))), None);
    assert_eq!(jumps.step(true, Some(place(5))), Some(place(1)));
}

#[test]
fn places_on_the_same_line_count_once() {
    let mut jumps = JumpHistory::default();
    jumps.leave(place(1));
    jumps.leave(place(1));
    assert_eq!(jumps.step(true, Some(place(2))), Some(place(1)));
    assert_eq!(jumps.step(true, Some(place(1))), None);
}
