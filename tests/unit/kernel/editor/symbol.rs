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
    let fields: String = (0..500).map(|n| format!("    field{n}: u8,\n")).collect();
    let source = format!("struct Long {{\n{fields}}}\n");
    let shown = signature(&symbol("a.rs", &source, "Long"));
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines.len(), 100);
    assert_eq!((lines[0], lines[97]), ("struct Long {", "    field96: u8,"));
    assert_eq!(lines[98..], ["    …", "}"]);
}

#[test]
fn a_place_without_a_declaration_has_no_symbol() {
    let file = |name: &str, text: &str| SourceFile::parse(Path::new(name), Rope::from_str(text));
    assert!(file("a.java", "class A {}\n").is_none());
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

#[test]
fn outline_items_know_where_their_names_are() {
    let names = |file: &str, source: &str| {
        let file = SourceFile::parse(Path::new(file), Rope::from_str(source)).unwrap();
        let items = file.outline().into_iter().map(|item| {
            let place = file.name_of(&item).map(|at| {
                let (line, start) = (file.rope().char_to_line(at), file.rope().char_to_line(at));
                (line, at - file.rope().line_to_char(start))
            });
            (item.name, place)
        });
        items.collect::<Vec<_>>()
    };
    let item = |name: &str, line, column| (name.to_string(), Some((line, column)));
    let rust = "// 注释\nimpl Values {\n    pub fn open(open: u8) {}\n}\nstruct Entry;\n";
    let expected = [
        ("Values".to_string(), None),
        item("open", 2, 11),
        item("Entry", 4, 7),
    ];
    assert_eq!(names("a.rs", rust), expected);
    // 接收者和方法同名，要的是方法。
    let go = "package a\n\nfunc (take *T) take() {}\n\ntype Key struct{}\n";
    assert_eq!(names("a.go", go), [item("take", 2, 15), item("Key", 4, 5)]);
    let c = "static Window *\ndisplay_get (Display *d)\n{\n}\n\nvoid Foo::bar() {}\n";
    assert_eq!(
        names("a.cpp", c),
        [item("display_get", 1, 0), item("Foo::bar", 5, 10)]
    );
}

const PYTHON: &str = "\
from __future__ import annotations

import torch
from .kinds import (
    Kind,
)

LIMIT = 256 << 10
Digest: TypeAlias = bytes
\"\"\"SHA-256 of what a value is computed from.\"\"\"
type Pair = tuple[Digest, int]
Backend = Literal[
    \"native\",
    \"remote\",
]
LOGGER = logging.getLogger


# Held by a rank.
@dataclass(frozen=True)
class Entry(Base, metaclass=Meta):
    \"\"\"What is held.

    More about it.
    \"\"\"

    digest: Digest
    # 有几个人在用
    holders: int = 0  # who reads it
    parts: list[Entry] = field(
        default_factory=list,
    )
    \"\"\"What it is made of.\"\"\"


class Mode(str, Enum):
    FULL = 1


class Values:
    def __init__(self, size: int) -> None:
        self.by_digest: dict[Digest, Entry] = {}
        if size:
            self.stats = Entry(b'')
        self.stats = None

    @property
    def usage(self) -> int:
        \"\"\"How much is used.\"\"\"
        return len(self.by_digest)

    async def open(
        self,
        entry: Entry,
        *,
        device: torch.Tensor | None = None,
    ) -> Pair:
        found = self.by_digest.get(entry.digest)
        return found

    def __len__(self): return 0


class Store(Protocol):
    def get(self, key: str) -> Entry: ...
";

fn python(name: &str) -> Symbol {
    symbol("a.py", PYTHON, name)
}

#[test]
fn python_fields_and_attributes_show_their_annotations_and_comments() {
    let holders = python("holders: int");
    assert_eq!(holders.kind, SymbolKind::Other);
    assert_eq!(
        signature(&holders),
        "holders: int = 0  # who reads it"
            .split("  #")
            .next()
            .unwrap()
    );
    assert_eq!(holders.comment, "有几个人在用");
    assert!(!holders.is_untyped && holders.type_names.is_empty());

    let parts = python("parts: list");
    assert_eq!(parts.comment, "What it is made of.");
    assert_eq!(types(PYTHON, &parts), ["Entry"]);
    assert!(signature(&parts).starts_with("parts: list[Entry] = field(\n    default_factory"));

    // `self.x` 说的是 x。
    let by_digest = python("by_digest: dict");
    assert_eq!(by_digest.name, "by_digest");
    assert_eq!(
        signature(&by_digest),
        "self.by_digest: dict[Digest, Entry] = {}"
    );
    assert_eq!(types(PYTHON, &by_digest), ["Digest", "Entry"]);
    let stats = python("stats = Entry");
    assert!(stats.is_untyped);
    assert_eq!(signature(&stats), "self.stats = Entry(b'')");
}

#[test]
fn python_functions_leave_out_the_body() {
    let open = python("open(");
    assert_eq!(open.kind, SymbolKind::Function);
    let expected = "async def open(\n    self,\n    entry: Entry,\n    *,\n    device: torch.Tensor | None = None,\n) -> Pair";
    assert_eq!(signature(&open), expected);
    assert_eq!(types(PYTHON, &open), ["Entry", "Tensor", "Pair"]);

    let usage = python("usage(");
    assert_eq!(signature(&usage), "@property\ndef usage(self) -> int");
    assert_eq!(usage.comment, "How much is used.");
    assert_eq!(python("get(self").kind, SymbolKind::Abstract);
}

#[test]
fn python_classes_list_fields_attributes_and_methods() {
    let entry = python("Entry(Base");
    assert_eq!(
        (entry.kind, entry.detail),
        (SymbolKind::Type, TypeDetail::HasMembers)
    );
    assert_eq!(entry.comment, "What is held.\n\nMore about it.");
    let expected = [
        "@dataclass(frozen=True)",
        "class Entry(Base, metaclass=Meta):",
        "    digest: Digest",
        "    # 有几个人在用",
        "    holders: int = 0  # who reads it",
        "    parts: list[Entry] = field(…",
        "    \"\"\"What it is made of.\"\"\"",
    ];
    assert_eq!(signature(&entry).lines().collect::<Vec<_>>(), expected);
    assert_eq!(type_names(PYTHON, &entry.signature[1]), ["Entry", "Base"]);
    assert_eq!(type_names(PYTHON, &entry.signature[2]), ["Digest"]);

    let values = python("Values:");
    let expected = [
        "class Values:",
        "    self.by_digest: dict[Digest, Entry] = {}",
        "    self.stats = Entry(b'')",
        "    def __init__(self, size: int) -> None",
        "    @property",
        "    def usage(self) -> int",
        "    async def open(self, entry: Entry, *, device: torch.Tensor | None = None,) -> Pair",
    ];
    assert_eq!(signature(&values).lines().collect::<Vec<_>>(), expected);
    assert_eq!(
        type_names(PYTHON, &values.signature[6]),
        ["Entry", "Tensor", "Pair"]
    );
    assert_eq!(python("Mode(").summary.text, "Mode enum");
    assert_eq!(values.summary.text, "Values class");
}

#[test]
fn python_aliases_and_locals_are_told_apart() {
    let digest = python("Digest: TypeAlias");
    assert_eq!(
        (digest.kind, digest.detail),
        (SymbolKind::Type, TypeDetail::Complete)
    );
    assert_eq!(digest.summary.text, "Digest = bytes");
    assert_eq!(digest.comment, "SHA-256 of what a value is computed from.");
    let pair = python("Pair = tuple");
    assert_eq!(pair.summary.text, "Pair = tuple[Digest, int]");
    assert_eq!(type_names(PYTHON, &pair.summary), ["Pair", "Digest"]);
    let backend = python("Backend");
    assert_eq!(backend.kind, SymbolKind::Type);
    assert_eq!(
        backend.summary.text,
        "Backend = Literal[\"native\", \"remote\"]"
    );
    for name in ["LIMIT", "LOGGER"] {
        assert_eq!(python(name).kind, SymbolKind::Other);
    }
    for name in ["found = ", "entry: Entry,\n", "size: int", "Kind,"] {
        assert_eq!(python(name).kind, SymbolKind::Local, "{name}");
    }
}

#[test]
fn importing_a_name_is_not_using_it() {
    let mentions = |file: &str, source: &str| {
        let file = SourceFile::parse(Path::new(file), Rope::from_str(source)).unwrap();
        let rows = (0..file.rope().len_lines()).filter(|row| file.is_mention(*row));
        rows.collect::<Vec<_>>()
    };
    assert_eq!(mentions("a.py", PYTHON), [2, 3, 4, 5]);
    let rust = "use a::{\n    B,\n};\n\nimpl B {\n    fn c() {}\n}\n";
    assert_eq!(mentions("a.rs", rust), [0, 1, 2, 4]);
}
