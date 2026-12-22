use super::*;

fn status(answer: &str) -> TmuxStatus {
    TmuxStatus::parse(answer).unwrap()
}

#[test]
fn old_versions_leave_options_empty_instead_of_failing() {
    // 都是真实的 tmux 答的。
    let new = status("4127|on|on|csi-u|ghostty 1.3.1\n");
    assert_eq!(new.client, "4127");
    assert_eq!(new.outer_name, "ghostty 1.3.1");
    let old = status("4127|off|on||ghostty 1.3.1\n");
    assert_eq!(old.extended_keys_format, "");
    assert!(TmuxStatus::parse("no server running").is_none());
}

#[test]
fn key_combinations_need_an_encoding_we_can_parse() {
    // 3.5 以前没有格式可选，送来的就是 csi-u。
    assert!(status("1|on|on||ghostty").sends_csi_u());
    assert!(status("1|on|on|csi-u|ghostty").sends_csi_u());
    assert!(status("1|on|always|csi-u|ghostty").sends_csi_u());
    assert!(!status("1|on|on|xterm|ghostty").sends_csi_u());
    assert!(!status("1|on|off|csi-u|ghostty").sends_csi_u());
    assert!(!status("1||||ghostty").sends_csi_u());
}

#[test]
fn passthrough_is_only_blocked_when_tmux_says_so() {
    assert!(!status("1|off|on||ghostty").lets_through());
    for value in ["on", "all", ""] {
        assert!(status(&format!("1|{value}|on||ghostty")).lets_through());
    }
}

fn link(known: &str, now: Instant) -> TmuxLink {
    TmuxLink {
        // 这个窗格不存在，问什么都问不到。
        pane: Pane("%nekode-test".to_string()),
        status: status(known),
        opened_passthrough: false,
        last_input: now,
        ask_at: None,
        retries: 0,
        answer: None,
    }
}

/// 假装 tmux 答了 `answer`。
fn hear(link: &mut TmuxLink, now: Instant, answer: Option<&str>) -> bool {
    let (tx, rx) = mpsc::channel();
    if let Some(answer) = answer {
        tx.send(status(answer)).unwrap();
    }
    drop(tx);
    (link.ask_at, link.answer) = (None, Some(rx));
    link.poll(now)
}

#[test]
fn only_input_after_a_pause_asks_about_the_terminal_again() {
    let start = Instant::now();
    let mut link = link("1|on|on||ghostty 1.3.1", start);
    link.on_input(start + AWAY / 2);
    link.on_input(start + AWAY);
    assert_eq!(link.ask_at, None, "steady typing does not ask");

    let back = start + AWAY * 3;
    link.on_input(back);
    link.on_input(back + AWAY);
    assert_eq!(link.ask_at, Some(back + SETTLE_TIME));
    link.poll(back);
    assert!(link.answer.is_none(), "waits until tmux has settled");
    link.poll(back + SETTLE_TIME);
    assert!(link.answer.is_some());
}

#[test]
fn reattaching_from_another_window_is_noticed_once() {
    let now = Instant::now();
    let mut link = link("1|on|on||ghostty 1.3.1", now);
    assert!(!hear(&mut link, now, Some("1|on|on||ghostty 1.3.1")));
    assert!(hear(&mut link, now, Some("2|on|on||ghostty 1.3.1")));
    assert!(!hear(&mut link, now, Some("2|on|on||ghostty 1.3.1")));
    assert!(hear(&mut link, now, Some("3|on|on||iTerm2 3.5")));
    assert!(!hear(&mut link, now, None));
    assert_eq!(link.status().outer_name, "iTerm2 3.5");
}

#[test]
fn a_terminal_tmux_does_not_know_yet_is_asked_about_again() {
    let now = Instant::now();
    let mut link = link("1|on|on||ghostty 1.3.1", now);
    assert!(!hear(&mut link, now, Some("2|on|on||")));
    assert_eq!(link.ask_at, Some(now + RETRY_INTERVAL));
    assert_eq!(link.status().outer_name, "ghostty 1.3.1");
    assert!(hear(&mut link, now, Some("2|on|on||ghostty 1.3.1")));

    // 一直不说自己是谁的终端，问几次就算了。
    let tries = (0..).take_while(|_| !hear(&mut link, now, Some("3|on|on||")));
    assert_eq!(tries.count(), MAX_RETRIES as usize);
    assert_eq!(link.ask_at, None);
    assert_eq!(link.status().outer_name, "");
}
