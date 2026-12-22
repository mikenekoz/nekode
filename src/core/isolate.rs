//! 第三方库处理用户的内容时可能崩溃，不能让它带走整个编辑器。

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    static IS_ISOLATED: Cell<bool> = const { Cell::new(false) };
}

/// 运行 `job`，崩溃时返回 `None`。`job` 改到一半的东西不能再用，所以只适合算出一个新结果。
pub fn isolate<T>(job: impl FnOnce() -> T) -> Option<T> {
    let was_isolated = IS_ISOLATED.replace(true);
    let result = catch_unwind(AssertUnwindSafe(job));
    IS_ISOLATED.set(was_isolated);
    result.ok()
}

/// 正在发生的崩溃会被 [`isolate`] 接住，不用收拾终端准备退出。
pub fn is_isolated() -> bool {
    IS_ISOLATED.get()
}
