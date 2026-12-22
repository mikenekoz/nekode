use super::*;

#[test]
fn it_splits_like_the_unicode_rules() {
    let pieces = [
        "a", " ", "中", "鿿", "䀀", "é", "\u{301}", "\u{200d}", "👍", "🏽", "👩", "🇨", "🇳", "\r",
        "\n", "\t", "각", "ᄀ", "ᅡ", "\u{fe0f}", "क", "्", "\u{600}", "。",
    ];
    // 每三个相邻的组合都试一遍。
    for a in pieces {
        for b in pieces {
            for c in pieces {
                let text = [a, b, c].concat();
                let expected: Vec<&str> = text.graphemes(true).collect();
                assert_eq!(graphemes(&text).collect::<Vec<_>>(), expected, "{text:?}");
            }
        }
    }
}
