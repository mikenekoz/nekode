# nekode-tree-sitter

A modified copy of [tree-sitter](https://github.com/tree-sitter/tree-sitter) 0.27.3, made for the
[nekode](https://github.com/mikenekoz/nekode) editor. Syntax nodes with identical content are stored
once, so the trees of large files take less than half the memory. The changes are marked with
`nekode` in the C sources. The `wasm` and `bindgen` features are left out.

The library is still called `tree_sitter`:

```toml
tree-sitter = { package = "nekode-tree-sitter", version = "0.27.3" }
```

For anything other than nekode, you most likely want the original
[`tree-sitter`](https://crates.io/crates/tree-sitter) crate. All credit goes to its authors; the
license is the same (MIT).
