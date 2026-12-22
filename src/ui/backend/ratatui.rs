use crate::core::escape::ImageTransport;
use crate::core::grapheme::graphemes;
use crate::ui::backend::cell_writer::{CellWriter, UNDERCURL};
use crate::ui::backend::graphics::{ImageStore, PLACEHOLDER};
use crate::ui::backend::{Backend, CaretShape};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::image::Image;
use crate::ui::core::painter::{BorderKind, PaintCmd};
use crate::ui::core::style::{Color, Mod, Style};
use ratatui::backend::Backend as _;
use ratatui::buffer::Buffer;
use ratatui::crossterm::cursor::SetCursorStyle;
use ratatui::crossterm::queue;
use ratatui::layout::Rect as RRect;
use ratatui::style::{Color as RColor, Modifier as RModifier, Style as RStyle};
use ratatui::widgets::Widget;
use ratatui::Frame;
use ratatui::Terminal;
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use unicode_width::UnicodeWidthStr;

struct RatatuiBackend<'a, 'f> {
    frame: &'a mut Frame<'f>,
    cursor: Option<Pos>,
    caret: &'a mut CaretShape,
    images: Option<&'a mut Images>,
}

/// 能显示图片的终端才有。
struct Images {
    store: ImageStore,
    sink: FrameSink,
    cell_pixels: (u16, u16),
}

impl Drop for RatatuiBackend<'_, '_> {
    fn drop(&mut self) {
        if let Some(pos) = self.cursor {
            // If this method is not called, ratatui hides the cursor for this frame.
            self.frame.set_cursor_position((pos.x, pos.y));
        }
    }
}

impl From<RRect> for Rect {
    fn from(r: RRect) -> Self {
        Rect::new(r.x, r.y, r.width, r.height)
    }
}

impl From<Rect> for RRect {
    fn from(r: Rect) -> Self {
        RRect {
            x: r.x,
            y: r.y,
            width: r.w,
            height: r.h,
        }
    }
}

impl Backend for RatatuiBackend<'_, '_> {
    fn draw(&mut self, area: Rect, cmds: &[PaintCmd]) {
        let widget = PaintWidget { cmds };
        self.frame.render_widget(widget, area.into());
    }

    fn set_cursor(&mut self, pos: Option<Pos>) {
        self.cursor = pos;
    }

    fn set_caret_shape(&mut self, shape: CaretShape) {
        *self.caret = shape;
    }

    fn cell_pixels(&self) -> Option<(u16, u16)> {
        self.images.as_ref().map(|images| images.cell_pixels)
    }

    fn draw_image(&mut self, area: Rect, image: &Image, first_row: u16) {
        let Some(images) = self.images.as_deref_mut() else {
            return;
        };
        // 写进同一帧的缓冲，排在用到它的格子前面。
        let number = match images.store.upload(image, &mut images.sink) {
            Ok(Some(number)) => number,
            Ok(None) => return,
            Err(err) => return tracing::warn!(error = ?err, "image upload failed"),
        };
        let buf = self.frame.buffer_mut();
        for row in 0..area.h.min(image.rows.saturating_sub(first_row)) {
            release_covered_half(buf, area.x, area.y + row);
            for col in 0..area.w.min(image.cols) {
                let cell = buf.cell_mut((area.x + col, area.y + row));
                let symbol = images.store.placeholder(first_row + row, col);
                if let (Some(cell), Some(symbol)) = (cell, symbol) {
                    let bg = cell.bg;
                    cell.reset();
                    cell.set_symbol(&symbol);
                    cell.set_fg(RColor::Indexed(number)).set_bg(bg);
                }
            }
        }
    }
}

/// DEC 私有模式 2026：终端攒齐这一对标记之间的内容再一次性上屏。不认识的终端会忽略它。
const BEGIN_SYNC: &[u8] = b"\x1b[?2026h";
const END_SYNC: &[u8] = b"\x1b[?2026l";

