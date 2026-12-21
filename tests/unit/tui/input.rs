use super::*;
use crate::core::event::{KeyModifiers, MouseButton};
use crate::core::wakeup::wakeup_pipe;

fn scroll(kind: MouseEventKind, row: u16, modifiers: KeyModifiers) -> InputEvent {
    InputEvent::Mouse(MouseEvent {
        kind,
        column: 3,
        row,
        modifiers,
    })
}

#[test]
fn opposite_scrolls_cancel_out() {
    use MouseEventKind::{ScrollDown, ScrollUp};
    let none = KeyModifiers::NONE;

    let down = |row| scroll(ScrollDown, row, none);
    let up = |row| scroll(ScrollUp, row, none);
    assert_eq!(coalesce_scrolls(vec![down(1), up(2)]), vec![]);
    // 剩下的滚动用最后一次的位置。
    assert_eq!(
        coalesce_scrolls(vec![down(1), down(2), up(3), down(4)]),
        vec![down(4), down(4)]
    );
}

#[test]
fn scrolls_do_not_merge_across_modifiers_or_other_events() {
    use MouseEventKind::{ScrollDown, ScrollUp};
    let mixed = vec![
        scroll(ScrollDown, 4, KeyModifiers::NONE),
        scroll(ScrollUp, 4, KeyModifiers::SHIFT),
    ];
    assert_eq!(coalesce_scrolls(mixed.clone()), mixed);

    let around_click = vec![
        scroll(ScrollDown, 4, KeyModifiers::NONE),
        scroll(
            MouseEventKind::Down(MouseButton::Left),
            4,
            KeyModifiers::NONE,
        ),
        scroll(ScrollUp, 4, KeyModifiers::NONE),
    ];
    assert_eq!(coalesce_scrolls(around_click.clone()), around_click);
}

#[test]
fn waiting_reports_a_wakeup() {
    let (sender, receiver) = wakeup_pipe().unwrap();
    sender.wake();
    assert!(wait_for_input(Duration::from_secs(5), receiver.raw_fd()).unwrap());
    receiver.drain();
    assert!(!wait_for_input(Duration::ZERO, receiver.raw_fd()).unwrap());
}

#[test]
fn waiting_fails_when_the_wakeup_pipe_is_gone() {
    // 比进程能打开的数量还大，不会是有效的文件描述符。
    assert!(wait_for_input(Duration::from_millis(1), i32::MAX).is_err());
}
