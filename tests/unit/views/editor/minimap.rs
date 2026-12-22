use super::*;
use crate::kernel::editor::syntax::SyntaxDocument;
use crate::ui::core::image::ImageData;
use std::path::Path;

const TEXT: Rgb = (200, 200, 200);
const KEYWORD: Rgb = (255, 0, 0);
const ERROR: Rgb = (9, 9, 9);

fn source(text: &str) -> TileSource {
    let rope = Rope::from_str(text);
    let mut syntax = [TEXT; SyntaxColorGroup::COUNT];
    syntax[SyntaxColorGroup::Keyword as usize] = KEYWORD;
    let document = SyntaxDocument::for_path(Path::new("a.rs"), &rope);
    TileSource {
        syntax: document.map(|doc| (doc.language(), doc.trees().clone())),
        rope,
        marks: BTreeMap::new(),
        changes: BTreeMap::new(),
        ink: MinimapInk {
            text: TEXT,
            syntax,
            tab_size: 4,
        },
    }
}

fn view(total_lines: usize, line_offset: usize) -> MinimapView {
    MinimapView::new(Rect::new(50, 2, COLS, 40), 8, total_lines, line_offset, 40)
}

#[test]
fn a_short_file_stays_put_and_the_slider_moves_over_it() {
    let top = view(200, 0);
    assert_eq!((top.top_row, top.slider), (0, (0, 5)));
    let end = view(200, 160);
    assert_eq!((end.top_row, end.slider), (0, (20, 5)));
    assert_eq!(top.line_at(3), 28);
    assert_eq!(top.lines_for_drag(2), 16);
    // 只比一屏长一点的文件，拖到底也不会超过太多。
    assert_eq!(view(41, 1).slider, (0, 5));
}

#[test]
fn a_long_file_scrolls_so_that_the_slider_spans_the_whole_height() {
    let total = 10_000;
    let last_offset = total - 40;
    assert_eq!(view(total, 0).slider.0, 0);
    let end = view(total, last_offset);
    assert_eq!(end.top_row, total / 8 - 40);
    assert_eq!(end.slider, (35, 5));
    // 从顶上拖到底，正好滚完整个文件。
    let dragged = view(total, 0).lines_for_drag(35);
    assert!((last_offset as isize - dragged).abs() < 8, "{dragged}");

    for offset in (0..total).step_by(37) {
        let view = view(total, offset);
        let slider = view.top_row + view.slider.0 as usize;
        assert!(
            slider.abs_diff(offset.min(last_offset) / 8) <= 5,
            "{offset}"
        );
        assert!(view.slider.0 + view.slider.1 <= 40);
    }
}

#[test]
fn tiles_cover_every_row_exactly_once() {
    for (total, offset) in [(10, 0), (5_000, 0), (5_000, 1_234), (100_000, 99_000)] {
        let view = view(total, offset);
        let mut rows = Vec::new();
        for (index, first_row, area) in view.tiles() {
            assert!(first_row + area.h as usize <= TILE_ROWS);
            let first = index * TILE_ROWS + first_row;
            rows.extend((0..area.h).map(|y| (area.y + y, first + y as usize)));
        }
        let expected = (0..40).map(|y| (2 + y, view.top_row + y as usize));
        assert_eq!(rows, expected.collect::<Vec<_>>());
    }
}

#[test]
fn dots_follow_the_text_and_its_colors() {
    let mut source = source("fn aaaaaaaaaaaaa\n\n\tif x\n");
    let MinimapTile::Dots(cells) = MinimapTile::render(&source, 0, None) else {
        panic!("dots");
    };
    assert_eq!(cells.len(), TILE_ROWS * COLS as usize);
    // 第一格 8 列：第 1 行前半是关键字、后半有字，第 3 行只有后半有字。
    assert_eq!(cells[0].0, '\u{2829}');
    assert_eq!(cells[1], ('\u{2809}', TEXT));
    assert_eq!(cells[2].0, '\u{2800}');
    assert_eq!(cells[COLS as usize].0, '\u{2800}');

    source.marks.insert(2, ERROR);
    let MinimapTile::Dots(cells) = MinimapTile::render(&source, 0, None) else {
        panic!("dots");
    };
    assert_eq!(cells[0].1, ERROR);
}

#[test]
fn pixels_match_the_cell_size_and_leave_blanks_transparent() {
    let mut source = source("fn main() {}\n\nlet x = 1;\n");
    source.marks.insert(1, ERROR);
    let MinimapTile::Pixels(image) = MinimapTile::render(&source, 0, Some((8, 16))) else {
        panic!("pixels");
    };
    let ImageData::Rgba {
        width,
        height,
        zlib,
    } = image.data();
    assert_eq!((*width, *height), (80, 32 * 16));
    let pixels = miniz_oxide::inflate::decompress_to_vec_zlib(zlib).unwrap();
    let pixel = |x: usize, y: usize| {
        let at = (y * 80 + x) * 4;
        ((pixels[at], pixels[at + 1], pixels[at + 2]), pixels[at + 3])
    };
    // 每行代码两个像素高，每列一个像素宽。
    assert_eq!(pixel(0, 1).0, KEYWORD);
    assert!(pixel(0, 0).1 < pixel(0, 1).1);
    assert_eq!(pixel(2, 1).1, 0);
    assert_eq!(pixel(3, 1).0, TEXT);
    assert_eq!(pixel(40, 1).1, 0);
    // 有错误的行整行着色。
    assert_eq!(pixel(79, 3).0, ERROR);
    assert!(pixel(79, 3).1 > 0);
}

#[test]
fn any_text_and_cell_size_can_be_drawn() {
    let text = "\t\t中文 emoji 🎉 e\u{301}\r\n\u{0}\u{1b}[31m\n".repeat(40) + &"x".repeat(500);
    let source = source(&text);
    for cell in [Some((1, 1)), Some((7, 13)), Some((17, 35)), None] {
        for index in 0..3 {
            MinimapTile::render(&source, index, cell);
        }
    }
}