/// 终端输出口：一帧期间只攒不写，画完整帧一次写出。
///
/// ratatui 在一帧里会多次 flush（清屏、光标显隐、移动光标），直接接 stdout 时终端可能
/// 显示画到一半的画面。帧外的写入（例如 `Terminal` 析构时恢复光标）照常立即写出。
#[derive(Clone)]
struct FrameSink(Rc<RefCell<FrameSinkState>>);

struct FrameSinkState {
    out: Box<dyn Write>,
    pending: Vec<u8>,
    in_frame: bool,
}

impl FrameSink {
    fn new(out: Box<dyn Write>) -> Self {
        Self(Rc::new(RefCell::new(FrameSinkState {
            out,
            pending: Vec::with_capacity(64 * 1024),
            in_frame: false,
        })))
    }

    fn begin_frame(&self) {
        let mut state = self.0.borrow_mut();
        state.pending.clear();
        state.pending.extend_from_slice(BEGIN_SYNC);
        state.in_frame = true;
    }

    fn commit_frame(&self) -> io::Result<()> {
        let mut state = self.0.borrow_mut();
        state.in_frame = false;
        state.pending.extend_from_slice(END_SYNC);
        state.write_pending()
    }

    fn discard_frame(&self) {
        let mut state = self.0.borrow_mut();
        state.in_frame = false;
        state.pending.clear();
    }
}

impl FrameSinkState {
    fn write_pending(&mut self) -> io::Result<()> {
        let written = self.out.write_all(&self.pending);
        self.pending.clear();
        written?;
        self.out.flush()
    }
}

impl Write for FrameSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().pending.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self.0.borrow_mut();
        if state.in_frame {
            return Ok(());
        }
        state.write_pending()
    }
}

/// 终端支持的可选能力。
#[derive(Debug, Clone, Copy, Default)]
pub struct TerminalFeatures {
    /// 认识波浪线和带颜色的下划线。
    pub styled_underline: bool,
    /// 能显示图片，以及怎么把图片送过去。
    pub images: Option<ImageTransport>,
    /// 隔着网络，图片要画得小些，由终端放大。
    pub is_remote: bool,
}

/// Opaque terminal wrapper so the rest of the crate does not need to reference `ratatui` types.
pub struct RatatuiTerminal {
    terminal: Terminal<CellWriter<FrameSink>>,
    sink: FrameSink,
    images: Option<Images>,
    is_remote: bool,
    area: Rect,
    /// 终端里的光标现在是什么样。
    caret: CaretShape,
}

impl RatatuiTerminal {
    pub fn new(stdout: io::Stdout, features: TerminalFeatures) -> io::Result<Self> {
        let sink = FrameSink::new(Box::new(stdout));
        let writer = CellWriter::new(sink.clone(), features.styled_underline);
        let terminal = Terminal::new(writer)?;
        Ok(Self::with_parts(terminal, sink, features))
    }

    fn with_parts(
        terminal: Terminal<CellWriter<FrameSink>>,
        sink: FrameSink,
        features: TerminalFeatures,
    ) -> Self {
        let mut this = Self {
            terminal,
            sink,
            images: None,
            is_remote: features.is_remote,
            area: Rect::default(),
            caret: CaretShape::default(),
        };
        this.set_images(features.images);
        this
    }

    /// 换一种方式显示图片。以前传过的都不算数，下一帧会重新上传要用的。
    pub fn set_images(&mut self, transport: Option<ImageTransport>) {
        self.images = transport.map(|transport| Images {
            store: ImageStore::new(transport),
            sink: self.sink.clone(),
            cell_pixels: TYPICAL_CELL,
        });
        // 让下一帧重新量格子有多大。
        self.area = Rect::default();
    }

