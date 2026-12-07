//! 介面語言（繁體中文 / English）。

use std::cell::Cell;

thread_local! {
    static ENGLISH: Cell<bool> = const { Cell::new(false) };
}

pub fn set_english(en: bool) {
    ENGLISH.with(|e| e.set(en));
}

pub fn is_english() -> bool {
    ENGLISH.with(|e| e.get())
}

/// 依目前介面語言選字串
pub fn t(zh: &'static str, en: &'static str) -> &'static str {
    if is_english() {
        en
    } else {
        zh
    }
}
