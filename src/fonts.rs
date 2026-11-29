//! 한글 글꼴: 실행 파일에 넣지 않고(용량 절약) 운영체제 글꼴을 불러온다.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

const CANDIDATES: &[(&str, u32)] = &[
    // Windows
    ("C:\\Windows\\Fonts\\malgun.ttf", 0),
    ("C:\\Windows\\Fonts\\gulim.ttc", 0),
    // macOS
    ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
    ("/System/Library/Fonts/Supplemental/AppleGothic.ttf", 0),
    // Linux (개발용)
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 1),
    ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 1),
    ("/usr/share/fonts/truetype/nanum/NanumGothic.ttf", 0),
];

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let windir = std::env::var("WINDIR").ok().map(|w| (format!("{w}\\Fonts\\malgun.ttf"), 0u32));
    for (path, idx) in windir.into_iter().chain(CANDIDATES.iter().map(|(p, i)| (p.to_string(), *i))) {
        if let Ok(bytes) = std::fs::read(&path) {
            let mut fd = FontData::from_owned(bytes);
            fd.index = idx;
            fonts.font_data.insert("korean".into(), Arc::new(fd));
            // 기본 글꼴 뒤에 넣어 영문은 기본, 한글은 이 글꼴로
            for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().push("korean".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}
