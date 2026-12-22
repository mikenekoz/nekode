use super::*;
use crate::core::event::{Key, KeyCode, KeyModifiers};
use crate::kernel::editor::EditorAction;
use crate::kernel::vim::VimKeys;
use std::path::PathBuf;

/// 只有编辑器和按键，没有界面。
struct Vim {
    editor: EditorState,
    keys: VimKeys,
    /// 复制到系统剪贴板的内容。
    clipboard: String,
}

impl Vim {
    fn open(path: &str, text: &str, caret: Pos) -> Self {
        let mut editor = EditorState::new(EditorConfig {
            vim_mode: true,
            ..EditorConfig::default()
        });
        let path = PathBuf::from(path);
        let content = text.to_string();
        editor.dispatch_action(EditorAction::OpenFile {
            pane: 0,
            path,
            content,
        });
        editor.dispatch_action(EditorAction::SetViewportSize {
            pane: 0,
            width: 90,
            height: 22,
        });
        let mut vim = Self {
            editor,
            keys: VimKeys::default(),
            clipboard: String::new(),
        };
        // 先做一次空的插入，`.` 才有东西可重复。
        vim.press("i<Esc>");
        vim.tab_mut().set_cursors(vec![Cursor::at(caret)]);
        let at = vim.tab().buffer.cursor_char_offset();
        vim.tab_mut().mark_jump(at);
        let registers = &mut vim.editor.vim.registers;
        registers.record(UNNAMED, Clip::from_text("ab"), Taken::Yanked);
        vim
    }

    fn tab(&self) -> &EditorTabState {
        self.editor.pane(0).unwrap().active_tab().unwrap()
    }

    fn tab_mut(&mut self) -> &mut EditorTabState {
        self.editor.active_tab_mut(0).unwrap()
    }

    /// 依次按下 `keys`，写法和 vim 的映射一样。
    fn press(&mut self, keys: &str) -> &mut Self {
        for key in parse_keys(keys) {
            self.editor.vim.failed = false;
            self.press_one(&key);
        }
        self
    }

    fn press_one(&mut self, key: &Key) {
        if self.editor.pane(0).unwrap().search_bar.visible {
            let action = match key.code {
                KeyCode::Enter => return self.run(Command::FindNext),
                KeyCode::Esc => return self.run(Command::EditorSearchBarClose),
                KeyCode::Char(ch) => EditorAction::SearchBarInput {
                    pane: 0,
                    text: ch.to_string(),
                },
                _ => panic!("not used while searching: {key:?}"),
            };
            self.editor.dispatch_action(action);
            return;
        }
        if key == &Key::ctrl(KeyCode::Char('r')) {
            self.keys.cancel();
            return self.run(Command::Vim(VimCommand::Redo { count: 1 }));
        }
        let mode = self.editor.vim_mode(0).unwrap();
        if let Some(commands) = self.keys.press(key, mode) {
            commands.into_iter().for_each(|command| self.run(command));
            return;
        }
        self.run(match key.code {
            KeyCode::Esc => Command::Vim(VimCommand::Escape),
            KeyCode::Char(ch) => Command::InsertChar(ch),
            KeyCode::Enter => Command::InsertNewline,
            KeyCode::Backspace => Command::DELETE_BACKWARD,
            KeyCode::Left => Command::Move(Motion::Left, 1),
            KeyCode::Right => Command::Move(Motion::Right, 1),
            KeyCode::Up => Command::Move(Motion::Up, 1),
            KeyCode::Down => Command::Move(Motion::Down, 1),
            _ => panic!("no such key here: {key:?}"),
        });
    }

    fn run(&mut self, command: Command) {
        for effect in self.editor.apply_command(0, command).1 {
            match effect {
                Effect::SetClipboardText(text) => self.clipboard = text,
                Effect::RequestClipboardText { put: Some(put), .. } => {
                    let text = self.clipboard.clone();
                    let action = EditorAction::PutText { pane: 0, text, put };
                    self.editor.dispatch_action(action);
                }
                _ => {}
            }
        }
    }

