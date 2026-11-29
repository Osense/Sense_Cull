//! 데이터 모델: 미디어 항목과 사용자가 매긴 표시(별점·채택/탈락·이름·이동/복사 예약).
//! 원본 파일은 "적용" 화면에서 실행하기 전까지 절대 건드리지 않는다.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};


#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Photo,
    Raw,
    Video,
}

impl Kind {
    pub fn from_path(p: &Path) -> Option<Kind> {
        let ext = p.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "jpg" | "jpeg" | "png" => Kind::Photo,
            "rw2" | "raw" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "raf" => Kind::Raw,
            "mp4" | "mov" | "m4v" | "mts" | "m2ts" | "ts" | "mxf" | "avi" | "mkv" | "webm" | "mpg" | "mpeg" | "vob" | "3gp" | "wmv" | "flv" | "dv" => Kind::Video,
            _ => return None,
        })
    }
    pub fn is_video(self) -> bool {
        self == Kind::Video
    }
    pub fn label(self) -> &'static str {
        match self {
            Kind::Photo => crate::i18n::tr("사진", "Photo"),
            Kind::Raw => "RAW",
            Kind::Video => crate::i18n::tr("영상", "Video"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Flag {
    #[default]
    None,
    Pick,
    Reject,
}

/// 영상 안의 고른 구간(초)
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub start: f64,
    pub end: f64,
    /// 러프컷 순서(작을수록 앞). None 이면 정한 것들 뒤에 촬영 순서대로.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
}

/// 영상 안의 마커(초 + 메모)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub t: f64,
    #[serde(default)]
    pub note: String,
}

/// 사용자가 매긴 표시. 되돌리기(Ctrl+Z) 단위로 통째로 스냅샷한다.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    pub rating: u8, // 0 = 없음, 1..=5
    pub flag: Flag,
    /// 수동으로 바꾼 새 이름(확장자 제외). None 이면 원래 이름 유지.
    pub new_stem: Option<String>,
    /// 이동할 즐겨찾기 슬롯(0..9). 하나만.
    pub move_to: Option<usize>,
    /// 복사할 즐겨찾기 슬롯들.
    pub copy_to: Vec<usize>,
    /// 인/아웃 구간(영상). 파일 작업이 아니라 XML 내보내기용 표시.
    pub ranges: Vec<Range>,
    pub markers: Vec<Marker>,
    /// 색 라벨 (라이트룸·프리미어·다빈치로 넘어감)
    pub label: Option<Label>,
    /// 키워드(인터뷰, B롤…). XML 에서 프리미어 빈(bin)으로 나뉜다.
    pub keywords: Vec<String>,
}

/// 색 라벨. 라이트룸 단축키처럼 6 빨강 · 7 노랑 · 8 초록 · 9 파랑, 보라는 버튼으로.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Label {
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
}

impl Label {
    pub const ALL: [Label; 5] = [Label::Red, Label::Yellow, Label::Green, Label::Blue, Label::Purple];
    /// XMP xmp:Label 값(라이트룸·브리지 기본 이름)
    pub fn xmp(self) -> &'static str {
        match self {
            Label::Red => "Red",
            Label::Yellow => "Yellow",
            Label::Green => "Green",
            Label::Blue => "Blue",
            Label::Purple => "Purple",
        }
    }
    pub fn from_xmp(s: &str) -> Option<Label> {
        Label::ALL.into_iter().find(|l| l.xmp().eq_ignore_ascii_case(s.trim()))
    }
    /// 프리미어 FCP XML 라벨 이름
    pub fn premiere(self) -> &'static str {
        match self {
            Label::Red => "Rose",
            Label::Yellow => "Yellow",
            Label::Green => "Forest",
            Label::Blue => "Cerulean",
            Label::Purple => "Violet",
        }
    }
    pub fn name(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Label::Red => tr("빨강", "Red"),
            Label::Yellow => tr("노랑", "Yellow"),
            Label::Green => tr("초록", "Green"),
            Label::Blue => tr("파랑", "Blue"),
            Label::Purple => tr("보라", "Purple"),
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Label::Red => "6",
            Label::Yellow => "7",
            Label::Green => "8",
            Label::Blue => "9",
            Label::Purple => "",
        }
    }
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Label::Red => [235, 87, 87],
            Label::Yellow => [242, 201, 76],
            Label::Green => [111, 207, 151],
            Label::Blue => [86, 156, 245],
            Label::Purple => [154, 132, 255],
        }
    }
}

impl Marks {
    /// '적용하기'로 실제 바꿀 것이 있는지(구간·마커는 제외)
    pub fn needs_apply(&self, saved: &Marks) -> bool {
        self.has_file_ops() || self.xmp_differs(saved)
    }
    /// XMP 사이드카에 쓸 값(별점·플래그·라벨·키워드)이 바뀌었는지
    pub fn xmp_differs(&self, saved: &Marks) -> bool {
        self.rating != saved.rating || self.flag != saved.flag || self.label != saved.label || self.keywords != saved.keywords
    }
    pub fn has_file_ops(&self) -> bool {
        self.new_stem.is_some() || self.move_to.is_some() || !self.copy_to.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct MediaItem {
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    /// 촬영 시각(EXIF 우선, 없으면 수정 시각). 정렬 기준.
    pub captured: chrono::NaiveDateTime,
    pub captured_from_exif: bool,
    /// 카메라·렌즈·노출·해상도 등 (이름 규칙 태그와 정보 패널용)
    pub meta: crate::meta::Meta,
    pub marks: Marks,
    /// 디스크에 이미 있던 XMP 사이드카에서 읽은 값과 같은지(변경 여부 판단용)
    pub saved_marks: Marks,
}

impl MediaItem {
    pub fn file_name(&self) -> String {
        self.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn stem(&self) -> String {
        self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn ext(&self) -> String {
        self.path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn folder_name(&self) -> String {
        self.path
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
    pub fn dirty(&self) -> bool {
        self.marks != self.saved_marks
    }
}

/// 사람이 읽는 크기 문자열
pub fn human_size(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", U[i]) }
}
