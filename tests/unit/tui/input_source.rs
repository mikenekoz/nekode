use super::*;
use std::cell::RefCell;

const PINYIN: &str = "pinyin";

/// 开始时用的是 `source`，依次做这些事，返回每一步之后用的输入法。
fn sources(source: &str, steps: &[Letters]) -> Vec<String> {
    let current = RefCell::new(source.to_string());
    let switch = |source: &str| {
        let before = current.replace(source.to_string());
        (source == ENGLISH && before != ENGLISH).then_some(before)
    };
    let mut before = None;
    let after = steps.iter().map(|&letters| {
        before = switch_for(letters, before.take(), switch);
        current.borrow().clone()
    });
    after.collect()
}

#[test]
fn commands_are_typed_in_english_and_text_as_before() {
    use Letters::{Commands, Text};
    let steps = [Commands, Text, Commands, Text];
    assert_eq!(sources(PINYIN, &steps), [ENGLISH, PINYIN, ENGLISH, PINYIN]);
    // 本来就是英文，打字时也还是英文。
    assert_eq!(sources(ENGLISH, &steps), [ENGLISH; 4]);
    // 中间去过别处，回来又换了一次英文，不能忘了原来是什么。
    assert_eq!(
        sources(PINYIN, &[Commands, Commands, Text]),
        [ENGLISH, ENGLISH, PINYIN]
    );
}

#[test]
fn nothing_is_started_until_a_command_is_typed() {
    let mut here = InputSource::new(false);
    here.update(Some(Letters::Text));
    here.update(None);
    assert!(here.worker.is_none());
    let mut remote = InputSource::new(true);
    remote.update(Some(Letters::Commands));
    assert!(remote.worker.is_none());
}
