use super::*;

/// `name` 在 `source` 里第一次出现的地方声明的符号。
fn symbol(file: &str, source: &str, name: &str) -> Symbol {
    let at = source.find(name).expect("the name is in the source");
    let file = SourceFile::parse(Path::new(file), Rope::from_str(source)).unwrap();
    file.symbol_at(source[..at].chars().count()).unwrap()
}

fn signature(symbol: &Symbol) -> String {
    let lines = symbol.signature.iter().map(|line| line.text.as_str());
    lines.collect::<Vec<_>>().join("\n")
}

/// 写法里提到的类型。
fn types(source: &str, symbol: &Symbol) -> Vec<String> {
    let names = symbol.type_names.iter().map(|at| {
        let rest = source.chars().skip(*at);
        rest.take_while(|ch| ch.is_alphanumeric()).collect()
    });
    names.collect()
}

const RUST: &str = "\
/// SHA-256 of what a value is computed from.
pub type Digest = [u8; 32];

/// A value of one rank.
/// Ids are not reused.
#[derive(Clone, Copy)]
pub struct ValueId(pub u64);

pub struct Values {
    entries: BTreeMap<ValueId, Entry>, // by id
    /// 摘要 → 编号
    pub by_digest: HashMap<Digest, ValueId>,
    next: u64,
}

impl Values {
    // -----------------
    /// Hold it.
    pub fn open(
        &mut self,
        info: Info,
    ) -> (ValueId, bool)
    where
        Self: Sized,
    {
        let fresh = ValueId(1);
        (fresh, true)
    }
}

trait Store {
    fn get(&self, id: ValueId) -> Option<Self>;
}

pub const UNIT: u64 = 256 << 10;
";

#[test]
fn a_rust_field_shows_its_source_comment_and_types() {
    let field = symbol("a.rs", RUST, "by_digest");
    assert_eq!(field.kind, SymbolKind::Other);
    assert_eq!(signature(&field), "pub by_digest: HashMap<Digest, ValueId>");
    assert_eq!(field.comment, "摘要 → 编号");
    assert_eq!(types(RUST, &field), ["HashMap", "Digest", "ValueId"]);
    let line = &field.signature[0];
    let colored = line
        .highlights
        .iter()
        .map(|span| &line.text[span.start..span.end]);
    assert!(
        colored.clone().any(|text| text == "Digest"),
        "{:?}",
        colored.collect::<Vec<_>>()
    );

    let field = symbol("a.rs", RUST, "entries");
    assert_eq!(field.comment, "by id");
    // 上一个字段后面的注释不是它的，没有注释就是没有。
    assert_eq!(symbol("a.rs", RUST, "next").comment, "");
}

#[test]
fn functions_leave_out_the_body() {
    let open = symbol("a.rs", RUST, "open");
    let expected = "pub fn open(\n    &mut self,\n    info: Info,\n) -> (ValueId, bool)\nwhere\n    Self: Sized";
    assert_eq!(signature(&open), expected);
    assert_eq!(open.comment, "Hold it.");
    assert_eq!(open.kind, SymbolKind::Function);
    assert_eq!(types(RUST, &open), ["Info", "ValueId", "Sized"]);
    assert_eq!(symbol("a.rs", RUST, "get").kind, SymbolKind::Abstract);
}

#[test]
fn types_are_summed_up_in_one_line() {
    let summary = |file, source, name| {
        let symbol = symbol(file, source, name);
        assert_eq!(symbol.kind, SymbolKind::Type);
        (symbol.summary.text, symbol.detail)
    };
    let expect = |text: &str, detail| (text.to_string(), detail);
    use TypeDetail::{Complete, HasMembers, NameOnly};
    assert_eq!(
        summary("a.rs", RUST, "Digest"),
        expect("Digest = [u8; 32]", Complete)
    );
    assert_eq!(
        summary("a.rs", RUST, "ValueId"),
        expect("ValueId(u64)", Complete)
    );
    assert_eq!(
        summary("a.rs", RUST, "Values"),
        expect("Values struct", HasMembers)
    );
    assert_eq!(
        summary("a.go", GO, "Key struct"),
        expect("Key struct", HasMembers)
    );
    assert_eq!(summary("a.go", GO, "Dir"), expect("Dir string", Complete));
    assert_eq!(
        summary("a.h", C, "Window;"),
        expect("Window struct", NameOnly)
    );
    assert_eq!(
        summary("a.h", C, "Stamp"),
        expect("Stamp = unsigned int", Complete)
    );
    assert_eq!(
        summary("a.h", C, "Callback"),
        expect("void (*Callback) (int code)", Complete)
    );
    let id = symbol("a.rs", RUST, "ValueId");
    assert_eq!(id.comment, "A value of one rank.\nIds are not reused.");
}

#[test]
fn locals_and_constants_leave_it_to_the_server() {
    for (file, source, name) in [
        ("a.rs", RUST, "fresh"),
        ("a.rs", RUST, "info"),
        ("a.go", GO, "idles"),
        ("a.go", GO, "key K"),
        ("a.c", C, "local"),
        ("a.c", C, "code"),
    ] {
        assert_eq!(symbol(file, source, name).kind, SymbolKind::Local, "{name}");
    }
    for (file, source, name) in [
        ("a.rs", RUST, "UNIT"),
        ("a.go", GO, "Max"),
        ("a.c", C, "NONE"),
    ] {
        assert_eq!(
            symbol(file, source, name).kind,
            SymbolKind::Constant,
            "{name}"
        );
    }
}

const GO: &str = "\
package http

// Key is the map key version of Method.
type Key struct {
	proxy string
}

type Dir string

const Max = 5

