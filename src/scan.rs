//! 폴더 스캔: 지원 파일 목록 + 촬영 시각 + 기존 XMP 표시 읽기.

use crate::model::{Kind, MediaItem};
use crate::photo;
use chrono::NaiveDateTime;
use std::path::Path;

pub fn scan(dir: &Path, recursive: bool) -> Vec<MediaItem> {
    let mut out = Vec::new();
    walk(dir, recursive, &mut out);
    // 사진·영상 섞어서 촬영 시각 순, 같으면 파일명 순
    out.sort_by(|a, b| a.captured.cmp(&b.captured).then_with(|| a.path.cmp(&b.path)));
    out
}

fn walk(dir: &Path, recursive: bool, out: &mut Vec<MediaItem>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            if recursive && !is_hidden(&p) {
                subdirs.push(p);
            }
            continue;
        }
        let Some(kind) = Kind::from_path(&p) else { continue };
        let (captured, from_exif) = match capture_time(&p, kind) {
            Some(t) => (t, true),
            None => (mtime(&md), false),
        };
        let marks = crate::xmp::read(&p);
        out.push(MediaItem {
            path: p,
            kind,
            size: md.len(),
            captured,
            captured_from_exif: from_exif,
            saved_marks: marks.clone(),
            marks,
        });
    }
    for d in subdirs {
        walk(&d, recursive, out);
    }
}

fn is_hidden(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.') || n.starts_with('$'))
}

fn mtime(md: &std::fs::Metadata) -> NaiveDateTime {
    let t = md.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    chrono::DateTime::<chrono::Local>::from(t).naive_local()
}

/// EXIF DateTimeOriginal. 사진은 파일 앞부분만 읽는다(빠름).
/// RAW(RW2 등)는 내장 JPEG 의 EXIF 를 쓴다.
/// 영상은 아직 수정 시각 사용(TODO: ffprobe creation_time 을 백그라운드로).
fn capture_time(p: &Path, kind: Kind) -> Option<NaiveDateTime> {
    if kind.is_video() {
        return None;
    }
    let head = photo::read_head(p, 4 << 20).ok()?;
    if let Some(t) = exif_time(&head) {
        return Some(t);
    }
    if kind == Kind::Raw {
        for (off, _, _) in photo::embedded_jpegs(&head) {
            if let Some(t) = exif_time(&head[off..]) {
                return Some(t);
            }
        }
    }
    None
}

fn exif_time(buf: &[u8]) -> Option<NaiveDateTime> {
    let exif = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(buf)).ok()?;
    let f = exif
        .get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)
        .or_else(|| exif.get_field(exif::Tag::DateTime, exif::In::PRIMARY))?;
    let s = match &f.value {
        exif::Value::Ascii(v) => String::from_utf8_lossy(v.first()?).into_owned(),
        _ => return None,
    };
    NaiveDateTime::parse_from_str(s.trim(), "%Y:%m:%d %H:%M:%S").ok()
}
