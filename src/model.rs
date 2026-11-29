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
}

impl Marks {
    /// '적용하기'로 실제 바꿀 것이 있는지(구간·마커는 제외)
    pub fn needs_apply(&self, saved: &Marks) -> bool {
        self.has_file_ops() || self.rating != saved.rating || self.flag != saved.flag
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
