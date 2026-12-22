use super::*;
use ratatui::{TerminalOptions, Viewport};

/// 记录每一次底层 write，用来断言“一帧只写一次”。
#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<Vec<u8>>>>);

impl Recorder {
    fn writes(&self) -> Vec<Vec<u8>> {
        self.0.borrow().clone()
    }
}

impl Write for Recorder {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().push(buf.to_vec());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 固定视口，不查询真实终端尺寸，测试环境没有 tty 也能跑。
fn terminal(recorder: &Recorder) -> RatatuiTerminal {
    terminal_with(recorder, true)
}

fn terminal_with(recorder: &Recorder, styled_underline: bool) -> RatatuiTerminal {
    let sink = FrameSink::new(Box::new(recorder.clone()));
    let terminal = Terminal::with_options(
        CellWriter::new(sink.clone(), styled_underline),
        TerminalOptions {
            viewport: Viewport::Fixed(RRect::new(0, 0, 20, 3)),
        },
    )
    .unwrap();
    let features = TerminalFeatures {
        images: Some(ImageTransport::Direct),
        ..Default::default()
    };
    RatatuiTerminal::with_parts(terminal, sink, features)
}

fn text(x: u16, y: u16, text: &str) -> PaintCmd {
    PaintCmd::Text {
        pos: Pos::new(x, y),
        text: text.into(),
        style: Style::default(),
        clip: None,
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn frame_reaches_terminal_as_one_synchronized_write() {
    let recorder = Recorder::default();
    let mut term = terminal(&recorder);
    let before = recorder.writes().len();

    term.draw(|backend, area| {
        backend.draw(area, &[text(0, 0, "hello"), text(0, 2, "world")]);
        backend.set_cursor(Some(Pos::new(3, 1)));
    })
    .unwrap();

    let writes = recorder.writes();
    assert_eq!(writes.len(), before + 1);
    let frame = writes.last().unwrap();
    assert!(frame.starts_with(BEGIN_SYNC));
    assert!(frame.ends_with(END_SYNC));
    assert!(contains(frame, b"hello"));
    assert!(contains(frame, b"world"));
}

#[test]
fn writes_outside_a_frame_are_not_held_back() {
    let recorder = Recorder::default();
    let mut sink = FrameSink::new(Box::new(recorder.clone()));
    sink.write_all(b"now").unwrap();
    sink.flush().unwrap();
    assert_eq!(recorder.writes(), vec![b"now".to_vec()]);
}

#[test]
fn control_characters_never_reach_the_terminal() {
    let recorder = Recorder::default();
    let mut term = terminal(&recorder);
    term.draw(|backend, area| {
        backend.draw(
            area,
            &[
                text(0, 0, "a\x1b]2;x\x07b"),
                text(0, 1, "c\u{9b}d\r\n"),
                // 单独的回车也占一格，后面的字才和光标对得上。
                text(0, 2, "10%\r20%"),
            ],
        );
    })
    .unwrap();

    let frame = recorder.writes().concat();
    assert!(!contains(&frame, b"\x1b]2;"));
    assert!(!frame.contains(&0x07));
    assert!(!contains(&frame, "\u{9b}".as_bytes()));
    assert!(contains(&frame, "a\u{241b}]2;x\u{2407}b".as_bytes()));
    assert!(contains(&frame, "c\u{fffd}d".as_bytes()));
    assert!(contains(&frame, "10%\u{240d}20%".as_bytes()));
    assert!(!contains(&frame, "d\u{240d}".as_bytes()));
}

#[test]
fn wide_and_combining_graphemes_keep_their_columns() {
    let recorder = Recorder::default();
    let mut term = terminal(&recorder);
    let mut symbols = Vec::new();
    term.terminal
        .draw(|frame| {
            let buf = frame.buffer_mut();
            draw_text(buf, Pos::new(0, 0), "中e\u{301}x", Style::default(), None);
            symbols = (0..4).map(|x| buf[(x, 0)].symbol().to_string()).collect();
        })
        .unwrap();
    assert_eq!(symbols, ["中", " ", "e\u{301}", "x"]);
}

#[test]
fn popup_edge_over_the_second_half_of_a_wide_character_is_drawn() {
    let recorder = Recorder::default();
    let mut term = terminal(&recorder);
    term.draw(|backend, area| {
        backend.draw(area, &[text(0, 0, "汉字汉字")]);
        // 浮层从第 3 列开始，压在第二个字的后半格上。
        let popup = Rect::new(3, 0, 3, 1);
        backend.draw(
            area,
            &[
                PaintCmd::FillRect {
                    rect: popup,
                    style: Style::default(),
                },
                text(3, 0, "|x|"),
            ],
        );
    })
    .unwrap();
    let output = recorder.writes().concat();
    let output = String::from_utf8_lossy(&output);
    // 第 4 列起（1 起始）完整画出浮层，被压住一半的字不再出现。
    assert!(output.contains("\x1b[1;4H|x|"), "{output:?}");
}

#[test]
fn undercurl_falls_back_to_a_plain_underline() {
    let frame = |styled_underline| {
        let recorder = Recorder::default();
        let mut term = terminal_with(&recorder, styled_underline);
        let marked = Style::default()
            .fg(Color::Indexed(4))
            .underline(Color::Indexed(1))
            .add_mod(Mod::UNDERCURL);
        term.draw(|backend, area| {
            let cmd = PaintCmd::Text {
                pos: Pos::new(0, 0),
                text: "bad".into(),
                style: marked,
                clip: None,
            };
            backend.draw(area, &[cmd, text(3, 0, "ok")]);
        })
        .unwrap();
        String::from_utf8(recorder.writes().concat()).unwrap()
    };
    // 前景色 4、下划线色 1；离开标记后全部复位。
    let styled = frame(true);
    assert!(
        styled.contains("\x1b[4:3m\x1b[38;5;4;49m\x1b[58;5;1mbad\x1b[0mok"),
        "{styled:?}"
    );
    let plain = frame(false);
    assert!(
        plain.contains("\x1b[4m\x1b[38;5;4;49mbad\x1b[0mok"),
        "{plain:?}"
    );
}

#[test]
fn an_image_is_uploaded_before_the_cells_that_show_it() {
    let recorder = Recorder::default();
    let mut term = terminal(&recorder);
    let image = Image::from_rgba(4, 2, (4, 2), &[9; 32]);
    let highlight = PaintCmd::StyleRect {
        rect: Rect::new(0, 0, 20, 1),
        style: Style::default()
            .bg(Color::Indexed(4))
            .fg(Color::Indexed(200)),
    };
    let mut draw = |cmds: &[PaintCmd]| {
        term.draw(|backend, area| {
            assert!(backend.cell_pixels().is_some());
            backend.draw_image(Rect::new(2, 0, 4, 3), &image, 1);
            backend.draw(area, cmds);
        })
        .unwrap();
        String::from_utf8(recorder.writes().last().unwrap().clone()).unwrap()
    };

    let frame = draw(&[]);
    let upload = frame.find("\x1b_Ga=T").expect("upload");
    let first = frame.find(PLACEHOLDER).expect("placeholder");
    assert!(upload < first);
    // 只剩图片的最后一行，占 4 格。
    assert_eq!(frame.matches(PLACEHOLDER).count(), 4);

    // 整行换底色时，图片编号（前景色）不能被改掉。
    let frame = draw(&[highlight]);
    assert!(!frame.contains("\x1b_G"));
    assert!(frame.contains("\x1b[38;5;1;48;5;4m"), "{frame:?}");

    drop(term);
    assert!(contains(&recorder.writes().concat(), b"\x1b_Ga=d,d=I"));
}

#[test]
fn a_new_terminal_gets_the_image_again() {
    let recorder = Recorder::default();
    let mut term = terminal(&recorder);
    let image = Image::from_rgba(2, 1, (1, 1), &[255, 0, 0, 255]);
    let uploads = |term: &mut RatatuiTerminal| {
        let before = recorder.writes().len();
        let mut has_images = false;
        term.draw(|backend, area| {
            has_images = backend.cell_pixels().is_some();
            backend.draw_image(area, &image, 0);
        })
        .unwrap();
        let written = recorder.writes()[before..].concat();
        (has_images, contains(&written, b"\x1b_Ga=T"))
    };
    assert_eq!(uploads(&mut term), (true, true));
    assert_eq!(uploads(&mut term), (true, false));
    term.set_images(Some(ImageTransport::TmuxPassthrough));
    assert_eq!(uploads(&mut term), (true, true));
    // 换成了不会显示图片的终端。
    term.set_images(None);
    assert_eq!(uploads(&mut term), (false, false));
}
