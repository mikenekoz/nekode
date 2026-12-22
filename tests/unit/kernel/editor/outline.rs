use super::*;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

fn outline(file: &str, content: &str) -> Vec<OutlineItem> {
    let tab = EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from(file),
        content,
        &EditorConfig::default(),
    );
    outline_for_tab(&tab)
}

/// 每项写成 `缩进 + 种类 + 名字`，一眼能看出层级。
fn shape(file: &str, content: &str) -> Vec<String> {
    outline(file, content)
        .into_iter()
        .map(|item| {
            let kind = match item.kind {
                OutlineKind::Function => "fn",
                OutlineKind::Type => "type",
                OutlineKind::Group => "group",
                OutlineKind::Heading => "#",
            };
            format!("{}{kind} {}", "  ".repeat(item.level), item.name)
        })
        .collect()
}

#[test]
fn rust_nests_methods_under_impl_and_skips_function_bodies() {
    let source = "\
struct Point { x: i32 }
impl Point {
    fn new() -> Self { fn inner() {} todo!() }
}
impl<T: Copy> From<T> for Point { fn from(t: T) -> Self { todo!() } }
trait Shape { fn area(&self) -> f64; }
mod tests { fn works() {} }
const LIMIT: usize = 3;
fn main() {}
";
    assert_eq!(
        shape("a.rs", source),
        [
            "type Point",
            "group Point",
            "  fn new",
            "group From<T> for Point",
            "  fn from",
            "type Shape",
            "  fn area",
            "group tests",
            "  fn works",
            "fn main",
        ]
    );
}

#[test]
fn python_finds_decorated_and_nested_definitions() {
    let source = "\
@cached
def load(): pass

class Store:
    x = 1
    @property
    def size(self): return 0
    class Meta: pass
";
    assert_eq!(
        shape("a.py", source),
        ["fn load", "type Store", "  fn size", "  type Meta"]
    );
}

#[test]
fn go_lists_functions_methods_and_types() {
    let source = "\
package main
type Server struct{ port int }
type ( A int; B interface{ Run() } )
func (s *Server) Run() {}
func main() {}
";
    assert_eq!(
        shape("a.go", source),
        ["type Server", "type A", "type B", "fn Run", "fn main"]
    );
}

#[test]
fn typescript_finds_exports_and_arrow_functions() {
    let source = "\
export interface Props { a: number }
export const render = (p: Props) => 1;
const plain = 3;
export default class App { run() {} }
namespace Util { export function go() {} }
type Id = string;
enum Color { Red }
";
    assert_eq!(
        shape("a.ts", source),
        [
            "type Props",
            "fn render",
            "type App",
            "  fn run",
            "group Util",
            "  fn go",
            "type Id",
            "type Color",
        ]
    );
}

#[test]
fn cpp_unwraps_declarators_and_ignores_plain_fields() {
    let source = "\
#ifdef X
static int *lookup(int key) { return 0; }
#endif
namespace geo {
class Box {
 public:
  int width;
  int area() const;
  ~Box() {}
};
template <typename T> T max(T a, T b) { return a; }
}
void geo::Box::reset() {}
typedef struct { int a; } Pair;
struct Box other;
";
    assert_eq!(
        shape("a.cpp", source),
        [
            "fn lookup",
            "group geo",
            "  type Box",
            "    fn area",
            "    fn ~Box",
            "  fn max",
            "fn geo::Box::reset",
            "type Pair",
        ]
    );
}

#[test]
fn java_nests_members() {
    let source = "\
public class App {
  private int n;
  App() {}
  void run() {}
  enum Mode { ON; int code() { return 1; } }
}
";
    assert_eq!(
        shape("App.java", source),
        [
            "type App",
            "  fn App",
            "  fn run",
            "  type Mode",
            "    fn code",
        ]
    );
}

#[test]
fn markdown_uses_headings_outside_code_fences() {
    let source = "\
# Title
text
## Install ##
```bash
# not a heading
```
### macOS
## Usage
#hashtag
";
    let items = outline("a.md", source);
    let shape: Vec<_> = items
        .iter()
        .map(|item| (item.name.as_str(), item.level, item.line, item.end_line))
        .collect();
    assert_eq!(
        shape,
        [
            ("Title", 0, 0, usize::MAX),
            ("Install", 1, 2, 6),
            ("macOS", 2, 6, 6),
            ("Usage", 1, 7, usize::MAX),
        ]
    );
}

#[test]
fn cuda_functions_are_listed_despite_macros_and_pragmas() {
    let source = "#pragma once\nstruct __align__(8) A { __device__ int get() { return 1; } };\nDEV int add(int a) { asm(\"x\" : R(\"=r\", a)); return a; }\ntemplate <int N> __global__ void run(int* a) {\n  for (;;)\n    #pragma unroll\n    for (;;) a[0] = unsigned(a[1]);\n}\n";
    assert_eq!(
        shape("a.cu", source),
        ["type A", "  fn get", "fn add", "fn run"]
    );
}

#[test]
fn build_files_and_lua_list_what_they_define() {
    let cmake =
        "if(X)\n  function(add_kernel name)\n  endfunction()\nendif()\nmacro(m)\nendmacro()\n";
    assert_eq!(shape("CMakeLists.txt", cmake), ["fn add_kernel", "fn m"]);
    let make = "CC := cc\n.PHONY: all\nall: a.o\n\techo\na.o b.o: a.c\n\tcc\n";
    assert_eq!(shape("Makefile", make), ["fn all", "fn a.o b.o"]);
    let docker = "FROM python:3.11 AS build\nRUN ls\nFROM debian:12\n";
    assert_eq!(
        shape("Dockerfile", docker),
        ["group build", "group debian:12"]
    );
    let lua = "local function f() end\nfunction M.g() end\nlocal x = 1\n";
    assert_eq!(shape("a.lua", lua), ["fn f", "fn M.g"]);
}

#[test]
fn data_files_have_no_outline() {
    assert!(outline("a.json", "{\"a\": 1}").is_empty());
    assert!(outline("a.txt", "hello").is_empty());
}

#[test]
fn index_at_line_picks_the_innermost_item() {
    let source = "struct A;\nimpl A {\n    fn one() {\n    }\n\n    fn two() {}\n}\nfn main() {}\n";
    let items = outline("a.rs", source);
    let name_at = |line| outline_index_at(&items, line).map(|i| items[i].name.as_str());
    assert_eq!(name_at(3), Some("one"));
    // 两个方法之间的空行仍属于 impl 块。
    assert_eq!(name_at(4), Some("A"));
    assert_eq!(name_at(5), Some("two"));
    assert_eq!(name_at(7), Some("main"));
    assert_eq!(name_at(8), None);

    let chain = |line| -> Vec<&str> {
        let found = outline_ancestors_at(&items, line);
        found.iter().map(|&i| items[i].name.as_str()).collect()
    };
    assert_eq!(chain(5), ["A", "two"]);
    assert_eq!(chain(7), ["main"]);
    assert!(chain(8).is_empty());
}
