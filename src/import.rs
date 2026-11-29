//! 카드 가져오기: SD 카드(또는 아무 폴더)의 사진·영상을 촬영 날짜 폴더로 복사.
//!
//! - 한 번 읽어서 저장 위치 1곳 + 백업 1곳에 동시에 쓴다(카드는 한 번만 읽음)
//! - 다 쓴 뒤 각 사본을 다시 읽어 원본과 같은지 검증(선택)
//! - 같은 이름·같은 크기 파일이 이미 있으면 "이미 가져옴"으로 건너뜀 → 카드를 다시 꽂아도 새 파일만
//! - 원본(카드)은 절대 건드리지 않는다

use crate::apply::{hash_file, Fnv};
use crate::model::MediaItem;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct ImportUi {
    pub open: bool,
    pub src: Option<PathBuf>,
    /// 가져올 파일 목록(원본 경로 순서 = 촬영 순)
    pub items: Vec<MediaItem>,
    pub prog: Option<Arc<Mutex<Progress>>>,
    pub cancel: Arc<AtomicBool>,
    /// 카드처럼 보이는 곳(DCIM·PRIVATE 폴더가 있는 드라이브)
    pub cards: Vec<PathBuf>,
    pub cards_checked: bool,
}

#[derive(Default)]
pub struct Progress {
    pub total_files: usize,
    pub done_files: usize,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub copied: usize,
    pub skipped: usize,
    pub failures: usize,
    pub current: String,
    pub log: Vec<String>,
    pub finished: bool,
    pub started: Option<std::time::Instant>,
    /// 가져온 날짜 폴더들(끝나고 열기용)
    pub folders: Vec<PathBuf>,
}

/// 폴더 규칙(“{년}-{월}-{일}” 또는 “{년}/{월}-{일}”)으로 상대 경로 만들기
pub fn folder_for(rule: &str, it: &MediaItem) -> PathBuf {
    let mut p = PathBuf::new();
    for part in rule.split(['/', '\\']) {
        let s = crate::apply::render_rule(part, it, 1);
        if !s.is_empty() {
            p.push(s);
        }
    }
    p
}

/// 카드처럼 보이는 드라이브·볼륨 찾기
pub fn find_cards(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = vec![];
    for r in roots {
        // 맥 /Volumes, 리눅스 /media/사용자 는 한 단계 안쪽이 볼륨
        let mut cands = vec![r.clone()];
        if let Ok(rd) = std::fs::read_dir(r) {
            if r.ends_with("Volumes") || r.ends_with("media") {
                cands.extend(rd.flatten().map(|e| e.path()));
            }
        }
        for c in cands {
            if c.join("DCIM").is_dir() || c.join("PRIVATE").is_dir() {
                v.push(c);
            }
        }
    }
    v
}

