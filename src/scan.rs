//! 폴더 스캔: 지원 파일 목록 + 촬영 시각 + 기존 XMP 표시 읽기.

use crate::model::{Kind, MediaItem};
use chrono::NaiveDateTime;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub fn scan(dir: &Path, recursive: bool) -> Vec<MediaItem> {
    let prog = ScanProgress::default();
    run(dir, recursive, &prog)
}

/// 뒤에서 도는 폴더 불러오기의 진행 상황(화면이 멈추지 않게)
#[derive(Default)]
pub struct ScanProgress {
    /// 찾아본 폴더 수
    pub dirs: AtomicUsize,
    /// 찾은 사진·영상 수
    pub found: AtomicUsize,
    /// 촬영 정보·표시까지 읽은 수
    pub read: AtomicUsize,
    /// 0 파일 찾는 중 · 1 정보 읽는 중 · 2 끝
    pub phase: AtomicUsize,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
    pub result: Mutex<Option<Vec<MediaItem>>>,
}

/// 뒤에서 불러오기 시작. 끝나면 `prog.result` 에 목록이 들어간다(취소하면 거기까지 읽은 것).
pub fn scan_bg(dir: PathBuf, recursive: bool, prog: Arc<ScanProgress>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let items = run(&dir, recursive, &prog);
        *prog.result.lock().unwrap() = Some(items);
        prog.phase.store(2, Ordering::Relaxed);
        ctx.request_repaint();
    });
}

fn run(dir: &Path, recursive: bool, prog: &ScanProgress) -> Vec<MediaItem> {
    // 1) 파일 찾기(빠름) 2) 하나씩 촬영 정보·XMP 읽기(느림) — 둘 다 진행률을 알린다
    let mut files = Vec::new();
    find(dir, recursive, &mut files, prog);
    prog.phase.store(1, Ordering::Relaxed);
    let mut out = Vec::with_capacity(files.len());
    // 시험용: 느린 디스크 흉내(SC_SCAN_DELAY_US=마이크로초)
    let delay = std::env::var("SC_SCAN_DELAY_US").ok().and_then(|v| v.parse::<u64>().ok());
    for (p, kind, md) in files {
        if let Some(us) = delay {
            std::thread::sleep(std::time::Duration::from_micros(us));
        }
        if prog.cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(n) = p.file_name() {
            *prog.current.lock().unwrap() = n.to_string_lossy().into_owned();
        }
        let meta = crate::meta::read(&p, kind);
        let (captured, from_exif) = match meta.captured {
            Some(t) => (t, true),
            None => (mtime(&md), false),
        };
        let marks = crate::xmp::read(&p);
        out.push(MediaItem { path: p, kind, size: md.len(), captured, captured_from_exif: from_exif, meta, saved_marks: marks.clone(), marks });
        prog.read.fetch_add(1, Ordering::Relaxed);
    }
    // 사진·영상 섞어서 촬영 시각 순, 같으면 파일명 순
    out.sort_by(|a, b| a.captured.cmp(&b.captured).then_with(|| a.path.cmp(&b.path)));
    out
}

fn find(dir: &Path, recursive: bool, out: &mut Vec<(PathBuf, Kind, std::fs::Metadata)>, prog: &ScanProgress) {
    if prog.cancel.load(Ordering::Relaxed) {
        return;
    }
    prog.dirs.fetch_add(1, Ordering::Relaxed);
    *prog.current.lock().unwrap() = dir.display().to_string();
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
        out.push((p, kind, md));
        prog.found.fetch_add(1, Ordering::Relaxed);
    }
    for d in subdirs {
        find(&d, recursive, out, prog);
    }
}

fn is_hidden(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.') || n.starts_with('$'))
}

fn mtime(md: &std::fs::Metadata) -> NaiveDateTime {
    let t = md.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    chrono::DateTime::<chrono::Local>::from(t).naive_local()
}
