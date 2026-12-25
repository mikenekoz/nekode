<div align="center">

# nekode

[![Rust](https://img.shields.io/badge/Language-Rust-orange.svg)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![English](https://img.shields.io/badge/README-English-green.svg)](README.md)
[![Chinese](https://img.shields.io/badge/README-中文-red.svg)](README_zh.md)

</div>

`nekode` is a modern, high-performance TUI (Terminal User Interface) text editor written in Rust. It used to be called `zcode`.

![The nekode start page in Ghostty](img/main_UI.png)

*The start page in Ghostty. The picture on the right is the user's own, set with `ui.start_picture` and turned into pixel art by nekode; it is not shipped with the program. Hatsune Miku © Crypton Future Media, INC.*

## Table of Contents

- [Quick Start](#quick-start)
- [Install](#install)
- [Usage Guide](#usage-guide)
  - [Keybindings](#keybindings)
  - [Command Line](#command-line)
  - [Vim Mode](#vim-mode)
  - [Reviewing Changes](#reviewing-changes)
  - [Notes](#notes)
  - [Mouse Support](#mouse-support)
- [Core Features](#core-features)
- [Configuration](#configuration)
- [Troubleshooting](#troubleshooting)
- [Development](#development)
- [License](#license)

## Quick Start

### Prerequisites

* macOS or Linux; Windows is not supported
* [Rust toolchain](https://rustup.rs/) 1.93 or newer (inside the repository, the version pinned in `rust-toolchain.toml` is used automatically)
* A C compiler for building the tree-sitter grammars: `gcc` or `clang` on Linux, `xcode-select --install` on macOS
* A terminal font with Nerd Font glyphs (recommended for UI icons)
* Optional (for LSP features): `rust-analyzer`, `gopls`, `ty` (or `pyright-langserver`), `typescript-language-server`, `clangd`, `jdtls`

### Launching the Editor

Run the following command in the project root:

```bash
# 1. Open current directory
cargo run

# 2. Open current directory (explicit)
cargo run -- .

# 3. Open a specific file; one that does not exist yet starts empty and is created when you save
cargo run -- src/main.rs

# 4. Review a commit
cargo run -- --review HEAD
```

### Recommended: Release Mode

For the best performance and smoothest experience (avoiding potential debug-build lag), use release mode:

```bash
cargo run --release -- .
```

## Install

Build and install `nekode` to your Cargo bin directory (usually `~/.cargo/bin`):

```bash
cargo install --path . --locked --bin nekode
nekode
```

Alternatively, use the helper script:

```bash
./install.sh --user
# or: sudo ./install.sh --system
```

If you use `./install.sh --user`, make sure `~/.local/bin` is in your `PATH`.

## Usage Guide

### Keybindings

These are the defaults. Every binding can be changed in `setting.json` (see [Keybinding configuration](#keybinding-configuration)).

**General**

| Key | Action |
| --- | --- |
| `Ctrl + q` | Quit (asks first if there are unsaved changes) |
| `Ctrl + s` | Save current file, adding a newline at the end if there is none |
| `Ctrl + n` | Create a file and open it, next to the file being edited; right after a click in the explorer, in the selected folder |
| `Ctrl + p` | Quick open: type part of a file name to find and open it; `name:line` goes straight to that line |
| `F1` / `Ctrl + Shift + p` | Open the command line (see [Command Line](#command-line)) |
| `Ctrl + ,` | Open `setting.json` |
| `F9` / `Ctrl + b` | Toggle sidebar |
| `Ctrl + Shift + e` | Focus Explorer |
| `Ctrl + Shift + f` | Open the global search overlay, searching for the selected text if there is any |
| `Ctrl + j` | Open the diagnostics (Problems) overlay |
| `F8` / `Shift + F8` | Go to the next / previous problem |
| `F7` / `Shift + F7` | Go to the next / previous uncommitted change |
| `F6` | Show / hide the old code of the change at the cursor |
| `Ctrl + Shift + d` | Review all uncommitted changes (see [Reviewing Changes](#reviewing-changes)) |
| `F4` / `Shift + F4` | Write a note about the selected code / list all notes (see [Notes](#notes)) |
| `Ctrl + o` / `Alt + ←` | Go back to where you were before a jump |
| `Ctrl + i` / `Alt + →` | Go forward (`Ctrl + i` needs a terminal with the enhanced keyboard protocol) |
| `Esc` | Close the current overlay / search bar / completion, etc. |

**Tabs**

| Key | Action |
| --- | --- |
| `Ctrl + w` | Close current tab (asks first if it has unsaved changes) |
| `Ctrl + Tab` | Next tab |
| `Ctrl + Shift + Tab` | Previous tab |

**Editing**

| Key | Action |
| --- | --- |
| `Ctrl + a` | Select all |
| `Ctrl + c` / `x` / `v` | Copy / Cut / Paste |
| `Ctrl + Shift + c` | Copy with location: the selected lines in full, headed by their file and line numbers; without a selection, the current line |
| `Ctrl + z` | Undo |
| `Ctrl + y` / `Ctrl + Shift + z` | Redo |
| `Ctrl + k` | Delete to end of line |
| `Ctrl + Shift + k` | Delete line |
| `Tab` | Insert one indent level, or indent the selected lines; in a snippet, jump to the next placeholder; right before an auto-closed bracket or quote, step over it, one at a time |
| `Shift + Tab` | Remove one indent level; in a snippet, jump to the previous placeholder |
| `Ctrl + /` | Comment / uncomment the current or selected lines |
| `Alt + ↑` / `↓` | Move the current or selected lines up / down |
| `Shift + Alt + ↑` / `↓` | Copy the current or selected lines up / down |

**Cursor & Selection**

| Key | Action |
| --- | --- |
| `Ctrl + ←` / `→`, `Alt + b` / `f` | Move by word (in macOS terminals, `Option + ←` / `→`) |
| `Ctrl + Home` / `End` | Go to start / end of file |
| `Shift + Arrows` / `Home` / `End` | Extend selection |
| `Ctrl + Shift + ←` / `→` | Extend selection by word |
| `PageUp` / `PageDown` | Page up / down |
| A bracket or quote with a selection | Wrap the selection in the pair |

**Multiple Cursors**

| Key | Action |
| --- | --- |
| `Ctrl + d` | Add cursor at next match |
| `Ctrl + Shift + l` | Add cursors at all matches |
| `Ctrl + Alt + ↑` / `↓` | Add cursor above / below |
| `Alt + Left Click` | Add cursor at the clicked position |

**Find & Replace**

| Key | Action |
| --- | --- |
| `Ctrl + f` | Find in file |
| `Ctrl + h` | Replace |
| `F3` / `Ctrl + g` | Find next |
| `Shift + F3` / `Ctrl + Shift + g` | Find previous |

While the search bar is open:

| Key | Action |
| --- | --- |
| `Enter` / `Shift + Enter` | Next / previous match |
| `Tab` | Switch between the find and replace fields |
| `Ctrl + Enter` | Replace current match |
| `Ctrl + Shift + Enter` | Replace all (one undo step) |
| `Alt + c` | Toggle case sensitivity |
| `Alt + x` | Toggle regex |
| `Alt + r` | Toggle replace mode |

**LSP** (when a language server is available)

| Key | Action |
| --- | --- |
| `F2` | Hover |
| `F12` | Go to Definition |
| `Shift + F12` | Find References |
| `Alt + Enter` | Code Action |
| `Ctrl + Space` / `Ctrl + .` | Completion; in the list, `Tab` / `Shift + Tab` or `↑` / `↓` select, `Enter` accepts, `PageUp` / `PageDown` scroll the documentation |
| `Ctrl + Shift + r` | Rename |
| `Ctrl + Shift + o` | Document Symbols |
| `Ctrl + t` | Workspace Symbols |
| `Ctrl + Shift + [` / `]` | Fold / unfold (folding ranges come from the language server) |

While rust-analyzer is still loading the project, a jump or a reference search you ask for is remembered and carried out as soon as it can be answered, so there is no need to press the key again. Moving the cursor cancels it.

Signature help and Format Document / Selection have no default key; run them from the [command line](#command-line).

**Explorer** (when focused; creating, copying, and deleting need a click on the list or `Ctrl + Shift + e` first: while the pointer merely rests on it, keys still go to the editor)

| Key | Action |
| --- | --- |
| `↑` / `↓` | Move selection |
| `Enter` / `→` | Open file / expand folder |
| `←` | Collapse folder |
| `Ctrl + n` / `a` | New file |
| `Shift + a` | New folder |
| `Ctrl + d` / `d` | Delete, after asking once; deleted files do not go to the trash |
| `Ctrl + c` / `Ctrl + x` | Copy / cut the selected file or folder |
| `Ctrl + v` | Paste into the selected folder; pasting a copy where it came from adds a `name copy` next to it |

**Overlay lists** (quick open, global search, diagnostics, references, symbols, etc.)

| Key | Action |
| --- | --- |
| `↑` / `↓` | Move selection |
| `Enter` | Open selected item |
| `Tab` | Expand / collapse group |
| `PageUp` / `PageDown` | Page up / down |
| `Esc` | Close overlay |

### Command Line

`F1` or `Ctrl + Shift + p` opens a vim-style `:` command line at the bottom. Use `↑` / `↓` or the mouse to choose, `Enter` to run, and `Esc` to close.

* **By name**: Matching is fuzzy, so initials are enough and words can come in any order: `ts` finds Toggle Sidebar, `def go` finds Go to Definition. The matching key is shown on the right.
* **Vim commands**: `:w` saves, `:q` quits, `:wq` saves everything and quits, `:bd` closes the tab, `:%s/old/new/g` replaces, and so on. They work without vim mode too; see [Vim Mode](#vim-mode).
* **Line numbers**: `:42` goes to line 42, `:42:7` to column 7 of that line.

Available commands include: open, save, close, and reload from disk; back, forward, and problem navigation; going to, reverting, and reviewing changes; reviewing a commit; writing, listing, and copying notes; find, replace, and line editing; folding and multiple cursors; view toggles and focus; every LSP action (including signature help and Format Document / Selection); Explorer new / rename / delete / cut / copy / paste; opening or reloading settings, restarting the editor (`App: Hard Reload`), and quit.

### Vim Mode

Off by default; set `editor.vim_mode` to `true` to turn it on. It lives alongside the usual shortcuts: letters belong to vim, while `Ctrl`, `Alt`, function keys, arrows, and the mouse work as before in every mode, so both `Ctrl + s` and `Esc` then `:w` save. Normal mode takes only two keys that were free: `Ctrl + r` redoes and `Ctrl + u` goes up half a page.

* **Modes**: Opening a file or switching tabs puts you in normal mode; `i` starts typing and `Esc` goes back. The mode is shown at the left of the status bar, and the caret is a block in normal mode and a bar while typing.
* **Keys**: Operators, counts, motions, and text objects combine freely: `d2w`, `ci"`, `>ip`, `gUiw`, `"ayy`. There is `.` to repeat, `q` to record and `@` to replay, `m` for marks, `v` / `V` to select, and `/` `*` `n` to search. `af` / `if` is a function, `ac` / `ic` a type, `aa` / `ia` an argument; `gcc` comments; `ysiw"`, `cs"'`, and `ds(` add, change, and remove surrounding pairs; `gd` goes to the definition, `K` shows documentation, and `]c` / `]d` go to the next change / problem. In the file tree, `j` / `k` move and `h` / `l` collapse and open.
* **Command line**: Ranges and commands such as `:10,20d`, `:.,$y`, `:'<,'>sort`, and `:g/text/d` work. `:s` shows the result in the text while you type, and `c` asks about each match. `Tab` completes paths in `:e path` and `:w path`, `↑` / `↓` go through earlier commands, `:set rnu` changes a setting for now, and `:help` lists every command. A mistyped command only says so; nothing else runs.
* **Clipboard**: What `y` copies also goes to the system clipboard; what `d`, `c`, and `x` delete does not. Use `Ctrl + v` or `"+p` for text copied elsewhere.
* **Input methods**: On a local Mac, going back to normal mode switches to an English layout, and typing or leaving the window switches back to the input method you had. Set `editor.vim_input_method` to `false` if you don't want this.

Not supported: vimscript and plugins, split windows, `:!command`, block selection with `Ctrl + v` (add carets with `Ctrl + Alt + ↑` / `↓` instead), and `R` replace mode.

### Reviewing Changes

In a git repository, `Ctrl + Shift + d` puts every uncommitted change into one long page you can read from top to bottom. Old and new code are side by side when the window is wide enough and stacked otherwise. The list on the right shows each file with its added and removed line counts; click one to go there. Unchanged code is folded and opens on click; clicking a file header folds the whole file.

| Key | Action |
| --- | --- |
| `n` / `p` (or `F7` / `Shift + F7`) | Next / previous change |
| `Tab` / `Shift + Tab` | Next / previous file |
| `Enter` | Open this line in the editor |
| `v` | Start selecting lines: `j` / `k` extends, `o` moves the other end, `h` / `l` switches between old and new when side by side, `Esc` cancels; dragging with the mouse works too |
| `F4` | Write a note about the selected lines, or about this change if nothing is selected |
| `r` | Revert this change; a deleted file is restored |
| `u` | Undo the last revert |
| `j` / `k`, `PageUp` / `PageDown`, `g` / `G` | Scroll |
| `h` / `l`, a side wheel, or `Shift + wheel` | Scroll sideways |
| `Esc` / `q` | Close |

nekode only reads from git: it never stages, commits, or switches branches.

Opening the changes also starts the language server, so jumps usually work by the time you enter a file. On startup rust-analyzer compiles and runs the project's build scripts and proc macros; keep that in mind with code you do not trust.

#### Reviewing a Commit

Press `F1` and type `review 8ed45dd` to see what one commit changed. A hash, a branch, a tag, or something like `HEAD~2` all work. From the shell, use `nekode --review 8ed45dd`.

The keys are the same as above, with these differences:

* The commit opens in a window of its own, next to all the code as it was right after that commit. `Enter` opens the whole file with the changed lines marked, and Go to Definition, Find References, quick open, and global search all look at that version. `Ctrl + Shift + d` goes back to the changes.
* `m` shows the full commit message.
* Everything is read-only, and the status bar always says which commit you are looking at.
* `Esc` or `q` in the changes (or `Ctrl + q` anywhere) returns to your workspace. Your tabs and unsaved edits are still there.
* A merge is compared with its first parent.
* Notes remember the commit they cite. `Enter` in the notes list takes you back to it.

Your working tree, index, and branches are not touched: the code is copied to `commits` in nekode's cache folder (`~/.cache/.nekode` on Linux, `~/Library/Caches/.nekode` on macOS). nekode keeps the last 5 commits you looked at, for up to 7 days.

The changes show up first, and the rest of the code is copied in the background; the status bar shows how far it is. In a partial clone (`git clone --filter=blob:none`), file contents that are not on disk yet are downloaded in one go, into the repository, the same place git itself would put them. Until all the code is there, `Enter` still opens files, while quick open, search, and the language server have to wait. Leaving stops the download.

The language server starts as soon as the code is there, before you open a file. To be ready quickly, rust-analyzer runs without build scripts, proc macros, and `cargo check` here: jumps and references work as usual, but code generated by macros is not understood and no problems are reported. Options you set yourself in `lsp.servers` win. Packages that are not in git, such as `node_modules`, are missing in the copy.

### Notes

Jot down questions and comments while reading code, then copy them all at once and paste them to an AI assistant. Notes work in the editor and in the review. A note is one question or comment, and it can cite several pieces of code, across files, before or after a change.

1. Select code and press `F4` (without a selection, it takes the current line). The note bar opens at the bottom, and this code is the first cite, `[1]`.
2. If you need to, select more code elsewhere and press `F4` again. It becomes `[2]`. The title of the bar shows how many cites this note has.
3. Write whatever you want to say and press `Enter` to save it; the next `F4` starts a new note. The wording is entirely yours. To refer to a particular cite, type its number, as in "Could the second half of `[1]` slow down the startup of `[2]`?"

While the bar is open you can still scroll, switch files, and enter or leave the review. Click the bar to keep writing; click the code to go back to it. `Esc` hides the bar and keeps your draft: press `F4` or open it from the list to continue. To drop code you added by mistake, click the `×` next to it, or select it with `↑` and press `Backspace`.

Code with a note has a `◆` next to its line number; click it to read or edit the note. The mark moves along with the code, and turns into a hollow `◇` once the code has been changed, so you can check whether your comment was dealt with.

`Shift + F4` lists all notes:

| Key | Action |
| --- | --- |
| `Enter` | Go to this code; code from before a change opens in the review |
| `e` | Edit |
| `d` | Delete the note, or only the selected cite if it has several |
| `D` | Delete all notes, after asking once |
| `y` | Join all notes into one text and copy it, each note followed by the code it cites (the few fixed phrases in it are in Chinese) |

To copy without opening the list, press `F1` and choose `Notes: Copy All`. Notes last until you quit nekode; they are not saved to disk.

### Mouse Support

* **Focus**: Follows the pointer between the sidebar and the editor. While the pointer merely rests on the file list, the wheel, arrows, and `Enter` act on the list, but typing and pasting still go to the open file. Click the list first to use its single-letter keys (`a`, `d`).
* **Explorer**:
  * Single-click selects; double-click opens a file or expands / collapses a folder.
  * Right-click menu: New File / New Folder, Cut, Copy, Paste, Rename, Delete, Copy Path, Copy Relative Path.
  * Drag a file or folder onto another folder to move it; drag it onto the editor area to open it.
* **Outline**: Click an entry to jump to it; the wheel scrolls the list.
* **Breadcrumbs**: Click a type or function name to jump to where it starts.
* **Tabs**:
  * Left-click switches tabs; middle-click or clicking `x` closes a tab (it asks first if there are unsaved changes).
  * Drag tabs to reorder them.
  * When there are more tabs than fit, scroll the wheel over the tab bar or click `‹3` / `2›` at its ends.
  * Right-click menu: Close, Close Others, Close to the Right, Close All.
* **Editor**:
  * Click to place the cursor, double-click to select a word, triple-click to select a line, drag to select text.
  * `Alt + Click` adds a cursor.
  * Scroll with the wheel, or sideways with a side wheel or `Shift + wheel`; steps of several lines move line by line at an even pace. Or drag the scrollbar.
  * Click the minimap to jump there, or drag its viewport box to scroll quickly.
  * Click a change mark next to the line numbers to show the old code in place, where you can also revert that change.
  * Resting the mouse on a symbol shows the LSP hover. For Rust, Go, Python, C, and C++ it explains the symbol: how it is declared, its comment, what the project's own types in the declaration mean, and where it is used (test uses are only counted). Looking up uses is given up after a second. Hovering a field or a variable also lists what is in its type. Long popups scroll with the wheel or their scrollbar. Click a type in the popup, or a function under “Used in”, to see it explained in place, and a name in the first line to go back.
  * Right-click menu: Cut, Copy, Copy with Location, Paste, Select All, Go to Definition, Find References, Rename Symbol, Format Document, Code Action.
  * In Markdown files, clicking a task-list checkbox (`- [ ]`) toggles it.

## Core Features

* **Fast TUI editor**: Built on `ratatui` and `crossterm`. The layout is a sidebar, a tabbed editor area, a status bar, a `:` command line at the bottom, and centered (telescope-style) overlays.
  * **Picks up where you left off** (off by default; set `ui.restore_session` to `true`): Opening the same folder again brings back its tabs, cursors, and scroll positions, even if you just closed the terminal window. Opening a single file with `nekode <file>` neither restores nor changes that record.
  * **Start page**: With no file open, it lists recent files (open with `1`–`9` or a click) and common actions. Set a picture of your own with `ui.start_picture` and nekode cuts out a plain background, turns it into pixel art, and shows it on the right; without one, or when the window is too small, there is no picture.
  * **Outline**: Below the file list, the sidebar shows the current file's functions, types, or Markdown headings, follows the cursor or the code on screen, and jumps on click. It comes straight from the syntax tree, so no language server is needed.
  * **Minimap**: A thumbnail of the whole file on the right, with error and warning lines marked. Ghostty and kitty draw it with real pixels, other terminals with dot characters. It hides itself when the editor is narrower than 90 columns.
  * **Pictures**: PNG, JPEG, GIF, WebP, BMP, and ICO files open in a viewer. `←` / `→` moves through the pictures in the same folder and `Esc` closes it. Quick open previews them too. Ghostty and kitty show the real picture; other terminals approximate it with colored blocks.
  * **Tab bar**: `●` marks unsaved changes and a red name marks errors. Files with the same name also show their folder, such as `mod.rs store` and `mod.rs editor`.
  * **Breadcrumbs**: The row below the tabs shows the file path and the type and function around the cursor, or around the code on screen once the cursor has scrolled out of view. It hides itself in very short windows.
  * **Sticky function header**: Scroll into a long function and its first line stays at the top (up to three levels, such as `impl` and `fn`). Click it to jump back there.
  * **Inline diagnostics**: Problems get a wavy underline, a message at the end of the line, and a colored line number, and the file list marks files and folders that have them. Hover or press `F2` for the full text. Terminals without wavy underlines get a plain one.
  * **Change marks**: Lines that differ from the last commit are marked next to the line numbers: green for added, blue for modified, red for deleted, and the same along the left edge of the minimap. Expanding one shows the old code, with the changed words emphasized.
  * **Status bar**: Language, language server state and indexing progress, error and warning counts, indentation, and cursor position.
  * **Error messages**: When a save fails, a file cannot be opened, the settings file is malformed, or a command does not exist, the status bar says why.
  * **Window title**: Shows the current file and workspace. In Ghostty 1.2 or later, background work such as indexing also gets a native progress bar.
* **Colors follow your terminal**: At startup nekode reads the terminal's foreground, background, and 16-color palette and derives every UI and syntax color from them, for dark and light themes alike. Colors with too little contrast are adjusted. If you switch terminal themes while nekode is running, run `Settings: Reload` to pick up the new one.
* **Multi-language syntax highlighting**: Mostly tree-sitter based, for Rust, Go, Python, JavaScript, TypeScript (incl. JSX/TSX), Java, C, C++, CUDA (`.cu`/`.cuh`), JSON, YAML, TOML, HTML (with embedded CSS/JS), XML, CSS, SQL, Bash, Lua, CMake, Makefile, and Dockerfile (with embedded shell commands). In C, C++ and CUDA, inline assembly, `#pragma unroll` and export macros no longer upset the code after them. Also bracket-pair highlighting and indent guides.
* **WYSIWYG Markdown**: Lines without the cursor are shown rendered (markers hidden, formatting applied); the cursor line shows the source. The file itself always stays plain Markdown. Fenced code is highlighted in its own language, and tables are aligned. A picture on its own line (`![caption](path)` or `<img src="path">`) is shown right below it; online pictures are not downloaded.
* **Math formulas**: In Markdown, `$…$`, `$$…$$`, and `math` code blocks are shown as typeset LaTeX. Ghostty and kitty get real pictures; other terminals get formulas built from characters, and so do inline formulas that would be too small to read on one row. Moving the cursor into a formula shows its source, with a preview below that updates as you type; a formula with a mistake turns red and says what is wrong. The usual KaTeX commands are supported, typeset by [RaTeX](https://crates.io/crates/ratex-parser).
* **Multi-language LSP support** (optional): Diagnostics, hover, completion (with snippets and auto-import), signature help, go-to-definition, references, rename, code actions, formatting, document / workspace symbols, inlay hints, and code folding for Rust, Go, Python, JS/TS, Java, C, and C++.
  * Monorepo-friendly: LSP root is detected per language by searching the nearest marker file (then spawns per-(language,root)).
  * Server discovery: prefers project-local `node_modules/.bin` and Python virtualenvs when available.
  * Completion ranking learns the items you pick most often, stored in `completion_rank.json`.
* **Search**: Global search walks the workspace in parallel using the same `ignore` / `regex` crates as ripgrep, skips hidden files, anything in `.gitignore`, `node_modules`, and build caches, and shows results grouped by file in a centered overlay, with a code preview of the selected match when the screen is wide enough. It stops at the first 5,000 matches (500 per file) and says so. In-file find starts from the selected text, jumps to the first match after the cursor as you type, and supports regex, case sensitivity, and replace (`$1` refers to a capture group in regex mode).
* **Multiple cursors**: Add cursors by match, on the line above / below, or by clicking.
* **Indentation follows the file**: The Tab key, auto-indent on newline, bracket expansion, completion snippets, and formatting use whatever the file already uses: tabs, or 2, 4, or more spaces per level. In files indented with spaces, `Tab` fills up to the next level and `Backspace` goes back one level at a time. A file with no indentation yet uses four spaces for Python and Rust, two spaces for YAML (which does not allow tabs), and one tab for everything else.
* **File watching**: When a file changes on disk, tabs without unsaved changes reload automatically; tabs with unsaved changes are marked as conflicting, and saving them asks whether to overwrite the version on disk or reload it. Deleted files are marked too. You can also reload from disk manually from the command line.
* **Key mapping**: Every key can be rebound or unbound per context in `setting.json`.
* **Copy with location**: `Ctrl + Shift + C` copies `src/main.rs:12-30` followed by those lines, so an AI assistant or a colleague knows exactly which code you mean. It starts and ends with a line break, so it stands apart when pasted into the middle of a sentence. With several cursors, each piece carries its own location. Some terminals, mostly on Linux, keep this key for themselves; use the right-click menu there, or press `F1` and choose `Edit: Copy with Location`.
* **Clipboard integration**: Uses the system clipboard. Over SSH or inside tmux, copying also goes through OSC 52 so it reaches the machine in front of you.
* **Terminal capability detection**: At startup nekode asks the terminal itself about its colors, true color support, and the enhanced keyboard protocol instead of relying on environment variables, so it also works over SSH. Set `NEKODE_DISABLE_TERM_PROBE=1` to skip this, `NEKODE_DISABLE_IMAGES=1` to turn off only pixel graphics, or `NEKODE_COLOR_SUPPORT=truecolor|256|16` to choose the color depth yourself.
* **Live settings reload**: Changes to `setting.json` take effect as soon as you save, without restarting.

## Configuration

Settings are stored in:

* `~/.config/nekode/setting.json` (or `$XDG_CONFIG_HOME/nekode/setting.json` if `$XDG_CONFIG_HOME` is set)

A default file is created on first launch. Press `Ctrl + ,` to open it in the editor; changes apply when you save.

Completion habits, recent files, and the finished start page picture live in the cache folder and are safe to delete: `~/.cache/.nekode` on Linux, `~/Library/Caches/.nekode` on macOS. Version 0.4.0 and earlier kept the settings there too; the first start of a newer version moves them for you.

When you upgrade from `zcode`, the first start copies your settings, completion habits, and recent files from the old `.zcode` folder and leaves that folder as it is. Rename environment variables that start with `ZCODE_` to `NEKODE_`; the old `zcode` program is not removed automatically.

### Editor configuration

```json
{
  "editor": {
    "tab_size": 8,
    "show_line_numbers": true,
    "breadcrumbs": true,
    "sticky_header": true,
    "minimap": true,
    "auto_indent": true,
    "vim_mode": false,
    "vim_input_method": true,
    "relative_line_numbers": false,
    "show_indent_guides": true,
    "scroll_lines": 1
  }
}
```

| Option | Default | Description |
| --- | --- | --- |
| `tab_size` | `8` | Display width of a tab character (what gets inserted follows the file) |
| `show_line_numbers` | `true` | Show line numbers |
| `breadcrumbs` | `true` | Show the file path and the function around the cursor below the tabs |
| `sticky_header` | `true` | Keep the first line of the enclosing function at the top after it scrolls away |
| `minimap` | `true` | Show the minimap on the right; `View: Toggle Minimap` in the command line toggles it for the session |
| `auto_indent` | `true` | Auto-indent on newline |
| `vim_mode` | `false` | Use [vim mode](#vim-mode) |
| `vim_input_method` | `true` | Switch between English and your input method in vim mode; only works on a local Mac |
| `relative_line_numbers` | `false` | Count line numbers outwards from the caret; `:set rnu` toggles it for the session |
| `show_indent_guides` | `true` | Show indent guides (`showIndentGuides` is also accepted) |
| `scroll_lines` | `1` | Lines scrolled per wheel event. Trackpads usually send one event per line of finger travel: `1` follows the finger, larger values scroll faster |
| `lsp_hover.delay_ms` | `1000` | How many milliseconds the mouse has to rest on a word before its hover shows; `F2` always shows it at once |

### UI configuration

```json
{
  "ui": {
    "outline": true,
    "start_picture": "",
    "restore_session": false
  }
}
```

| Option | Default | Description |
| --- | --- | --- |
| `outline` | `true` | Show the outline below the file list; `View: Toggle Outline` in the command line toggles it for the session |
| `start_picture` | `""` | The picture on the right of the start page: a path (`~/` works), or empty for none. The finished pixel art is kept in the `start_picture` folder inside the cache folder and is only redrawn when the picture or the window size changes |
| `restore_session` | `false` | Set it to `true` to bring back the tabs, cursors, and scroll positions from last time when you open a folder; by default nekode always begins at the start page |

Colors follow the terminal, so there are no color options. A `theme` section left over from an older `setting.json` has no effect and can be removed.

### Keybinding configuration

Add rules to the `keybindings` array to override the defaults:

```json
{
  "keybindings": [
    { "key": "ctrl+p", "command": "openCommandLine" },
    { "key": "alt+d", "command": "deleteLine", "context": "editor" },
    { "key": "ctrl+j", "command": "" }
  ]
}
```

* `key`: modifiers joined with `+`. Supported modifiers are `ctrl`, `shift`, and `alt`; keys include `enter`, `tab`, `esc`, `space`, `f1`–`f12`, the arrow keys, `pageup` / `pagedown`, and so on.
* `command`: a command name (e.g. `save`, `find`, `toggleSidebar`, `lspDefinition`). See `src/core/command.rs` for the full list. An empty string unbinds the key.
* `context` (optional, defaults to `global`): `global`, `editor`, `searchbar`, `explorer`, `commandline`, `overlay`, or `vim`. `vim` covers normal mode and selections, e.g. `{ "key": "space", "command": "find", "context": "vim" }`.

### LSP configuration

You can override per-language LSP server command/args and optional initialize options in `setting.json`:

```json
{
  "lsp": {
    "servers": {
      "rust-analyzer": { "command": "rust-analyzer" },
      "gopls": { "command": "/home/you/go/bin/gopls" },
      "ty": { "command": "/home/you/.local/bin/ty" },
      "tsls": {
        "command": "typescript-language-server",
        "args": ["--stdio"],
        "initialization_options": {
          "preferences": {
            "includeCompletionsForModuleExports": true
          }
        }
      }
    }
  }
}
```

Server names: `rust-analyzer`, `gopls`, `ty`, `pyright`, `tsls` (typescript-language-server), `clangd`, `jdtls`.

Python uses `ty` when it is installed, and `pyright` otherwise. To always use pyright, add `"pyright": {}` to `servers`.

By default rust-analyzer shares the `target` folder with your own `cargo`, so while one of them compiles, the other waits. If you often read code during a build, give rust-analyzer its own `target/rust-analyzer`; the first start then compiles everything again, and it takes up more disk space:

```json
{
  "lsp": {
    "servers": {
      "rust-analyzer": { "initialization_options": { "cargo": { "targetDir": true } } }
    }
  }
}
```

For Go, if `gopls` is installed under `~/go/bin`, prefer setting an absolute command path as above.

## Troubleshooting

### Only Unix-like operating systems are supported.

### `error: linker cc not found`

Install a C toolchain.

* Ubuntu/Debian: `sudo apt install build-essential`
* Fedora/RHEL: `sudo dnf install gcc`
* Arch: `sudo pacman -S base-devel`

### Clipboard unavailable on Linux

Install one of the following:

* Wayland: `wl-clipboard` (`wl-copy` / `wl-paste`)
* X11: `xclip` or `xsel`

### Some key combinations do nothing

* **Ghostty** uses `Ctrl + Tab` / `Ctrl + Shift + Tab` for its own tabs by default. To use them in nekode, add this to your Ghostty config:

  ```
  keybind = ctrl+tab=unbind
  keybind = ctrl+shift+tab=unbind
  ```

* **tmux** (tested with 3.4 and 3.8): copying, the minimap, pictures, and formulas work without any setup. nekode turns on `allow-passthrough` for its own pane and restores it on exit. For the rest, add this to `~/.tmux.conf`:

  ```tmux
  set -s extended-keys on
  set -sq extended-keys-format csi-u
  set -s escape-time 10
  set -g focus-events on
  set -as terminal-features 'xterm*:extkeys:RGB:usstyle:sync'
  ```

  In order: forward combinations such as `Ctrl + Shift + F`; no half-second wait after `Esc`; redraw pictures as soon as you reattach; true color, wavy underlines below errors, and flicker-free frames. Then restart tmux with `tmux kill-server`, which closes all of its sessions, so save your work in them first.

  tmux keeps `Ctrl + B` for itself as the default prefix key. Inside tmux, toggle the sidebar with `F9`, or press `Ctrl + B` twice.

* **SSH**: on a slow connection, add `Compression yes` for that server to `~/.ssh/config` on your own computer to make scrolling more responsive.

### The side wheel does nothing

On Linux, Ghostty before 1.4.0 does not pass a mouse's side wheel on to programs in the terminal; upgrade Ghostty. Until then, use `Shift + wheel`.

### LSP server not found

`nekode` enables LSP by default, but the language servers are optional. Install the servers you want:

* Rust (`rust-analyzer`):
  
  ```bash
  rustup component add rust-analyzer rust-src
  ```

* Go (`gopls`):
  
  ```bash
  go install golang.org/x/tools/gopls@latest
  ```

* Python (`ty`; it finds references in large repositories much faster than pyright, with less memory):
  
  ```bash
  uv tool install ty
  # or: pipx install ty
  # pyright works too: npm i -g pyright
  ```

* JavaScript/TypeScript (`typescript-language-server`):
  
  ```bash
  npm i -g typescript-language-server typescript
  # or per-project: npm i -D typescript-language-server typescript
  ```

* C/C++ (`clangd`):

  Install from your system LLVM/Clang packages (for example `clangd` on Debian/Ubuntu).

* Java (`jdtls`):

  Install Eclipse JDT Language Server and ensure `jdtls` is available in `PATH`.

If you install JS/TS servers per-project, `nekode` will auto-detect `node_modules/.bin` (searching upwards from the detected project root).

### macOS Terminal mouse occasionally unresponsive

On macOS Terminal.app, there is a very small chance that mouse input stops working. This is a Terminal.app bug — restarting Terminal usually fixes it.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

### Code layout

```
src/
├── core/          Input events, Command definitions, wakeup pipe
├── models/        Plain data: text buffer (ropey), cursors / selections, undo history, file tree
├── kernel/        UI-independent core: State → Action → Reducer → Effect
│   ├── store/     Dispatch entry point and reducers
│   ├── editor/    Editor state, syntax highlighting, bracket matching, viewport, vim motions and operators
│   ├── language/  Per-language adapters (completion policy, editing behavior, LSP launch)
│   └── services/  ports (interfaces) and adapters (LSP, search, file watching, clipboard, settings, keybindings)
├── ui/            UI foundation (layout, painting, theme) with ratatui and test backends
├── views/         Editor rendering, hit testing, Markdown and formulas, change review, Explorer
├── app/workbench/ Glue between kernel and UI: input / mouse routing, rendering, ticks
└── bin/           ui_bench (performance bench), nekode_lsp_stub (fake LSP for integration tests)

vendor/tree-sitter/  Patched parsing library: identical syntax nodes are stored once, so large files need less memory
```

## License

MIT. See `LICENSE`.

The character artwork visible in the screenshot `img/main_UI.png` is not covered by the MIT license; the rights stay with their owners.

The KaTeX fonts used for formulas are compiled into the program under the SIL Open Font License 1.1; see [`licenses/KaTeX-fonts-OFL.txt`](licenses/KaTeX-fonts-OFL.txt).