/// 저장 위치 하나에 대한 대상 경로. 같은 이름·같은 크기가 있으면 None(이미 가져옴).
fn dest_path(dir: &Path, name: &str, size: u64) -> Option<PathBuf> {
    let p = dir.join(name);
    match std::fs::metadata(&p) {
        Ok(m) if m.len() == size => None,
        Ok(_) => {
            // 이름은 같은데 내용이 다른 파일(다른 카드의 P1000001 등) → 뒤에 번호
            let (stem, ext) = (Path::new(name).file_stem().unwrap_or_default().to_string_lossy().into_owned(), Path::new(name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
            for k in 1..1000 {
                let q = dir.join(format!("{stem}_{k}{ext}"));
                match std::fs::metadata(&q) {
                    Ok(m) if m.len() == size => return None, // 전에 번호 붙여 가져온 것
                    Ok(_) => continue,
                    Err(_) => return Some(q),
                }
            }
            None
        }
        Err(_) => Some(p),
    }
}

pub struct Job {
    pub items: Vec<MediaItem>,
    pub dests: Vec<PathBuf>,
    pub rule: String,
    pub verify: bool,
}

pub fn run(job: Job, prog: Arc<Mutex<Progress>>, cancel: Arc<AtomicBool>, ctx: eframe::egui::Context) {
    use crate::i18n::tr;
    {
        let mut p = prog.lock().unwrap();
        p.total_files = job.items.len();
        p.total_bytes = job.items.iter().map(|i| i.size).sum();
        p.started = Some(std::time::Instant::now());
    }
    let mut buf = vec![0u8; 8 << 20];
    for it in &job.items {
        if cancel.load(Ordering::Relaxed) {
            prog.lock().unwrap().log.push(tr("중지했어요. 이미 복사된 파일은 그대로 있어요.", "Stopped. Files already copied stay where they are.").into());
            break;
        }
        let name = it.file_name();
        prog.lock().unwrap().current = name.clone();
        let rel = folder_for(&job.rule, it);
        // 저장 위치마다 대상 경로(이미 있으면 건너뜀)
        let targets: Vec<(PathBuf, PathBuf)> = job
            .dests
            .iter()
            .filter_map(|d| {
                let dir = d.join(&rel);
                dest_path(&dir, &name, it.size).map(|p| (dir, p))
            })
            .collect();
        {
            let mut p = prog.lock().unwrap();
            let folder = job.dests[0].join(&rel);
            if !p.folders.contains(&folder) {
                p.folders.push(folder);
            }
        }
        if targets.is_empty() {
            let mut p = prog.lock().unwrap();
            p.skipped += 1;
            p.done_files += 1;
            p.done_bytes += it.size;
            continue;
        }
        match copy_multi(&it.path, &targets, job.verify, &mut buf, &prog, &cancel, &ctx) {
            Ok(()) => {
                let mut p = prog.lock().unwrap();
                p.copied += 1;
                p.log.push(format!("[OK] {} → {}", name, rel.display()));
            }
            Err(e) => {
                let mut p = prog.lock().unwrap();
                p.failures += 1;
                p.log.push(crate::t!("[실패] {}: {e}", "[Failed] {}: {e}", name));
            }
        }
        // XMP 사이드카가 있으면 같이(작아서 검증 생략)
        let side = crate::xmp::sidecar_path(&it.path);
        if side.is_file() {
            for (dir, _) in &targets {
                let _ = std::fs::copy(&side, dir.join(side.file_name().unwrap_or_default()));
            }
        }
        prog.lock().unwrap().done_files += 1;
        ctx.request_repaint();
    }
    prog.lock().unwrap().finished = true;
    ctx.request_repaint();
}

/// 원본을 한 번 읽어 여러 곳에 쓰고, (선택) 각 사본을 다시 읽어 검증
fn copy_multi(src: &Path, targets: &[(PathBuf, PathBuf)], verify: bool, buf: &mut [u8], prog: &Arc<Mutex<Progress>>, cancel: &AtomicBool, ctx: &eframe::egui::Context) -> Result<(), String> {
    use crate::i18n::tr;
    let tmps: Vec<PathBuf> = targets.iter().map(|(_, p)| p.with_extension(format!("{}.sc-part", p.extension().unwrap_or_default().to_string_lossy()))).collect();
    let r = (|| -> Result<(), String> {
        let mut outs = vec![];
        for ((dir, _), tmp) in targets.iter().zip(&tmps) {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            outs.push(std::fs::File::create(tmp).map_err(|e| format!("{}: {e}", dir.display()))?);
        }
        let mut fi = std::fs::File::open(src).map_err(|e| e.to_string())?;
        let mut h = Fnv::new();
        let mut last = std::time::Instant::now();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(tr("중지함", "Stopped").into());
            }
            let n = fi.read(buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if verify {
                h.update(&buf[..n]);
            }
            for o in &mut outs {
                o.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            }
            prog.lock().unwrap().done_bytes += n as u64;
            if last.elapsed().as_millis() > 100 {
                ctx.request_repaint();
                last = std::time::Instant::now();
            }
        }
        for o in &outs {
            o.sync_all().map_err(|e| e.to_string())?;
        }
        drop(outs);
        let ls = std::fs::metadata(src).map_err(|e| e.to_string())?.len();
        let mtime = std::fs::metadata(src).and_then(|m| m.modified()).ok();
        for tmp in &tmps {
            let ld = std::fs::metadata(tmp).map_err(|e| e.to_string())?.len();
            if ls != ld {
                return Err(crate::t!("크기 불일치 {ls} ≠ {ld}", "Size mismatch {ls} ≠ {ld}"));
            }
            if verify && hash_file(tmp).map_err(|e| e.to_string())? != h.0 {
                return Err(tr("검증 실패: 사본 내용이 원본과 다름", "Verification failed: the copy differs from the original").into());
            }
            if let Some(t) = mtime {
                let _ = std::fs::File::options().write(true).open(tmp).and_then(|f| f.set_modified(t));
            }
        }
        for ((_, dest), tmp) in targets.iter().zip(&tmps) {
            std::fs::rename(tmp, dest).map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    if r.is_err() {
        for t in &tmps {
            let _ = std::fs::remove_file(t);
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_two_places_and_skip() {
        let base = std::env::temp_dir().join(format!("sc_imp_{}", std::process::id()));
        let card = base.join("card/DCIM/100_PANA");
        std::fs::create_dir_all(&card).unwrap();
        std::fs::write(card.join("P1000001.JPG"), vec![7u8; 100_000]).unwrap();
        std::fs::write(card.join("P1000002.MP4"), vec![9u8; 50_000]).unwrap();
        assert_eq!(find_cards(&[base.join("card")]).len(), 1);
        let items = crate::scan::scan(&base.join("card"), true);
        assert_eq!(items.len(), 2);
        let (a, b) = (base.join("main"), base.join("backup"));
        let go = || {
            let prog = Arc::new(Mutex::new(Progress::default()));
            run(Job { items: items.clone(), dests: vec![a.clone(), b.clone()], rule: "{년}/{월}-{일}".into(), verify: true }, prog.clone(), Arc::new(AtomicBool::new(false)), eframe::egui::Context::default());
            let p = prog.lock().unwrap();
            (p.copied, p.skipped, p.failures)
        };
        assert_eq!(go(), (2, 0, 0));
        let rel = folder_for("{년}/{월}-{일}", &items[0]);
        assert_eq!(rel.components().count(), 2);
        for d in [&a, &b] {
            assert_eq!(std::fs::read(d.join(&rel).join("P1000001.JPG")).unwrap().len(), 100_000);
        }
        // 다시 하면 전부 건너뜀
        assert_eq!(go(), (0, 2, 0));
        std::fs::remove_dir_all(&base).ok();
    }
}
