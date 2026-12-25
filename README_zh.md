<div align="center">

# nekode

[![Rust](https://img.shields.io/badge/Language-Rust-orange.svg)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![English](https://img.shields.io/badge/README-English-green.svg)](README.md)
[![Chinese](https://img.shields.io/badge/README-中文-red.svg)](README_zh.md)

</div>

`nekode` 是一个基于 Rust 开发的现代化、高性能 TUI（终端用户界面）文本编辑器。它原来叫 `zcode`。

![Ghostty 里的 nekode 启动页](img/main_UI.png)

*Ghostty 里的启动页。右边是用户用 `ui.start_picture` 换上的自己的图片，由 nekode 自动转成像素画；它不随程序附带。初音未来 © Crypton Future Media, INC.*

## 目录

- [快速开始](#快速开始)
- [安装](#安装)
- [操作指南](#操作指南)
  - [常用快捷键 (Keybindings)](#常用快捷键-keybindings)
  - [命令行](#命令行)
  - [vim 模式](#vim-模式)
  - [审阅改动](#审阅改动)
  - [批注](#批注)
  - [鼠标操作](#鼠标操作)
- [核心功能](#核心功能)
- [配置](#配置)
- [常见问题](#常见问题)
- [开发](#开发)
- [License](#license)

## 快速开始

### 环境依赖

* macOS 或 Linux，不支持 Windows
* [Rust toolchain](https://rustup.rs/) 1.93 或更新（在仓库里会自动使用 `rust-toolchain.toml` 固定的版本）
* C 编译器，用来编译 tree-sitter 语法：Linux 上装 `gcc` 或 `clang`，macOS 上运行 `xcode-select --install`
* 终端字体建议使用 Nerd Font（用于显示 UI 图标）
* 可选（用于 LSP 智能功能）：`rust-analyzer`、`gopls`、`ty`（或 `pyright-langserver`）、`typescript-language-server`、`clangd`、`jdtls`

### 启动编辑器

在项目根目录下运行：

```bash
# 1. 打开当前目录
cargo run

# 2. 显式打开当前目录
cargo run -- .

# 3. 打开指定文件；还没有这个文件时先打开空的，保存时才创建
cargo run -- src/main.rs
```

### 推荐：Release 模式运行

TUI 编辑器在 Debug 模式下可能会因为大量绘制计算显得略有卡顿，推荐使用 Release 模式体验流畅度：

```bash
cargo run --release -- .
```

## 安装

从源码构建并安装到 Cargo 的 bin 目录（通常是 `~/.cargo/bin`）：

```bash
cargo install --path . --locked --bin nekode
nekode
```

也可以使用辅助脚本：

```bash
./install.sh --user
# 或者：sudo ./install.sh --system
```

如果使用 `./install.sh --user`，请确保 `~/.local/bin` 已加入 `PATH`。

## 操作指南

### 常用快捷键 (Keybindings)

以下是默认键位，均可在 `setting.json` 中修改（见[键位配置](#键位配置)）。

**通用**

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl + q` | 退出编辑器（有未保存的修改时先问） |
| `Ctrl + s` | 保存当前文件；末尾没有换行时补一个 |
| `Ctrl + n` | 新建文件并打开，和正在编辑的文件放在一起；刚在文件树里点过时，放进选中的文件夹 |
| `Ctrl + p` | 快速打开：输入文件名的一部分查找并打开，`名称:行号` 直接到那一行 |
| `F1` / `Ctrl + Shift + p` | 打开命令行（见[命令行](#命令行)） |
| `Ctrl + ,` | 打开设置文件 `setting.json` |
| `F9` / `Ctrl + b` | 显示 / 隐藏侧边栏 |
| `Ctrl + Shift + e` | 聚焦文件资源管理器 |
| `Ctrl + Shift + f` | 打开全局搜索浮层；有选中的文字就直接搜它 |
| `Ctrl + j` | 打开诊断（Problems）浮层 |
| `F8` / `Shift + F8` | 跳到下一个 / 上一个问题 |
| `F7` / `Shift + F7` | 跳到下一处 / 上一处没提交的改动 |
| `F6` | 展开 / 收起光标处改动的旧内容 |
| `Ctrl + Shift + d` | 审阅所有没提交的改动（见[审阅改动](#审阅改动)） |
| `F4` / `Shift + F4` | 给选中的代码写批注 / 列出所有批注（见[批注](#批注)） |
| `Ctrl + o` / `Alt + ←` | 后退到跳转前的位置 |
| `Ctrl + i` / `Alt + →` | 前进（`Ctrl + i` 需要终端支持增强键盘协议） |
| `Esc` | 关闭当前浮层 / 搜索栏 / 补全等 |

**标签页**

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl + w` | 关闭当前标签页（有未保存的修改时先问） |
| `Ctrl + Tab` | 切换到下一个标签页 |
| `Ctrl + Shift + Tab` | 切换到上一个标签页 |

**编辑**

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl + a` | 全选 |
| `Ctrl + c` / `x` / `v` | 复制 / 剪切 / 粘贴 |
| `Ctrl + Shift + c` | 带位置复制：选中的整行代码，前面写明文件和行号；没有选区就复制所在行 |
| `Ctrl + z` | 撤销 |
| `Ctrl + y` / `Ctrl + Shift + z` | 重做 |
| `Ctrl + k` | 删除到行尾 |
| `Ctrl + Shift + k` | 删除整行 |
| `Tab` | 插入一级缩进；有选区时整体缩进选中的行；在代码片段中跳到下一个占位符；光标右边紧挨着自动补上的右括号或右引号时，越过它，一次一个 |
| `Shift + Tab` | 减少一级缩进；在代码片段中跳到上一个占位符 |
| `Ctrl + /` | 注释 / 取消注释所在行或选中的行 |
| `Alt + ↑` / `↓` | 上移 / 下移所在行或选中的行 |
| `Shift + Alt + ↑` / `↓` | 向上 / 向下复制所在行或选中的行 |

**光标与选区**

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl + ←` / `→`、`Alt + b` / `f` | 按单词移动（macOS 终端里就是 `Option + ←` / `→`） |
| `Ctrl + Home` / `End` | 跳到文件开头 / 结尾 |
| `Shift + 方向键` / `Home` / `End` | 扩展选区 |
| `Ctrl + Shift + ←` / `→` | 按单词扩展选区 |
| `PageUp` / `PageDown` | 翻页 |
| 选中后输入括号或引号 | 把选中的内容括起来 |

**多光标**

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl + d` | 在下一个相同内容处添加光标 |
| `Ctrl + Shift + l` | 在所有相同内容处添加光标 |
| `Ctrl + Alt + ↑` / `↓` | 在上一行 / 下一行添加光标 |
| `Alt + 鼠标左键` | 在点击位置添加光标 |

**查找与替换**

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl + f` | 打开文件内查找 |
| `Ctrl + h` | 打开替换 |
| `F3` / `Ctrl + g` | 查找下一个 |
| `Shift + F3` / `Ctrl + Shift + g` | 查找上一个 |

搜索栏打开时：

| 快捷键 | 功能 |
| --- | --- |
| `Enter` / `Shift + Enter` | 下一个 / 上一个匹配 |
| `Tab` | 在查找框和替换框之间切换 |
| `Ctrl + Enter` | 替换当前匹配 |
| `Ctrl + Shift + Enter` | 全部替换（撤销一次就能还原） |
| `Alt + c` | 切换大小写敏感 |
| `Alt + x` | 切换正则表达式 |
| `Alt + r` | 切换替换模式 |

**LSP（当对应语言服务可用时）**

| 快捷键 | 功能 |
| --- | --- |
| `F2` | 悬停提示 (Hover) |
| `F12` | 跳转定义 (Go to Definition) |
| `Shift + F12` | 查找引用 (Find References) |
| `Alt + Enter` | Code Action |
| `Ctrl + Space` / `Ctrl + .` | 自动补全 (Completion)；列表里用 `Tab` / `Shift + Tab` 或 `↑` / `↓` 选择，`Enter` 确认，`PageUp` / `PageDown` 翻看说明 |
| `Ctrl + Shift + r` | 重命名 (Rename) |
| `Ctrl + Shift + o` | 当前文件符号 (Document Symbols) |
| `Ctrl + t` | 工作区符号 (Workspace Symbols) |
| `Ctrl + Shift + [` / `]` | 折叠 / 展开代码块（折叠范围由 LSP 提供） |

rust-analyzer 刚启动、还在加载工程时，按下的跳转定义和查找引用会先记着，能答了自动跳过去或列出来，不用再按；这期间移动了光标就算取消。

签名帮助、格式化文档 / 选区没有默认快捷键，可以通过[命令行](#命令行)执行。

**文件资源管理器（聚焦时；新建、复制、删除这些要先点一下列表或按 `Ctrl + Shift + e`，鼠标只是停在上面时按键仍归编辑器）**

| 快捷键 | 功能 |
| --- | --- |
| `↑` / `↓` | 移动选中项 |
| `Enter` / `→` | 打开文件 / 展开文件夹 |
| `←` | 折叠文件夹 |
| `Ctrl + n` / `a` | 新建文件 |
| `Shift + a` | 新建文件夹 |
| `Ctrl + d` / `d` | 删除，先问一次；删掉的文件不进废纸篓 |
| `Ctrl + c` / `Ctrl + x` | 复制 / 剪切选中的文件或文件夹 |
| `Ctrl + v` | 粘贴到选中的文件夹；复制后贴回原处，会在旁边多一份 `名称 copy` |

**浮层列表（快速打开、全局搜索、诊断、引用、符号等）**

| 快捷键 | 功能 |
| --- | --- |
| `↑` / `↓` | 移动选中项 |
| `Enter` | 打开选中项 |
| `Tab` | 展开 / 折叠分组 |
| `PageUp` / `PageDown` | 翻页 |
| `Esc` | 关闭浮层 |

### 命令行

按 `F1` 或 `Ctrl + Shift + p` 会在底部打开一个 vim 风格的 `:` 命令行，用 `↑` / `↓` 或鼠标选择，`Enter` 执行，`Esc` 关闭。

* **按名称找**：模糊匹配，可以只输入首字母，词的先后不限，例如 `ts` 是 Toggle Sidebar，`def go` 是 Go to Definition。右侧显示对应的快捷键。
* **vim 命令**：`:w` 保存，`:q` 退出，`:wq` 全部保存并退出，`:bd` 关闭标签页，`:%s/旧/新/g` 替换，等等，不开 vim 模式也能用，见 [vim 模式](#vim-模式)。
* **行号**：`:42` 跳到第 42 行，`:42:7` 跳到第 42 行第 7 列。

可用命令包括：打开、保存、关闭、从磁盘重新加载；后退、前进、跳到问题；跳到改动、撤回改动、审阅全部改动；审阅某次提交；写批注、列出和复制批注；查找替换和按行编辑；折叠和多光标；视图切换与聚焦；所有 LSP 操作（含签名帮助、格式化文档 / 选区）；资源管理器的新建 / 重命名 / 删除 / 剪切 / 复制 / 粘贴；打开或重新加载设置、硬重启编辑器（`App: Hard Reload`）以及退出。

### vim 模式

默认关闭，在设置里把 `editor.vim_mode` 改成 `true` 打开。它和普通按键并存：字母归 vim，原来的 `Ctrl`、`Alt`、功能键、方向键和鼠标在每个模式里都照旧，`Ctrl + s` 和 `Esc` 加 `:w` 都能保存。普通模式里只多占了两个原来没用的键：`Ctrl + r` 重做，`Ctrl + u` 向上半屏。

* **模式**：打开文件或切换标签页后是普通模式，按 `i` 开始打字，`Esc` 回来。状态栏最左边显示当前模式，光标在普通模式里是方块，打字时是竖线。
* **按键**：操作、次数、移动和文本对象随意组合，例如 `d2w`、`ci"`、`>ip`、`gUiw`、`"ayy`；还有 `.` 重复、`q` 录制和 `@` 重放、`m` 标记、`v` / `V` 选择、`/` `*` `n` 搜索。`af` / `if` 是函数，`ac` / `ic` 是类型，`aa` / `ia` 是参数，`gcc` 注释，`ysiw"`、`cs"'`、`ds(` 增改删两边的符号，`gd` 跳转定义，`K` 查看说明，`]c` / `]d` 去下一处改动 / 问题。文件树里 `j` / `k` 上下，`h` / `l` 收起和打开。
* **命令行**：`:10,20d`、`:.,$y`、`:'<,'>sort`、`:g/文字/d` 这样的范围和命令都认。`:s` 边打边在正文里显示替换后的样子，加 `c` 一处处问。`:e 路径`、`:w 路径` 用 `Tab` 补全路径，`↑` / `↓` 翻以前的命令，`:set rnu` 临时改设置，`:help` 列出全部命令。写错的命令只会提示，不会执行别的。
* **剪贴板**：`y` 复制的内容也会放进系统剪贴板；`d`、`c`、`x` 删掉的不会。别处复制的内容用 `Ctrl + v` 或 `"+p` 贴进来。
* **中文输入法**：在 macOS 本机上，回到普通模式时自动换成英文，开始打字或离开窗口时换回原来的输入法。不需要就把 `editor.vim_input_method` 改成 `false`。

暂不支持：vimscript 和插件、分屏、`:!命令`、`Ctrl + v` 块选择（用 `Ctrl + Alt + ↑` / `↓` 加光标代替）、`R` 替换模式。

### 审阅改动

工作区是 git 仓库时，`Ctrl + Shift + d` 把所有没提交的改动接成一长条，从头看到尾。窗口够宽时左右对照，不够宽时上下排；右边列出文件和增减行数，点一下跳过去。没改的地方折叠起来，点一下展开；点文件标题收起整个文件。

| 快捷键 | 功能 |
| --- | --- |
| `n` / `p`（或 `F7` / `Shift + F7`） | 下一处 / 上一处改动 |
| `Tab` / `Shift + Tab` | 下一个 / 上一个文件 |
| `Enter` | 在编辑区打开这一行 |
| `v` | 开始选行：`j` / `k` 扩大，`o` 换另一头，左右对照时 `h` / `l` 换左右，`Esc` 取消；也可以用鼠标拖选 |
| `F4` | 给选中的行写批注；没有选就是当前这处改动 |
| `r` | 撤回当前这处改动；被删掉的文件会恢复 |
| `u` | 取消刚才的撤回 |
| `j` / `k`、`PageUp` / `PageDown`、`g` / `G` | 滚动 |
| `h` / `l`，侧滚轮或 `Shift + 滚轮` | 左右滚动 |
| `Esc` / `q` | 关闭 |

nekode 只读取 git，不会暂存、提交或切换分支。

打开改动时，语言服务器就先启动，等你进到文件里多半已经能跳转了。rust-analyzer 启动时会编译并运行工程的构建脚本和过程宏，看不信任的代码时要留意。

#### 审阅某次提交

按 `F1` 输入 `review 8ed45dd`，就能看这次提交改了什么。哈希、分支、标签、`HEAD~2` 这样的写法都可以。在终端里可以直接运行 `nekode --review 8ed45dd`。

按键和上面一样，不同的地方是：

* 提交在单独的窗口里打开，旁边是这次提交刚完成时的全部代码。`Enter` 打开整个文件，并标出这次改过的行；跳转定义、查找引用、快速打开、全局搜索看到的都是那个版本。`Ctrl + Shift + d` 回到改动。
* `m` 展开完整的提交说明。
* 所有内容都只读，状态栏上一直写着看的是哪次提交。
* 在改动里按 `Esc` 或 `q`（或者在任何地方按 `Ctrl + q`）回到原来的工作区，标签页和没保存的修改都还在。
* 合并提交只和第一个父提交比较。
* 批注记得引用的是哪次提交，在批注列表里按 `Enter` 就回到那里。

工作区、暂存区和分支都不会动：代码会复制一份到 nekode 缓存目录的 `commits` 里（Linux 是 `~/.cache/.nekode`，macOS 是 `~/Library/Caches/.nekode`），只留最近看过的 5 次提交，最多 7 天。

改动先显示出来，其余的代码在后台复制，状态栏上写着到哪一步了。部分克隆的仓库（`git clone --filter=blob:none`）里，还不在本地的文件内容会一次下完，和 git 自己下载的一样放在仓库里。代码到齐之前，`Enter` 照样能打开文件，快速打开、搜索和语言服务器要等一等。离开就停止下载。

代码一到齐，语言服务器就先启动，不等打开文件。为了尽快能用，这里的 rust-analyzer 不编译构建脚本和过程宏，也不跑 `cargo check`：跳转和查找引用照常，只是看不懂宏生成的代码，也不报错误。自己在 `lsp.servers` 里写的选项优先。没有放进 git 的依赖（例如 `node_modules`）拷贝里没有。

### 批注

看代码时随手问一句或写句意见，攒够了一次复制出来，贴给 AI。编辑区和审阅里都能用。一条批注（Note）就是一次询问，可以引用好几处代码（Cite），跨文件、改动前改动后都行。

1. 选中代码按 `F4`（没有选区就是光标所在行），底部弹出批注栏，这段代码是第一个引用 `[1]`。
2. 需要的话去别处再选一段按 `F4`，它就是 `[2]`。批注栏的标题写着这一条引用了几处。
3. 写你想说的，按 `Enter` 存好，再按 `F4` 就是新的一条。正文怎么写都行，要专门提到某一处就自己写上编号，比如“`[1]` 的后半部分会不会拖慢 `[2]` 的启动？”。

批注栏开着时照样能滚动、换文件、进出审阅；点批注栏接着写，点代码回到代码。`Esc` 收起批注栏，写到一半的留着，下次按 `F4` 或从列表里接着写。点位置右边的 `×`，或者用 `↑` 选中它再按 `Backspace`，可以去掉加错的代码。

写了批注的代码，行号旁有个 `◆`，点一下能看能改。代码挪了地方，标记跟着走；代码被改掉，标记变成空心的 `◇`，方便核对改了没有。

`Shift + F4` 列出所有批注：

| 快捷键 | 功能 |
| --- | --- |
| `Enter` | 跳到这处代码；改动前的代码在审阅里打开 |
| `e` | 修改 |
| `d` | 删除这条批注；选中的是其中一个引用时，只去掉这一个 |
| `D` | 全部删除，先问一次 |
| `y` | 把所有批注拼成一段文字复制，每条的正文在前，引用的代码在后 |

不开列表也能复制：按 `F1` 选 `Notes: Copy All`。批注只在这次打开期间有效，退出 nekode 就清掉。

### 鼠标操作

* **焦点**：跟着鼠标在侧栏和编辑区之间切换。鼠标只是停在文件列表上时，滚轮、方向键和 `Enter` 归列表，打字和粘贴仍然进打开的文件；点一下列表，它的单字母按键（`a`、`d`）才生效。
* **文件资源管理器**：
  * 单击选中，双击打开文件或展开 / 折叠文件夹。
  * 右键菜单：新建文件 / 文件夹、剪切、复制、粘贴、重命名、删除、复制路径、复制相对路径。
  * 把文件或文件夹拖到另一个文件夹上即可移动；拖到编辑区则打开该文件。
* **大纲**：单击跳转到对应位置，滚轮滚动列表。
* **面包屑**：单击类型或函数名，跳到它的开头。
* **标签页**：
  * 左键点击切换，中键点击或点击 `x` 关闭（有未保存的修改时先问）。
  * 拖动标签页可以调整顺序。
  * 标签太多放不下时，在标签栏上滚动滚轮，或点两端的 `‹3` / `2›` 翻看。
  * 右键菜单：关闭、关闭其他、关闭右侧、全部关闭。
* **编辑区**：
  * 单击定位光标，双击选中单词，三击选中整行，按住拖动选择文本。
  * `Alt + 单击` 添加一个光标。
  * 滚轮滚动，侧滚轮或 `Shift + 滚轮` 横着滚，一次要滚多行时会匀速逐行走完；也可以拖动滚动条。
  * 在小地图上单击跳到对应位置，拖动视口框快速滚动。
  * 点击行号旁的改动标记，在原处展开旧内容，可以一键撤回这处改动。
  * 鼠标停在符号上片刻会显示 LSP 悬停提示。Rust、Go、Python、C 和 C++ 会说明这个符号：怎么声明的、注释、声明里提到的项目自己的类型是什么意思、用在哪里（测试里的只报个数）。查用在哪里超过一秒就不查了。停在字段或变量上时，还会列出它的类型里有什么。内容长的悬浮窗可以用滚轮或滚动条滚动。点悬浮窗里的类型名，或者 “Used in” 下面的函数名，就在原处换成它的说明；点第一行里前面的名字退回去。
  * 右键菜单：剪切、复制、带位置复制、粘贴、全选、跳转定义、查找引用、重命名、格式化文档、Code Action。
  * 在 Markdown 文件中点击任务列表的复选框（`- [ ]`）可以直接勾选或取消。

## 核心功能

* **现代化 TUI 编辑器**：基于 `ratatui` 和 `crossterm` 构建，界面由侧栏、多标签页编辑区、状态栏、底部 `:` 命令行和居中浮层（telescope 风格）组成。
  * **恢复上次的标签页**（默认关闭，在设置里把 `ui.restore_session` 改成 `true` 打开）：重新打开同一个文件夹时，标签页、光标和滚动位置都回到上次关掉时的样子，直接关掉终端窗口也会记下。用 `nekode 文件名` 打开单个文件时不恢复，也不改动原来的记录。
  * **启动页**：没有打开文件时列出最近文件（按 `1`–`9` 或点击打开）和常用操作。在设置里用 `ui.start_picture` 指定一张自己的图片，nekode 会抠掉纯色背景，画成像素画放在右侧；没指定或者窗口太小时不显示。
  * **侧栏大纲**：文件列表下方显示当前文件的函数、类型或 Markdown 标题，跟随光标或眼前的代码，点击跳转。直接由语法树得出，不需要语言服务器。
  * **小地图**：编辑区右侧显示整个文件的缩略图，标出有错误和警告的行。Ghostty 和 kitty 里用真像素绘制，其他终端用点阵字符。编辑区不足 90 列时自动隐藏。
  * **图片**：打开 PNG、JPEG、GIF、WebP、BMP、ICO 时用查看器显示，`←` / `→` 切换同目录的图片，`Esc` 关闭；快速打开里选中图片也有预览。Ghostty 和 kitty 里显示原图，其他终端用色块近似。
  * **标签栏**：`●` 表示有未保存的修改，文件名变红表示有错误；同名文件会带上所在的目录，例如 `mod.rs store` 和 `mod.rs editor`。
  * **面包屑**：标签栏下方显示文件路径，以及光标所在的类型和函数，光标滚出屏幕后改为眼前的代码；窗口很矮时自动隐藏。
  * **固定函数头**：滚进很长的函数里时，它的第一行留在顶部（最多三层，比如 `impl` 和 `fn`），点一下跳回去。
  * **行内诊断**：出错的代码画波浪线，行尾显示消息，行号随严重程度变色，文件列表标出有问题的文件和目录。鼠标悬停或按 `F2` 看全文。终端不支持波浪线时改用普通下划线。
  * **改动标记**：行号旁标出和上次提交相比的改动：绿色是加上的，蓝色是改过的，红色是删掉的，小地图左边也有。展开后能看到旧内容，改过的词单独加深。
  * **状态栏**：语言、语言服务器状态与索引进度、错误和警告数、缩进方式、光标位置。
  * **出错提示**：保存失败、文件打不开、设置文件格式有误、命令不存在时，状态栏会说明原因。
  * **窗口标题**：显示当前文件和工作区名。在 Ghostty 1.2 及以上版本里，建立索引等后台任务还会显示原生进度条。
* **配色跟随终端**：启动时读取终端的前景色、背景色和 16 色调色板，据此推算整套界面和语法高亮的颜色，深色浅色都适用；对比度不够的颜色会自动调整。运行中换了终端主题，执行一次 `Settings: Reload` 即可跟上。
* **多语言语法高亮**：主要基于 tree-sitter，支持 Rust、Go、Python、JavaScript、TypeScript（含 JSX/TSX）、Java、C、C++、CUDA（`.cu`/`.cuh`）、JSON、YAML、TOML、HTML（含内嵌 CSS/JS）、XML、CSS、SQL、Bash、Lua、CMake、Makefile、Dockerfile（含内嵌的 shell 命令）。C、C++ 和 CUDA 里的内嵌汇编、`#pragma unroll`、导出宏不会再打乱后面的高亮。另有括号配对高亮和缩进引导线。
* **Markdown 所见即所得**：非光标所在行按渲染效果显示（隐藏标记符号、应用格式），光标所在行显示源码，文件内容始终是原始 Markdown。写明语言的代码块按那种语言高亮，表格自动对齐。单独占一行的图片（`![说明](路径)` 或 `<img src="路径">`）直接显示在那一行下面，网上的图片不会下载。
* **数学公式**：Markdown 里的 `$…$`、`$$…$$` 和 `math` 代码块按 LaTeX 排好版显示。Ghostty 和 kitty 里画成图片，其他终端用字符拼；夹在文字里、缩进一行后看不清的也用字符。光标进入公式时露出原文，排好的样子在下面边打字边更新；写错时标红并说明原因。支持 KaTeX 的常用命令，由 [RaTeX](https://crates.io/crates/ratex-parser) 排版。
* **多语言 LSP 支持（可选）**：为 Rust、Go、Python、JS/TS、Java、C、C++ 提供诊断、悬停、补全（含代码片段和自动导入）、签名帮助、跳转定义、查找引用、重命名、Code Action、格式化、文档 / 工作区符号、Inlay Hints 和代码折叠。
  * monorepo 友好：按语言“就近 marker”识别 root，并按 (language, root) 启动 / 复用 server。
  * server 自动发现：优先使用项目内 `node_modules/.bin` 与 Python 虚拟环境（如果存在）。
  * 补全排序会记住你常选的条目，保存在 `completion_rank.json`。
* **搜索**：全局搜索使用 ripgrep 同款的 `ignore` / `regex` crate 多线程遍历工作区，跳过隐藏文件、`.gitignore` 忽略的文件、`node_modules` 和构建缓存，结果按文件分组显示在居中浮层中，屏幕够宽时右侧显示选中位置的代码预览；最多列出前 5000 处（每个文件 500 处），超出时会提示。文件内查找会带上选中的文字，边输入边跳到光标后的第一处匹配，支持正则、大小写敏感和替换（正则模式下可用 `$1` 引用分组）。
* **多光标编辑**：支持按匹配内容、上下行或鼠标点击添加光标。
* **缩进跟随文件**：Tab 键、换行自动缩进、括号展开、补全片段和格式化，都用文件里已有的缩进：Tab，或者每级 2 个、4 个或更多空格。用空格缩进的文件里，`Tab` 补到下一级的位置，`Backspace` 一次退回一级。文件里还没有缩进时，Python 和 Rust 用四个空格，YAML 用两个空格（YAML 不允许用 Tab），其他语言用一个 Tab。
* **文件监听**：文件被外部修改时，没有未保存修改的标签页会自动重新加载；有未保存修改的标签页会标记为冲突，再保存时由你选择覆盖磁盘上的版本还是重新加载；文件被删除时也会标记出来。也可以通过命令行手动从磁盘重新加载。
* **键位映射**：所有快捷键都可以在 `setting.json` 中按上下文重新绑定或解绑。
* **带位置复制**：`Ctrl + Shift + C` 复制出 `src/main.rs:12-30` 加上这几行代码，贴给 AI 或同事就知道是哪一段。前后都带换行，贴在一句话中间也不会粘在一起。多个光标时，每段各写各的位置。有些终端（多见于 Linux）自己占用了这个按键，可以改用右键菜单，或按 `F1` 选 `Edit: Copy with Location`。
* **剪贴板集成**：与系统剪贴板互通；通过 SSH 或在 tmux 里使用时，复制还会用 OSC 52 送到你面前这台机器的剪贴板。
* **终端能力自动探测**：启动时直接询问终端的配色、是否支持真彩色和增强键盘协议，不依赖环境变量，SSH 下同样有效。设置 `NEKODE_DISABLE_TERM_PROBE=1` 可跳过，`NEKODE_DISABLE_IMAGES=1` 只关掉像素图形，用 `NEKODE_COLOR_SUPPORT=truecolor|256|16` 可手动指定颜色。
* **设置热重载**：修改并保存 `setting.json` 后会自动生效，无需重启。

## 配置

配置文件位置：

* `~/.config/nekode/setting.json`（如果设置了 `$XDG_CONFIG_HOME`，则为 `$XDG_CONFIG_HOME/nekode/setting.json`）

首次启动时会自动生成默认配置。按 `Ctrl + ,` 可以直接在编辑器里打开它，保存后自动生效。

补全习惯、最近文件和画好的启动页图片放在缓存文件夹里，删掉也不影响使用：Linux 是 `~/.cache/.nekode`，macOS 是 `~/Library/Caches/.nekode`。0.4.0 和更早的版本把设置也放在那里，新版本第一次启动时会自动搬过来。

从 `zcode` 升级时，第一次启动会把旧文件夹 `.zcode` 里的设置、补全习惯和最近文件抄过来，旧文件夹保持原样。以 `ZCODE_` 开头的环境变量要改成 `NEKODE_`；旧的 `zcode` 程序不会自动删除。

### 编辑器配置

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

| 配置项 | 默认值 | 说明 |
| --- | --- | --- |
| `tab_size` | `8` | Tab 字符的显示宽度（插入什么跟随文件） |
| `show_line_numbers` | `true` | 是否显示行号 |
| `breadcrumbs` | `true` | 是否在标签栏下方显示文件路径和光标所在的函数 |
| `sticky_header` | `true` | 滚进很长的函数里时，是否把它的第一行固定在顶部 |
| `minimap` | `true` | 是否在右侧显示小地图；也可以在命令行用 `View: Toggle Minimap` 临时切换 |
| `auto_indent` | `true` | 换行时是否自动缩进 |
| `vim_mode` | `false` | 是否使用 [vim 模式](#vim-模式) |
| `vim_input_method` | `true` | vim 模式里是否自动切换中英文输入法，只对 macOS 本机有效 |
| `relative_line_numbers` | `false` | 行号是否从光标所在的行往两边数；也可以用 `:set rnu` 临时切换 |
| `show_indent_guides` | `true` | 是否显示缩进引导线（也兼容 `showIndentGuides` 写法） |
| `scroll_lines` | `1` | 每个滚轮事件滚动的行数。触控板通常手指每移动一行就发一个事件，设成 `1` 时跟手，设大则滚得更快 |
| `lsp_hover.delay_ms` | `1000` | 鼠标在一个词上停多少毫秒才弹出说明；`F2` 总是马上显示 |

### 界面配置

```json
{
  "ui": {
    "outline": true,
    "start_picture": "",
    "restore_session": false
  }
}
```

| 配置项 | 默认值 | 说明 |
| --- | --- | --- |
| `outline` | `true` | 是否在侧栏下方显示大纲；也可以在命令行用 `View: Toggle Outline` 临时切换 |
| `start_picture` | `""` | 启动页右侧的图片，写图片路径（可以用 `~/`），留空不显示。画好的像素画会存在缓存文件夹的 `start_picture` 里，图片或窗口大小变了才重画 |
| `restore_session` | `false` | 改成 `true` 后，打开文件夹时恢复上次关掉时的标签页、光标和滚动位置；默认每次都从启动页开始 |

颜色跟随终端，没有配色选项；旧版 `setting.json` 里的 `theme` 不再生效，可以删掉。

### 键位配置

在 `keybindings` 数组中添加规则即可覆盖默认键位：

```json
{
  "keybindings": [
    { "key": "ctrl+p", "command": "openCommandLine" },
    { "key": "alt+d", "command": "deleteLine", "context": "editor" },
    { "key": "ctrl+j", "command": "" }
  ]
}
```

* `key`：修饰键用 `+` 连接，支持 `ctrl`、`shift`、`alt`，以及 `enter`、`tab`、`esc`、`space`、`f1`–`f12`、方向键、`pageup` / `pagedown` 等。
* `command`：命令名（例如 `save`、`find`、`toggleSidebar`、`lspDefinition`），完整列表见 `src/core/command.rs`。留空表示解绑该按键。
* `context`（可选，默认 `global`）：`global`、`editor`、`searchbar`、`explorer`、`commandline`、`overlay`、`vim`。`vim` 是普通模式和选择时的按键，例如 `{ "key": "space", "command": "find", "context": "vim" }`。

### LSP 配置

你可以在 `setting.json` 中按语言配置 LSP server 的 command/args，以及可选的 initialize options：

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

可用的 server 名称：`rust-analyzer`、`gopls`、`ty`、`pyright`、`tsls`（typescript-language-server）、`clangd`、`jdtls`。

Python 装了 `ty` 就用它，没装才用 `pyright`。想一直用 pyright，在 `servers` 里写上 `"pyright": {}`。

rust-analyzer 默认和你自己的 `cargo` 共用 `target` 目录，一个在编译时另一个要等着。经常一边编译一边看代码的话，可以让它单独用 `target/rust-analyzer`，代价是第一次要重新编译，也多占一份磁盘：

```json
{
  "lsp": {
    "servers": {
      "rust-analyzer": { "initialization_options": { "cargo": { "targetDir": true } } }
    }
  }
}
```

对 Go 而言，如果 `gopls` 安装在 `~/go/bin`，建议像上面一样显式配置绝对路径。

## 常见问题

### 目前仅支持unix-like系统

### `error: linker cc not found`

请安装 C 工具链。

* Ubuntu/Debian: `sudo apt install build-essential`
* Fedora/RHEL: `sudo dnf install gcc`
* Arch: `sudo pacman -S base-devel`

### Linux 上剪贴板不可用

请安装以下任意一个：

* Wayland: `wl-clipboard`（`wl-copy` / `wl-paste`）
* X11: `xclip` 或 `xsel`

### 部分组合键没有反应

* **Ghostty**：默认占用了 `Ctrl + Tab` / `Ctrl + Shift + Tab` 来切换它自己的标签页。想在 nekode 里使用，请在 Ghostty 配置中加入：

  ```
  keybind = ctrl+tab=unbind
  keybind = ctrl+shift+tab=unbind
  ```

* **tmux**（在 3.4 和 3.8 上测过）：复制、小地图、图片和公式不用配置就能用。nekode 会给自己所在的窗格打开 `allow-passthrough`，退出时还原。其余几项要在 `~/.tmux.conf` 中加入：

  ```tmux
  set -s extended-keys on
  set -sq extended-keys-format csi-u
  set -s escape-time 10
  set -g focus-events on
  set -as terminal-features 'xterm*:extkeys:RGB:usstyle:sync'
  ```

  依次是：转发 `Ctrl + Shift + F` 这类组合键；按 `Esc` 不用等半秒；重新连上会话时马上补画图片；真彩色、错误下面的波浪线和不闪烁的画面。加好后运行 `tmux kill-server` 重启 tmux，它会关掉所有会话，先保存好里面的东西。

  tmux 默认把 `Ctrl + B` 留给自己当前缀键，在里面开关侧栏用 `F9`，或者连按两次 `Ctrl + B`。

* **SSH**：网络慢的话，在自己电脑的 `~/.ssh/config` 里给这台服务器加一行 `Compression yes`，滚动会更跟手。

### 侧滚轮没有反应

Linux 上 1.4.0 之前的 Ghostty 不会把鼠标的侧滚轮告诉终端里的程序，请升级 Ghostty。升级之前可以用 `Shift + 滚轮`。

### LSP server 找不到

`nekode` 默认会启用 LSP，但具体语言 server 是可选的。按需安装：

* Rust（`rust-analyzer`）：
  
  ```bash
  rustup component add rust-analyzer rust-src
  ```

* Go（`gopls`）：
  
  ```bash
  go install golang.org/x/tools/gopls@latest
  ```

* Python（`ty`，在大仓库里查引用比 pyright 快得多，占的内存也少）：
  
  ```bash
  uv tool install ty
  # 或：pipx install ty
  # 也可以用 pyright：npm i -g pyright
  ```

* JavaScript/TypeScript（`typescript-language-server`）：
  
  ```bash
  npm i -g typescript-language-server typescript
  # 或项目内：npm i -D typescript-language-server typescript
  ```

* C/C++（`clangd`）：

  从系统 LLVM/Clang 软件包安装（例如 Debian/Ubuntu 上安装 `clangd`）。

* Java（`jdtls`）：

  安装 Eclipse JDT Language Server，并确保 `jdtls` 可通过 `PATH` 访问。

如果 JS/TS 按项目安装，`nekode` 会自动向上查找并使用 `node_modules/.bin`。

### macOS 默认终端鼠标偶尔不响应

macOS默认终端有极小概率出现不响应鼠标的情况，这个是终端的BUG，关掉重开就行

## 开发

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

### 代码结构

```
src/
├── core/          输入事件、Command 定义、唤醒管道
├── models/        纯数据模型：文本缓冲区（ropey）、光标 / 选区、撤销历史、文件树
├── kernel/        不依赖 UI 的核心：State → Action → Reducer → Effect
│   ├── store/     dispatch 入口与各类 reducer
│   ├── editor/    编辑状态、语法高亮、括号配对、视口、vim 的移动和操作
│   ├── language/  按语言的适配器（补全策略、编辑行为、LSP 启动）
│   └── services/  ports（接口）与 adapters（LSP、搜索、文件监听、剪贴板、配置、键位）
├── ui/            UI 基础层（布局、绘制、主题）与 ratatui / 测试后端
├── views/         编辑区渲染、点击定位、Markdown 与公式渲染、审阅视图、资源管理器
├── app/workbench/ 连接 kernel 与界面：输入和鼠标分发、渲染、定时任务
└── bin/           ui_bench（性能测试）、nekode_lsp_stub（集成测试用的模拟 LSP）

vendor/tree-sitter/  改过的语法解析库：相同的语法节点只存一份，大文件更省内存
```

## License

MIT，详见 `LICENSE`。

截图 `img/main_UI.png` 里的角色画面不在 MIT 许可范围内，权利归各自的权利人所有。

公式用到的 KaTeX 字体编译在程序里，采用 SIL Open Font License 1.1，详见 [`licenses/KaTeX-fonts-OFL.txt`](licenses/KaTeX-fonts-OFL.txt)。