    /// 正文，光标在哪一行、第几个字。
    fn state(&self) -> (String, usize, usize) {
        let buffer = &self.tab().buffer;
        let (row, _) = buffer.cursor();
        let col = buffer.cursor_char_offset() - buffer.rope().line_to_char(row);
        // 最后一行有没有换行符，Neovim 不算在正文里。
        let mut text = buffer.text();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        (text, row, col)
    }

    /// 正文，光标写成 `|`。
    fn shown(&self) -> String {
        let buffer = &self.tab().buffer;
        let mut text: Vec<char> = buffer.text().chars().collect();
        text.insert(buffer.cursor_char_offset(), '|');
        text.into_iter().collect()
    }
}

/// `dw<Esc>` 拆成一个个按键。
fn parse_keys(text: &str) -> Vec<Key> {
    let named = [
        ("<Esc>", Key::simple(KeyCode::Esc)),
        ("<CR>", Key::simple(KeyCode::Enter)),
        ("<BS>", Key::simple(KeyCode::Backspace)),
        ("<Left>", Key::simple(KeyCode::Left)),
        ("<Right>", Key::simple(KeyCode::Right)),
        ("<Up>", Key::simple(KeyCode::Up)),
        ("<Down>", Key::simple(KeyCode::Down)),
        ("<C-r>", Key::ctrl(KeyCode::Char('r'))),
    ];
    let mut keys = Vec::new();
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let known = named.iter().find(|(name, _)| rest.starts_with(name));
        let (key, len) = match known {
            Some((name, key)) => (*key, name.len()),
            None if ch.is_uppercase() => (
                Key::new(KeyCode::Char(ch), KeyModifiers::SHIFT),
                ch.len_utf8(),
            ),
            None => (Key::simple(KeyCode::Char(ch)), ch.len_utf8()),
        };
        keys.push(key);
        rest = &rest[len..];
    }
    keys
}

/// 正文里的 `|` 是光标。返回按完之后的样子，光标也写成 `|`。
fn after(path: &str, before: &str, keys: &str) -> String {
    let at = before.find('|').expect("a caret");
    let row = before[..at].matches('\n').count();
    let line = before[..at].rfind('\n').map_or(0, |start| start + 1);
    let col = before[line..at].chars().count();
    let mut vim = Vim::open(path, &before.replacen('|', "", 1), (row, col));
    vim.press(keys);
    vim.shown()
}

#[track_caller]
fn check(before: &str, keys: &str, expected: &str) {
    assert_eq!(after("a.txt", before, keys), expected, "{keys}");
}

/// 一行一个用例：`[正文, 行, 列, 按键, 按完的正文, 行, 列, 寄存器]`，答案是 Neovim 0.12 给的。
const FROM_NVIM: &str = include_str!("../../../fixtures/vim_keys.jsonl");