    pub fn draw<F>(&mut self, f: F) -> io::Result<()>
    where
        F: FnOnce(&mut dyn Backend, Rect),
    {
        self.sink.begin_frame();
        // 先处理窗口大小变化：它会清屏，图片要在清屏之后重新上传。
        let resized = self.terminal.autoresize();
        let area: Rect = self.terminal.get_frame().area().into();
        if let Some(images) = &mut self.images {
            images.store.begin_frame();
            if area != self.area {
                images.store.forget_uploads();
                let (mut width, mut height) = cell_pixels(self.terminal.backend_mut());
                while self.is_remote && width > TYPICAL_CELL.0 {
                    (width, height) = (width / 2, height / 2);
                }
                images.cell_pixels = (width, height);
            }
        }
        self.area = area;

        let images = self.images.as_mut();
        let mut caret = CaretShape::default();
        let drawn = resized.and_then(|()| {
            self.terminal.draw(|frame| {
                let mut backend = RatatuiBackend {
                    frame,
                    cursor: None,
                    caret: &mut caret,
                    images,
                };
                f(&mut backend, area);
            })?;
            if caret != self.caret {
                queue!(self.sink, caret_style(caret))?;
                self.caret = caret;
            }
            Ok(())
        });
        match drawn {
            Ok(_) => self.sink.commit_frame(),
            Err(err) => {
                self.sink.discard_frame();
                if let Some(images) = &mut self.images {
                    images.store.forget_uploads();
                }
                Err(err)
            }
        }
    }
}

impl Drop for RatatuiTerminal {
    fn drop(&mut self) {
        if let Some(images) = &mut self.images {
            let deleted = images.store.delete_all(&mut images.sink);
            let _ = deleted.and_then(|()| images.sink.flush());
        }
    }
}

fn caret_style(shape: CaretShape) -> SetCursorStyle {
    match shape {
        CaretShape::Bar => SetCursorStyle::BlinkingBar,
        CaretShape::Block => SetCursorStyle::SteadyBlock,
    }
}

/// 问不到格子的像素大小时按这个画，终端会缩放到实际大小。
const TYPICAL_CELL: (u16, u16) = (10, 20);

fn cell_pixels(backend: &mut CellWriter<FrameSink>) -> (u16, u16) {
    let Ok(size) = backend.window_size() else {
        return TYPICAL_CELL;
    };
    let (grid, pixels) = (size.columns_rows, size.pixels);
    let width = pixels.width.checked_div(grid.width);
    let height = pixels.height.checked_div(grid.height);
    match (width, height) {
        (Some(width @ 1..), Some(height @ 1..)) => (width, height),
        _ => TYPICAL_CELL,
    }
}

struct PaintWidget<'a> {
    cmds: &'a [PaintCmd],
}

impl Widget for PaintWidget<'_> {
    fn render(self, _area: RRect, buf: &mut Buffer) {
        paint(buf, self.cmds);
    }
}

/// 把画图命令落到格子上。测试用的后端也走这里，看到的才和真的一样。
pub(super) fn paint(buf: &mut Buffer, cmds: &[PaintCmd]) {
    for cmd in cmds {
        match cmd {
            PaintCmd::FillRect { rect, style } => fill_rect(buf, *rect, *style),
            PaintCmd::StyleRect { rect, style } => style_rect(buf, *rect, *style),
            PaintCmd::VLine {
                pos,
                len,
                ch,
                style,
            } => draw_vline(buf, *pos, *len, *ch, *style),
            PaintCmd::Text {
                pos,
                text,
                style,
                clip,
            } => draw_text(buf, *pos, text, *style, *clip),
            PaintCmd::Border { rect, style, kind } => draw_border(buf, *rect, *style, *kind),
        }
    }
}

fn to_ratatui_style(s: Style) -> RStyle {
    let mut out = RStyle::default();
    if let Some(fg) = s.fg {
        out = out.fg(to_ratatui_color(fg));
    }
    if let Some(bg) = s.bg {
        out = out.bg(to_ratatui_color(bg));
    }
    if let Some(underline) = s.underline {
        out = out.underline_color(to_ratatui_color(underline));
    }
    out = out.add_modifier(to_ratatui_mods(s.mods));
    out
}

