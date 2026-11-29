//! 화면 문구 한국어 / 영어. 문구 옆에 두 언어를 같이 적어 둔다: `tr("한국어", "English")`, `t!("{}개", "{} items", n)`.

use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

pub fn set_english(en: bool) {
    EN.store(en, Ordering::Relaxed);
}

pub fn en() -> bool {
    EN.load(Ordering::Relaxed)
}

/// 고정 문구
pub fn tr(ko: &'static str, en_: &'static str) -> &'static str {
    if en() { en_ } else { ko }
}

/// 운영체제 언어가 한국어면 한국어, 아니면 영어
pub fn system_default() -> &'static str {
    match sys_locale::get_locale() {
        Some(l) if l.to_lowercase().starts_with("ko") => "ko",
        Some(_) => "en",
        None => "ko",
    }
}

/// 서식 문구: `t!("한국어 {}", "English {}", 값...)`
#[macro_export]
macro_rules! t {
    ($ko:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::en() { format!($en $(, $arg)*) } else { format!($ko $(, $arg)*) }
    };
}
