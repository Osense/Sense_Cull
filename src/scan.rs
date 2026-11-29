//! 폴더 스캔: 지원 파일 목록 + 촬영 시각 + 기존 XMP 표시 읽기.

use crate::model::{Kind, MediaItem};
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
        let meta = crate::meta::read(&p, kind);
        let (captured, from_exif) = match meta.captured {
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
            meta,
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