fn to_ratatui_color(c: Color) -> RColor {
    match c {
        Color::Reset => RColor::Reset,
        Color::Rgb(r, g, b) => RColor::Rgb(r, g, b),
        Color::Indexed(i) => RColor::Indexed(i),
    }
}

fn to_ratatui_mods(m: Mod) -> RModifier {
    let mut out = RModifier::empty();
    if m.contains(Mod::BOLD) {
        out |= RModifier::BOLD;
    }
    if m.contains(Mod::DIM) {
        out |= RModifier::DIM;
    }
    if m.contains(Mod::ITALIC) {
        out |= RModifier::ITALIC;
    }
    if m.contains(Mod::UNDERLINE) {
        out |= RModifier::UNDERLINED;
    }
    if m.contains(Mod::UNDERCURL) {
        out |= UNDERCURL;
    }
    if m.contains(Mod::REVERSE) {
        out |= RModifier::REVERSED;
    }
    out
}

fn fill_rect(buf: &mut Buffer, rect: Rect, style: Style) {
    if rect.w == 0 || rect.h == 0 {
        return;
    }
    let style = to_ratatui_style(style);
    let right = rect.x.saturating_add(rect.w);
    let bottom = rect.y.saturating_add(rect.h);
    for y in rect.y..bottom {
        release_covered_half(buf, rect.x, y);
        for x in rect.x..right {
            if let Some(cell) = buf.cell_mut((x, y)) {
                // 先复位：`set_style` 只会叠加，浮层下面的粗体、暗淡会透到浮层文字上。
                cell.reset();
                cell.set_style(style);
            }
        }
    }
}

/// 从 `x` 开始画之前，如果 `x` 是左边某个宽字符的后半格，把那个字符换成空格。
/// 否则 ratatui 会当它仍占两格，跳过 `x` 不画。
fn release_covered_half(buf: &mut Buffer, x: u16, y: u16) {
    let Some(left) = x.checked_sub(1) else {
        return;
    };
    if let Some(cell) = buf.cell_mut((left, y)) {
        if UnicodeWidthStr::width(cell.symbol()) > 1 {
            cell.set_symbol(" ");
        }
    }
}

fn style_rect(buf: &mut Buffer, rect: Rect, style: Style) {
    if rect.w == 0 || rect.h == 0 {
        return;
    }
    let style = to_ratatui_style(style);
    let right = rect.x.saturating_add(rect.w);
    let bottom = rect.y.saturating_add(rect.h);
    for y in rect.y..bottom {
        for x in rect.x..right {
            if let Some(cell) = buf.cell_mut((x, y)) {
                let image_number = cell.symbol().starts_with(PLACEHOLDER).then_some(cell.fg);
                cell.set_style(style);
                if let Some(number) = image_number {
                    cell.set_fg(number);
                }
            }
        }
    }
}

fn draw_vline(buf: &mut Buffer, pos: Pos, len: u16, ch: char, style: Style) {
    if len == 0 {
        return;
    }
    let style = to_ratatui_style(style);
    let x = pos.x;
    let bottom = pos.y.saturating_add(len);
    for y in pos.y..bottom {
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_char(ch).set_style(style);
        }
    }
}

