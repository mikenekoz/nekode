use super::*;

const MS: Duration = Duration::from_millis(1);

/// 在 `wheel` 列出的时刻（毫秒）各滚 `lines` 行，返回每一步的时刻和行数。
fn play(is_remote: bool, lines: isize, wheel: &[u32]) -> Vec<(u32, isize)> {
    let start = Instant::now();
    let mut scroll = SmoothScroll::new(is_remote);
    let mut steps = Vec::new();
    for at in 0..1000 {
        let now = start + MS * at;
        for _ in wheel.iter().filter(|wheel| **wheel == at) {
            scroll.push(ScrollTarget::Editor, lines, now);
        }
        let (_, step) = scroll.step(now);
        if step != 0 {
            steps.push((at, step));
        }
    }
    assert_eq!(scroll.next_step_at(), None);
    steps
}

#[test]
fn single_lines_are_never_delayed() {
    let wheel = [0, 45, 90, 106, 122, 131, 400];
    let steps: Vec<_> = wheel.iter().map(|&at| (at, 1)).collect();
    assert_eq!(play(false, 1, &wheel), steps);
}

#[test]
fn a_slow_swipe_moves_line_by_line_at_an_even_pace() {
    let wheel: Vec<_> = (0..10).map(|i| i * 45).collect();
    let steps = play(false, 3, &wheel);
    assert_eq!(steps.len(), 30);
    assert_eq!(steps[0], (0, 1), "starts at once");
    assert!(steps.iter().all(|step| step.1 == 1), "{steps:?}");
    let gaps: Vec<_> = steps.windows(2).map(|pair| pair[1].0 - pair[0].0).collect();
    assert!(gaps.iter().all(|gap| (12..=20).contains(gap)), "{gaps:?}");
    // 头几下还在估计手速，之后就是匀速。
    assert!(
        gaps[8..].iter().all(|gap| (14..=16).contains(gap)),
        "{gaps:?}"
    );
}

#[test]
fn a_wheel_notch_is_spread_out() {
    let steps = play(false, 3, &[0, 0, 0]);
    assert_eq!(steps.iter().map(|step| step.1).sum::<isize>(), 9);
    assert!(steps.iter().all(|step| step.1 <= 2), "{steps:?}");
    assert!(steps.last().unwrap().0 <= 60, "{steps:?}");
}

#[test]
fn a_fast_swipe_does_not_fall_behind() {
    let wheel: Vec<_> = (0..100).map(|i| i * 4).collect();
    for is_remote in [false, true] {
        let steps = play(is_remote, -3, &wheel);
        assert_eq!(steps.iter().map(|step| step.1).sum::<isize>(), -300);
        assert!(steps.last().unwrap().0 < 396 + 60, "{steps:?}");
        let frame = if is_remote { 16 } else { 8 };
        for pair in steps.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= frame, "{steps:?}");
        }
    }
}

#[test]
fn turning_around_or_stopping_drops_what_is_left() {
    let now = Instant::now();
    let mut scroll = SmoothScroll::new(false);
    scroll.push(ScrollTarget::Editor, 9, now);
    assert!(scroll.step(now).1 > 0);
    scroll.push(ScrollTarget::Editor, -1, now + MS * 20);
    assert_eq!(scroll.step(now + MS * 40).1, -1);
    assert_eq!(scroll.next_step_at(), None);

    scroll.push(ScrollTarget::Editor, 9, now + MS * 200);
    scroll.push(ScrollTarget::Outline, 1, now + MS * 201);
    let step = scroll.step(now + MS * 300);
    assert_eq!(step, (ScrollTarget::Outline, 1), "moved to another area");

    scroll.push(ScrollTarget::Editor, 9, now + MS * 500);
    scroll.stop();
    assert_eq!(scroll.step(now + MS * 500).1, 0);
}

#[test]
fn only_the_dominant_direction_of_a_swipe_counts() {
    let start = Instant::now();
    let mut axis = ScrollAxis::default();
    let mut swipe = |from: u32, events: &str| -> String {
        let accepted = events.chars().enumerate().filter(|&(i, event)| {
            let now = start + MS * (from + i as u32 * 10);
            axis.accepts(event == '-', now)
        });
        accepted.map(|(_, event)| event).collect()
    };
    assert_eq!(swipe(0, "||-||-|--|"), "||||||");
    assert_eq!(swipe(1000, "-----|---|--"), "----------");
}