#[test]
fn keys_do_what_they_do_in_neovim() {
    type Case = (String, usize, usize, String, String, usize, usize, String);
    let mut wrong = Vec::new();
    for case in FROM_NVIM.lines() {
        let (text, row, col, keys, to, to_row, to_col, register): Case =
            serde_json::from_str(case).unwrap();
        let mut vim = Vim::open("a.txt", &text, (row, col));
        vim.press(&keys);
        if vim.editor.vim_mode(0) == Some(VimMode::Insert) {
            vim.press("<Esc>");
        }
        let (got, got_row, got_col) = vim.state();
        let same_text = got.trim_end_matches('\n') == to.trim_end_matches('\n');
        let taken = vim.editor.vim.registers.get(UNNAMED).unwrap().text();
        if !same_text || (got_row, got_col) != (to_row, to_col) || taken != register {
            wrong.push(format!("{keys} in {text:?}\n  {:?} {taken:?}", vim.shown()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 这些地方和 Neovim 不一样，是故意的。
#[test]
fn some_keys_differ_from_neovim_on_purpose() {
    // 没删掉东西，就不清空寄存器。
    check("a|b\n\n", "yljC<Esc>p", "ab\n|b\n");
    // 只有空白的行不缩进。
    check("|a\n  \nb\n", ">2j", "|\ta\n  \n\tb\n");
    // `.` 接着贴，不把后面的字再换掉一次。
    check("|abc\n", "vp.", "ab|abc\n");
    // 块注释的两头不算一对括号。
    check("|/* a */ b\n", "%", "|/* a */ b\n");
}

#[test]
fn surrounding_pairs_are_added_changed_and_removed() {
    check("say w|ord now\n", "ysiw\"", "say |\"word\" now\n");
    check("say w|ord now\n", "ysiw)", "say |(word) now\n");
    check("say w|ord now\n", "ysiw(", "say |( word ) now\n");
    check("  a |b\n", "yss]", "  |[a b]\n");
    check("f(a, |b)\n", "ds(", "f|a, b\n");
    check("f( a|b )\n", "ds(", "f|ab\n");
    check("'a|b'\n", "cs'\"", "|\"ab\"\n");
    check("(a|b)\n", "cs)}", "|{ab}\n");
    check("|abc d\n", "veS)", "|(abc) d\n");
    check("'a|b' 'c'\n", "cs'\"fc.", "\"ab\" |\"c\"\n");
}

#[test]
fn comments_toggle_with_an_operator() {
    let code = "fn f() {\n    |a();\n    b();\n}\n";
    assert_eq!(
        after("a.rs", code, "gcc"),
        "fn f() {\n    |// a();\n    b();\n}\n"
    );
    assert_eq!(after("a.rs", code, "gccgcc"), code);
    assert_eq!(
        after("a.rs", code, "gcj"),
        "fn f() {\n    |// a();\n    // b();\n}\n"
    );
}

#[test]
fn functions_and_arguments_are_objects() {
    let code = "fn a() {\n    x|();\n}\n\nfn b() {}\n";
    assert_eq!(after("a.rs", code, "daf"), "|\nfn b() {}\n");
    assert_eq!(after("a.rs", code, "dif"), "fn a() {\n|}\n\nfn b() {}\n");
    assert_eq!(after("a.rs", "f(a, b|b, c);\n", "daa"), "f(a, |c);\n");
    assert_eq!(after("a.rs", "f(a, b|b, c);\n", "ciaX"), "f(a, X|, c);\n");
}

#[test]
fn marks_remember_a_place_while_text_moves() {
    check("a\nb\nc|c\n", "maggOnew<Esc>`a", "new\na\nb\nc|c\n");
    check("a\nb\n  c|c\n", "magg'a", "a\nb\n  |cc\n");
    check("one\nt|wo\nthree\n", "ix<Esc>gg`.", "one\nt|xwo\nthree\n");
}

#[test]
fn the_last_selection_follows_the_text() {
    check(
        "a\nb\n|c\nd\ne\n",
        "Vj<Esc>ggOnew<Esc>gvd",
        "new\na\nb\n|e\n",
    );
    check("a\n|b\nc\nd", "Vj<Esc>ggdd'>x", "b\n|\nd");
    // 选中的都删掉了，也还有个地方可去。
    check("a\nb\n|c\nd", "VGdgg'<", "a\n|b");
    // 撤销之后又回来了。
    check("a\n|b\nc\nd\n", "VjdugvJ", "a\nb| c\nd\n");
}

#[test]
fn carets_that_end_up_together_are_one() {
    for (keys, expected) in [
        ("d0", "|baz end\n"),
        ("diw", "| end\n"),
        ("db", "|baz end\n"),
        ("dd", "|"),
        ("yiwP", "foobarba|zfoobarbaz end\n"),
        ("gUiw", "|FOOBARBAZ end\n"),
        ("ysiw)", "|(foobarbaz) end\n"),
    ] {
        let mut vim = Vim::open("a.txt", "foobarbaz end\n", (0, 3));
        let carets = vec![Cursor::at((0, 3)), Cursor::at((0, 6))];
        vim.tab_mut().set_cursors(carets);
        vim.press(keys);
        assert_eq!(vim.shown(), expected, "{keys}");
    }
}

#[test]
fn overlapping_edits_lose_no_text() {
    let cases = [
        ("foo bar baz end\n", "gU2w", "|FOO BAR BAZ end\n"),
        ("foo bar baz end\n", "d2w", "|end\n"),
        ("foo bar baz end\n", "ys2w)", "|(foo bar baz) end\n"),
        ("foo bar baz end\n", "5rx", "xxxx|xxxxxaz end\n"),
        ("foo bar baz end\n", "5~", "FOO B|AR Baz end\n"),
    ];
    for (text, keys, expected) in cases {
        let mut vim = Vim::open("a.txt", text, (0, 0));
        let carets = vec![Cursor::at((0, 0)), Cursor::at((0, 4))];
        vim.tab_mut().set_cursors(carets.clone());
        vim.press(keys);
        assert_eq!(vim.shown(), expected, "{keys}");
        vim.press("u");
        assert_eq!(vim.tab().buffer.text(), text, "{keys}");
    }

    let mut vim = Vim::open("a.txt", "a\nb\nc\nd\n", (0, 0));
    let carets = vec![Cursor::at((0, 0)), Cursor::at((1, 0))];
    vim.tab_mut().set_cursors(carets);
    vim.press("J");
    assert_eq!(vim.tab().buffer.text(), "a b c\nd\n");
}

#[test]
fn typing_over_a_closing_bracket_is_part_of_the_same_insertion() {
    let mut vim = Vim::open("a.rs", "a\nb\n", (0, 0));
    vim.press("Afoo();<Esc>");
    assert_eq!(vim.shown(), "afoo()|;\nb\n");
    vim.press("j.");
    assert_eq!(vim.shown(), "afoo();\nbfoo()|;\n");
    vim.press("uu");
    assert_eq!(vim.tab().buffer.text(), "a\nb\n");
}

#[test]
fn repeating_an_edit_up_to_a_match_searches_again() {
    check("|foo aaa foo b foo\n", "wbd*.", "|foo\n");
    check("|a x b x c x d\n", "/x<CR>0dn.", "|x c x d\n");
}

#[test]
fn a_search_prompt_belongs_to_its_tab() {
    let mut vim = Vim::open("a.txt", &"x\n".repeat(50), (40, 0));
    vim.press("/");
    vim.editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("b.txt"),
        content: "a\nx\n".to_string(),
    });
    vim.press("x");
    assert_eq!(vim.tab().buffer.cursor(), (1, 0));
    vim.press("<Esc>");
    assert_eq!(vim.tab().buffer.cursor(), (1, 0));

    // 开着的时候别的程序把文件改短了。
    let mut vim = Vim::open("a.txt", &"x\n".repeat(50), (40, 0));
    vim.press("/");
    let config = vim.editor.config.clone();
    vim.tab_mut().reload_from_content("x", &config);
    vim.press("x<Esc>");
    assert_eq!(vim.tab().buffer.cursor(), (0, 0));
}

#[test]
fn searching_backward_shows_where_enter_goes() {
    let mut vim = Vim::open("a.txt", "foo\n\n\nfoo\n", (1, 0));
    vim.press("?foo");
    assert_eq!(vim.tab().buffer.cursor(), (0, 0));
    vim.press("<CR>");
    assert_eq!(vim.tab().buffer.cursor(), (0, 0));
}

#[test]
fn yanked_text_is_shared_with_other_programs() {
    let mut vim = Vim::open("a.txt", "one two\n", (0, 0));
    vim.press("yw");
    assert_eq!(vim.clipboard, "one ");
    // 删掉的、放进有名字的寄存器的，不动系统剪贴板。
    vim.press("dw\"ayw");
    assert_eq!(vim.clipboard, "one ");
    vim.clipboard = "outside".to_string();
    vim.press("P");
    assert_eq!(vim.shown(), "tw|otwo\n");
    vim.press("\"+P");
    assert_eq!(vim.shown(), "twoutsid|eotwo\n");
}

#[test]
fn text_stays_as_typed_when_vim_mode_is_off() {
    let mut editor = EditorState::new(EditorConfig::default());
    editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("a.txt"),
        content: "abc\n".to_string(),
    });
    assert_eq!(editor.vim_mode(0), None);
}
