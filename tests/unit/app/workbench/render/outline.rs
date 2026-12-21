use super::outline_height;

#[test]
fn uses_the_space_below_a_short_file_list() {
    // 40 行里文件只占 10 行：留一行空白，其余都给大纲。
    assert_eq!(outline_height(40, 10, 100), 29);
    // 大纲本身很短时只占需要的高度。
    assert_eq!(outline_height(40, 10, 5), 7);
}

#[test]
fn never_takes_more_than_two_fifths_from_a_long_file_list() {
    assert_eq!(outline_height(40, 500, 100), 16);
}

#[test]
fn hidden_when_empty_or_too_cramped() {
    assert_eq!(outline_height(40, 10, 0), 0);
    assert_eq!(outline_height(10, 50, 100), 0);
    assert_eq!(outline_height(0, 0, 3), 0);
    // 只有一两项时，矮一点也放得下。
    assert_eq!(outline_height(10, 50, 1), 3);
}