type Transport struct {
	idleConn     map[Key][]*Conn // most recently used at end
	lru          LRU
}

// take gets one.
func (t *Transport) take(key Key) (conn *Conn, err error) {
	idles := t.idleConn[key]
	return nil, nil
}

type Handler interface {
	Serve(Writer, *Request)
}
";

#[test]
fn go_declarations_are_read_the_same_way() {
    let field = symbol("a.go", GO, "idleConn");
    assert_eq!(signature(&field), "idleConn map[Key][]*Conn");
    assert_eq!(field.comment, "most recently used at end");
    assert_eq!(types(GO, &field), ["Key", "Conn"]);
    assert_eq!(symbol("a.go", GO, "lru").comment, "");

    let take = symbol("a.go", GO, "take(");
    assert_eq!(
        signature(&take),
        "func (t *Transport) take(key Key) (conn *Conn, err error)"
    );
    assert_eq!(take.comment, "take gets one.");
    assert_eq!(types(GO, &take), ["Key", "Conn", "error"]);

    let key = symbol("a.go", GO, "Key struct");
    assert_eq!(signature(&key), "type Key struct {\n\tproxy string\n}");
    assert_eq!(key.comment, "Key is the map key version of Method.");
    assert_eq!(symbol("a.go", GO, "Serve").kind, SymbolKind::Abstract);
}

const C: &str = "\
typedef struct _Window Window;
typedef unsigned int Stamp;
typedef void (*Callback) (int code);

enum { NONE, SOME };

struct _Display {
  int filter; /* unused */
  /* Our best guess as to the focused window,
   * and when it was.
   */
  Window *focus;
};

/**
 * display_get:
 * @display: a display
 */
static Window *
display_get (Display *display)
{
  Window *local = display->focus;
  return local;
}

#define UNREF(x) \\
  unref (x)
";

#[test]
fn c_declarations_are_read_the_same_way() {
    let focus = symbol("a.h", C, "focus;");
    assert_eq!(signature(&focus), "Window *focus");
    let comment = "Our best guess as to the focused window,\nand when it was.";
    assert_eq!(focus.comment, comment);
    assert_eq!(types(C, &focus), ["Window"]);
    assert_eq!(symbol("a.h", C, "filter").comment, "unused");

    let get = symbol("a.c", C, "display_get (");
    assert_eq!(
        signature(&get),
        "static Window *\ndisplay_get (Display *display)"
    );
    assert_eq!(get.comment, "display_get:\n@display: a display");
    assert_eq!(types(C, &get), ["Window", "Display"]);
    assert_eq!(
        signature(&symbol("a.c", C, "UNREF")),
        "#define UNREF(x) \\\n  unref (x)"
    );
}

#[test]
fn a_long_struct_only_shows_its_beginning() {
    let fields: String = (0..50).map(|n| format!("    field{n}: u8,\n")).collect();
    let source = format!("struct Long {{\n{fields}}}\n");
    let shown = signature(&symbol("a.rs", &source, "Long"));
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines.len(), 14);
    assert_eq!((lines[0], lines[11]), ("struct Long {", "    field10: u8,"));
    assert_eq!(lines[12..], ["    …", "}"]);
}

#[test]
fn a_place_without_a_declaration_has_no_symbol() {
    let file = |name: &str, text: &str| SourceFile::parse(Path::new(name), Rope::from_str(text));
    assert!(file("a.py", "x = 1\n").is_none());
    let file = file("a.rs", "// only a comment\n").unwrap();
    assert_eq!(file.symbol_at(3), None);
    assert_eq!(file.symbol_at(999), None);
}

/// 一行里能点的类型名，以及它们在源码里是不是真的写在那里。
fn type_names(source: &str, line: &CodeLine) -> Vec<String> {
    let names = line.type_names.iter().map(|name| {
        let shown = line.text[name.range.clone()].to_string();
        let there: String = source
            .chars()
            .skip(name.at)
            .take(shown.chars().count())
            .collect();
        assert_eq!(shown, there);
        shown
    });
    names.collect()
}

#[test]
fn type_names_know_where_they_are_written() {
    // 前面有中文，字符数和字节数不一样。
    let source = format!("// 按摘要找\n{RUST}");
    let field = symbol("a.rs", &source, "by_digest");
    assert_eq!(
        type_names(&source, &field.signature[0]),
        ["HashMap", "Digest", "ValueId"]
    );
    let open = symbol("a.rs", &source, "open");
    assert_eq!(type_names(&source, &open.signature[2]), ["Info"]);
    assert_eq!(type_names(&source, &open.signature[3]), ["ValueId"]);

    let values = symbol("a.rs", &source, "Values");
    let lines = values
        .signature
        .iter()
        .map(|line| type_names(&source, line).join(" "));
    let expected = [
        "Values",
        "BTreeMap ValueId Entry",
        "",
        "HashMap Digest ValueId",
        "",
        "",
    ];
    assert_eq!(lines.collect::<Vec<_>>(), expected);
    assert_eq!(type_names(&source, &values.summary), ["Values"]);
    let field = symbol("a.go", GO, "idleConn");
    // 对齐用的空格去掉以后，位置也跟着挪。
    assert_eq!(type_names(GO, &field.signature[0]), ["Key", "Conn"]);
}

#[test]
fn functions_are_told_apart_from_fields() {
    let source = "struct A {\n  int count;\n  Window *(*find) (int id);\n};\nWindow *get (int id);\nWindow *current;\n";
    for (name, kind) in [
        ("count", SymbolKind::Other),
        ("get", SymbolKind::Function),
        ("current", SymbolKind::Other),
        ("A {", SymbolKind::Type),
    ] {
        assert_eq!(symbol("a.h", source, name).kind, kind, "{name}");
    }
}