fn draw_text(buf: &mut Buffer, pos: Pos, text: &str, style: Style, clip: Option<Rect>) {
    let style = to_ratatui_style(style);
    // Default clip is the buffer area so we never partially render wide glyphs at the edge.
    let clip =
        clip.unwrap_or_else(|| Rect::new(buf.area.x, buf.area.y, buf.area.width, buf.area.height));
    let mut x = pos.x;
    let y = pos.y;
    if y < clip.y || y >= clip.bottom() {
        return;
    }
    for g in graphemes(text) {
        // 控制字符绝不能进 cell：cell 内容会原样写给终端，文件里的 ESC 序列就会被终端执行
        // （改标题、改写剪贴板……）。换行不占格；其余画成同为一格宽的可见符号，不影响列对齐，
        // 行中间单独的 `\r` 也是。
        if matches!(g, "\n" | "\r\n") {
            continue;
        }
        let mut picture = [0u8; 4];
        let g = match g.chars().next().and_then(control_picture) {
            Some(ch) => &*ch.encode_utf8(&mut picture),
            None => g,
        };
        let w = UnicodeWidthStr::width(g) as u16;
        if w == 0 {
            continue;
        }
        if x >= clip.right() {
            break;
        }
        // Do not partially render wide glyphs.
        if w > 1 && x.saturating_add(w).saturating_sub(1) >= clip.right() {
            break;
        }
        if !clip.contains(Pos::new(x, y)) {
            x = x.saturating_add(w);
            continue;
        }

        let Some(cell) = buf.cell_mut((x, y)) else {
            break;
        };
        if g.chars().count() == 1 {
            // Single unicode scalar value.
            if let Some(ch) = g.chars().next() {
                cell.set_char(ch).set_style(style);
            }
        } else {
            // Grapheme cluster (e.g. combining marks).
            cell.set_symbol(g).set_style(style);
        }

        // Basic wide-char handling: occupy next cells as spaces.
        for dx in 1..w {
            let xx = x.saturating_add(dx);
            if !clip.contains(Pos::new(xx, y)) {
                break;
            }
            let Some(cell) = buf.cell_mut((xx, y)) else {
                break;
            };
            cell.set_char(' ').set_style(style);
        }
        x = x.saturating_add(w);
    }
}

/// 控制字符对应的可见符号；普通字符返回 `None`。
fn control_picture(ch: char) -> Option<char> {
    match ch {
        '\t' => Some(' '),
        '\0'..='\x1f' => char::from_u32(0x2400 + ch as u32),
        '\x7f' => Some('\u{2421}'),
        _ if ch.is_control() => Some('\u{fffd}'),
        _ => None,
    }
}

fn draw_border(buf: &mut Buffer, rect: Rect, style: Style, kind: BorderKind) {
    if rect.w < 2 || rect.h < 2 {
        return;
    }

    let style = to_ratatui_style(style);
    let right = rect.x.saturating_add(rect.w).saturating_sub(1);
    let bottom = rect.y.saturating_add(rect.h).saturating_sub(1);

    let (tl, tr, bl, br, h, v) = match kind {
        BorderKind::Plain => ('┌', '┐', '└', '┘', '─', '│'),
    };

    // Top/bottom.
    if let Some(cell) = buf.cell_mut((rect.x, rect.y)) {
        cell.set_char(tl).set_style(style);
    }
    if let Some(cell) = buf.cell_mut((right, rect.y)) {
        cell.set_char(tr).set_style(style);
    }
    for x in rect.x.saturating_add(1)..right {
        if let Some(cell) = buf.cell_mut((x, rect.y)) {
            cell.set_char(h).set_style(style);
        }
    }

    if let Some(cell) = buf.cell_mut((rect.x, bottom)) {
        cell.set_char(bl).set_style(style);
    }
    if let Some(cell) = buf.cell_mut((right, bottom)) {
        cell.set_char(br).set_style(style);
    }
    for x in rect.x.saturating_add(1)..right {
        if let Some(cell) = buf.cell_mut((x, bottom)) {
            cell.set_char(h).set_style(style);
        }
    }

    // Left/right.
    for y in rect.y.saturating_add(1)..bottom {
        if let Some(cell) = buf.cell_mut((rect.x, y)) {
            cell.set_char(v).set_style(style);
        }
        if let Some(cell) = buf.cell_mut((right, y)) {
            cell.set_char(v).set_style(style);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/backend/ratatui.rs"]
mod tests;
