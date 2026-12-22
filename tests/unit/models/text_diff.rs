use super::*;

fn diff(old: &str, new: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let hunks = diff_lines(&Rope::from_str(old), &Rope::from_str(new));
    hunks.into_iter().map(|hunk| (hunk.old, hunk.new)).collect()
}

#[test]
fn changed_lines_are_grouped() {
    let old = "a\nb\nc\nd\ne\n";
    assert_eq!(diff(old, old), []);
    assert_eq!(diff(old, "a\r\nb\r\nc\r\nd\r\ne\r\n"), [], "line breaks");
    assert_eq!(diff(old, "a\nB\nc\nd\ne\n"), [(1..2, 1..2)]);
    assert_eq!(diff(old, "a\nb\nc\nx\ny\nd\ne\n"), [(3..3, 3..5)]);
    assert_eq!(diff(old, "b\nc\ne\n"), [(0..1, 0..0), (3..4, 2..2)]);
    assert_eq!(diff("", "a\n"), [(0..0, 0..1)]);
}

/// 按差异逐处换回去，应该正好得到旧的内容。
#[test]
fn reverting_every_hunk_gives_the_old_text() {
    let texts = [
        "",
        "a",
        "a\n",
        "\na",
        "a\nb\nc",
        "a\nb\nc\n",
        "a\nc\n",
        "b\nc\n",
        "a\nb\nx\nc\n",
        "a\nb\nc\nd\ne",
        "a\n\n\nc\n\n",
        "x\ny",
        "é\n中文\nc",
    ];
    for old in texts {
        for new in texts {
            let old = Rope::from_str(old);
            let mut now = Rope::from_str(new);
            // 从后往前换，前面的行号不会变。
            for hunk in diff_lines(&old, &now).iter().rev() {
                let (range, text) = hunk.revert(&old, &now, "\n");
                now.remove(range.clone());
                now.insert(range.start, &text);
            }
            assert_eq!(now, old, "{new:?} back to {old:?}");
        }
    }
}

/// 一步步编辑时更新出来的差异，每一步都要和正文对得上，而且相邻两处之间总隔着没改的行。
#[test]
fn following_edits_keeps_the_hunks_right() {
    use crate::models::text_change::{changed_span, TextChange};

    // 固定的线性同余随机数，失败了可以重来。
    let mut seed = 7_u64;
    let mut random = |below: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % below
    };
    let pieces = ["", "a", "b\n", "\n", "c\nd\n", "x\ny", "\r\n", "\r"];
    for _ in 0..200 {
        let text = |random: &mut dyn FnMut(usize) -> usize| -> String {
            (0..random(12))
                .map(|_| pieces[random(pieces.len())])
                .collect()
        };
        let old = Rope::from_str(&text(&mut random));
        let mut now = old.clone();
        let mut hunks = Vec::new();
        for _ in 0..12 {
            let lines = now.len_lines();
            let mut edits = Vec::new();
            for _ in 0..1 + random(2) {
                let start = random(now.len_chars() + 1);
                let end = (start + random(4)).min(now.len_chars());
                let edit = TextChange {
                    start,
                    deleted: now.slice(start..end).to_string().into(),
                    inserted: text(&mut random).into(),
                };
                edit.apply(&mut now);
                edits.push(edit);
            }
            let span = changed_span(&edits).unwrap();
            let edited = now.char_to_line(span.start)..now.char_to_line(span.end) + 1;
            update_diff(&mut hunks, &old, &now, edited, lines);

            let (mut old_row, mut new_row) = (0, 0);
            let end = Hunk {
                old: old.len_lines()..old.len_lines(),
                new: now.len_lines()..now.len_lines(),
            };
            for (index, hunk) in hunks.iter().chain([&end]).enumerate() {
                let same = hunk.old.start - old_row;
                assert_eq!(
                    hunk.new.start - new_row,
                    same,
                    "{old:?} -> {now:?}: {hunks:?}"
                );
                assert!(index == 0 || index == hunks.len() || same > 0, "{hunks:?}");
                for row in 0..same {
                    assert_eq!(line_at(&old, old_row + row), line_at(&now, new_row + row));
                }
                (old_row, new_row) = (hunk.old.end, hunk.new.end);
            }
        }
    }
}
