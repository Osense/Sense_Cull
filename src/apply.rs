//! "적용" 단계: 표시해 둔 변경(XMP 기록, 이름 변경, 이동, 복사)을 한꺼번에 실행.
//! 미리보기 계획을 만들고 → 이름 충돌 경고 → 실행(진행률, 복사 검증).

use crate::model::MediaItem;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 이름 규칙 태그 묶음: (묶음 이름, [(태그, 예시)]). 영어 화면에서는 영어 태그를 보여 준다(둘 다 동작).
pub fn tag_groups() -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    use crate::i18n::tr;
    let en = crate::i18n::en();
    // (한국어 태그, 영어 태그, 예시)
    let g = |v: &[(&'static str, &'static str, &'static str)]| v.iter().map(|&(k, e, ex)| (if en { e } else { k }, ex)).collect::<Vec<_>>();
    vec![
        (
            tr("촬영 날짜·시간", "Date & time"),
            g(&[
                ("{촬영일}", "{date}", "20261128"),
                ("{촬영시간}", "{time}", "143005"),
                ("{년}", "{year}", "2026"),
                ("{월}", "{month}", "11"),
                ("{일}", "{day}", "28"),
                ("{시}", "{hour}", "14"),
                ("{분}", "{minute}", "30"),
                ("{초}", "{second}", "05"),
            ]),
        ),
        (
            tr("카메라·촬영 정보", "Camera & shot"),
            g(&[
                ("{카메라}", "{camera}", "DC-S5M2X"),
                ("{제조사}", "{make}", "Panasonic"),
                ("{렌즈}", "{lens}", "LUMIX S 20-60"),
                ("{ISO}", "{iso}", "800"),
                ("{셔터}", "{shutter}", "1-250"),
                ("{조리개}", "{aperture}", "F2.8"),
                ("{초점거리}", "{focal}", "35mm"),
                ("{해상도}", "{res}", "3840x2160"),
                ("{fps}", "{fps}", "59.94p"),
                ("{코덱}", "{codec}", "H264"),
            ]),
        ),
        (
            tr("파일·표시", "File & marks"),
            g(&[
                ("{원본이름}", "{name}", "P1000123"),
                ("{폴더명}", "{folder}", tr("상위 폴더", "parent folder")),
                ("{별점}", "{rating}", "0~5"),
                ("{종류}", "{type}", tr("사진/RAW/영상", "photo/RAW/video")),
                ("{번호}", "{seq}", "001"),
                ("{번호:4}", "{seq:4}", "0001"),
            ]),
        ),
    ]
}

/// 영어 태그 → 한국어 태그
const ALIASES: &[(&str, &str)] = &[
    ("{date}", "{촬영일}"),
    ("{time}", "{촬영시간}"),
    ("{year}", "{년}"),
    ("{month}", "{월}"),
    ("{day}", "{일}"),
    ("{hour}", "{시}"),
    ("{minute}", "{분}"),
    ("{second}", "{초}"),
    ("{camera}", "{카메라}"),
    ("{make}", "{제조사}"),
    ("{lens}", "{렌즈}"),
    ("{iso}", "{ISO}"),
    ("{shutter}", "{셔터}"),
    ("{aperture}", "{조리개}"),
    ("{focal}", "{초점거리}"),
    ("{res}", "{해상도}"),
    ("{codec}", "{코덱}"),
    ("{folder}", "{폴더명}"),
    ("{name}", "{원본이름}"),
    ("{rating}", "{별점}"),
    ("{type}", "{종류}"),
    ("{seq}", "{번호}"),
    ("{seq:", "{번호:"),
];

/// 영상의 해상도·fps·코덱 태그가 쓰였는지(MP4/MOV 가 아니면 따로 읽어야 해서)
pub fn uses_tech_tags(rule: &str) -> bool {
    ["{해상도}", "{res}", "{fps}", "{코덱}", "{codec}"].iter().any(|t| rule.contains(t))
}

pub fn render_rule(rule: &str, it: &MediaItem, seq: usize) -> String {
    let mut rule = rule.to_string();
    for (en, ko) in ALIASES {
        rule = rule.replace(en, ko);
    }
    let c = &it.captured;
    let m = &it.meta;
    let mut s = rule
        .replace("{촬영일}", &c.format("%Y%m%d").to_string())
        .replace("{촬영시간}", &c.format("%H%M%S").to_string())
        .replace("{년}", &c.format("%Y").to_string())
        .replace("{월}", &c.format("%m").to_string())
        .replace("{일}", &c.format("%d").to_string())
        .replace("{시}", &c.format("%H").to_string())
        .replace("{분}", &c.format("%M").to_string())
        .replace("{초}", &c.format("%S").to_string())
        .replace("{카메라}", &m.model)
        .replace("{제조사}", &m.make)
        .replace("{렌즈}", &m.lens.replace('/', "-"))
        .replace("{ISO}", &m.iso.map(|i| i.to_string()).unwrap_or_default())
        .replace("{셔터}", &m.shutter_str())
        .replace("{조리개}", &m.aperture_str())
        .replace("{초점거리}", &m.focal_str())
        .replace("{해상도}", &m.res_str())
        .replace("{fps}", &m.fps_str())
        .replace("{코덱}", &m.codec)
        .replace("{폴더명}", &it.folder_name())
        .replace("{원본이름}", &it.stem())
        .replace("{별점}", &it.marks.rating.to_string())
        .replace("{종류}", it.kind.label())
        .replace("{번호}", &format!("{seq:03}"));
    // {번호:N}
    while let Some(i) = s.find("{번호:") {
        let Some(j) = s[i..].find('}') else { break };
        let n: usize = s[i + "{번호:".len()..i + j].parse().unwrap_or(3).clamp(1, 8);
        s.replace_range(i..i + j + 1, &format!("{seq:0n$}"));
    }
    tidy_empty(&sanitize(&s))
}

/// 정보가 없어 빈 태그가 생기면 남는 "__", "--" 를 정리
fn tidy_empty(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '_' | '-' | ' ') && out.ends_with(ch) {
            continue;
        }
        out.push(ch);
    }
    let t = out.trim_matches(|c| matches!(c, '_' | '-' | ' ')).to_string();
    if t.is_empty() { s.to_string() } else { t }
}

/// 윈도우에서 못 쓰는 문자 제거
pub fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    t.trim().trim_end_matches('.').to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Rename,
    Move,
    Copy,
}

impl OpKind {
    pub fn label(self) -> &'static str {
        match self {
            OpKind::Rename => crate::i18n::tr("이름 변경", "Rename"),
            OpKind::Move => crate::i18n::tr("이동", "Move"),
            OpKind::Copy => crate::i18n::tr("복사", "Copy"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Op {
    pub item: usize,
    pub kind: OpKind,
    pub src: PathBuf,
    pub dest: PathBuf,
    pub size: u64,
    /// 충돌 때문에 이름 뒤에 번호를 붙였으면 그 설명
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// 별점/플래그를 사이드카에 기록할 항목
    pub xmp_writes: Vec<usize>,
    pub ops: Vec<Op>,
    pub errors: Vec<String>,
}

pub struct PlanOptions<'a> {
    pub rule: Option<&'a str>,
    pub favorites: &'a [Option<PathBuf>],
    pub write_xmp: bool,
}

fn key(p: &Path) -> String {
    // 윈도우/맥 기본 파일시스템은 대소문자 구분 안 함
    p.to_string_lossy().to_lowercase()
}

/// 겹치지 않는 대상 경로: 이미 있거나 이번 계획에서 쓴 이름이면 _2, _3… 을 붙인다
pub(crate) fn unique_dest(dir: &Path, stem: &str, ext: &str, src: &Path, taken: &mut HashSet<String>) -> (PathBuf, Option<String>) {
    let file_name = |stem: &str| if ext.is_empty() { stem.to_string() } else { format!("{stem}.{ext}") };
    let mut dest = dir.join(file_name(stem));
    let mut warning = None;
    if key(&dest) != key(src) && (dest.exists() || taken.contains(&key(&dest))) {
        let orig = dest.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut n = 2;
        loop {
            let cand = dir.join(file_name(&format!("{stem}_{n}")));
            if !cand.exists() && !taken.contains(&key(&cand)) {
                dest = cand;
                break;
            }
            n += 1;
        }
        warning = Some(t!("'{orig}' 이(가) 이미 있어 번호를 붙임", "'{orig}' exists, so a number was added"));
    }
    taken.insert(key(&dest));
    (dest, warning)
}

pub fn build_plan(items: &[MediaItem], opt: &PlanOptions) -> Plan {
    let mut plan = Plan::default();
    let mut taken: HashSet<String> = HashSet::new();
    let mut seq = 0usize;

    for (i, it) in items.iter().enumerate() {
        let m = &it.marks;
        if opt.write_xmp && m.xmp_differs(&it.saved_marks) {
            plan.xmp_writes.push(i);
        }
        if !m.has_file_ops() {
            continue;
        }
        let exporting = m.move_to.is_some() || !m.copy_to.is_empty();
        if exporting {
            seq += 1;
        }
        // 내보낼(이동/복사) 때 이름: 직접 지은 이름 > 규칙 > 원래 이름
        let stem = match (&m.new_stem, opt.rule) {
            (Some(s), _) => sanitize(s),
            (None, Some(rule)) if exporting && !rule.trim().is_empty() => render_rule(rule, it, seq),
            _ => it.stem(),
        };
        // 제자리 이름 변경은 직접 지은 이름일 때만(규칙은 내보내는 사본에만 적용)
        let local_stem = m.new_stem.as_deref().map(sanitize).unwrap_or_else(|| it.stem());
        let ext = it.ext();

        let mut push = |kind: OpKind, dir: &Path, stem: &str, plan: &mut Plan| {
            let (dest, warning) = unique_dest(dir, stem, &ext, &it.path, &mut taken);
            plan.ops.push(Op { item: i, kind, src: it.path.clone(), dest, size: it.size, warning });
        };

        for &slot in &m.copy_to {
            match opt.favorites.get(slot).cloned().flatten() {
                Some(dir) => push(OpKind::Copy, &dir, &stem, &mut plan),
                None => plan.errors.push(t!("{}: 즐겨찾기 {}번 폴더가 비어 있음", "{}: favorite folder {} is empty", it.file_name(), slot + 1)),
            }
        }
        match m.move_to {
            Some(slot) => match opt.favorites.get(slot).cloned().flatten() {
                Some(dir) => push(OpKind::Move, &dir, &stem, &mut plan),
                None => plan.errors.push(t!("{}: 즐겨찾기 {}번 폴더가 비어 있음", "{}: favorite folder {} is empty", it.file_name(), slot + 1)),
            },
            None if local_stem != it.stem() => {
                let dir = it.path.parent().unwrap_or(Path::new(".")).to_path_buf();
                push(OpKind::Rename, &dir, &local_stem, &mut plan)
            }
            None => {}
        }
    }
    plan
}

#[derive(Default)]
pub struct Progress {
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub current: String,
    pub log: Vec<String>,
    pub failures: usize,
    pub finished: bool,
    /// (항목 번호, 새 경로) — 이동/이름 변경된 항목
    pub moved: Vec<(usize, PathBuf)>,
    /// (항목 번호, 사본 경로) — 복사된 항목
    pub copied: Vec<(usize, PathBuf)>,
    /// 성공적으로 끝난 항목(표시 초기화용)
    pub ok_items: HashSet<usize>,
    pub xmp_ok: Vec<usize>,
}

pub fn execute(plan: Plan, items: Vec<MediaItem>, verify: bool, prog: Arc<Mutex<Progress>>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        {
            let mut p = prog.lock().unwrap();
            p.total_bytes = plan.ops.iter().filter(|o| o.kind == OpKind::Copy || o.kind == OpKind::Move).map(|o| o.size).sum();
        }
        let log = |s: String| {
            prog.lock().unwrap().log.push(s);
            ctx.request_repaint();
        };

        // 1) XMP 사이드카 기록(원본 옆에)
        for &i in &plan.xmp_writes {
            let it = &items[i];
            match crate::xmp::write(&it.path, &it.marks) {
                Ok(()) => prog.lock().unwrap().xmp_ok.push(i),
                Err(e) => {
                    prog.lock().unwrap().failures += 1;
                    log(t!("[실패] XMP 기록 실패 {}: {e}", "[Failed] XMP write {}: {e}", it.file_name()));
                }
            }
        }

        // 2) 복사 먼저, 그 다음 이동/이름 변경(원본이 사라지기 전에 복사 끝내기)
        let mut failed_items: HashSet<usize> = HashSet::new();
        let mut ops = plan.ops.clone();
        ops.sort_by_key(|o| match o.kind {
            OpKind::Copy => 0,
            _ => 1,
        });
        for op in ops {
            if op.kind != OpKind::Copy && failed_items.contains(&op.item) {
                log(t!("[건너뜀] {} 건너뜀(앞선 복사 실패로 원본 유지)", "[Skipped] {} (an earlier copy failed, original kept)", op.src.display()));
                continue;
            }
            prog.lock().unwrap().current = format!("{} {}", op.kind.label(), op.src.file_name().unwrap_or_default().to_string_lossy());
            ctx.request_repaint();
            let res = match op.kind {
                OpKind::Copy => copy_verified(&op.src, &op.dest, verify, &prog, &ctx),
                OpKind::Move | OpKind::Rename => move_file(&op.src, &op.dest, verify, &prog, &ctx),
            };
            match res {
                Ok(()) => {
                    // 사이드카도 같이 따라간다
                    let sc = crate::xmp::sidecar_path(&op.src);
                    if sc.is_file() {
                        let dsc = crate::xmp::sidecar_path(&op.dest);
                        let r = if op.kind == OpKind::Copy { std::fs::copy(&sc, &dsc).map(|_| ()) } else { std::fs::rename(&sc, &dsc).or_else(|_| std::fs::copy(&sc, &dsc).and_then(|_| std::fs::remove_file(&sc))) };
                        if let Err(e) = r {
                            log(t!("[경고] 사이드카 처리 실패 {}: {e}", "[Warning] sidecar failed {}: {e}", sc.display()));
                        }
                    }
                    let mut p = prog.lock().unwrap();
                    if op.kind != OpKind::Copy {
                        p.moved.push((op.item, op.dest.clone()));
                    } else {
                        p.copied.push((op.item, op.dest.clone()));
                    }
                    p.ok_items.insert(op.item);
                    p.log.push(t!("[완료] {} → {}", "[Done] {} → {}", op.kind.label(), op.dest.display()));
                }
                Err(e) => {
                    failed_items.insert(op.item);
                    let mut p = prog.lock().unwrap();
                    p.failures += 1;
                    p.log.push(t!("[실패] {} {}: {e}", "[Failed] {} {}: {e}", op.kind.label(), op.src.display()));
                }
            }
            ctx.request_repaint();
        }
        // 실패한 항목은 표시를 남겨 다시 시도할 수 있게
        {
            let mut p = prog.lock().unwrap();
            for f in failed_items {
                p.ok_items.remove(&f);
            }
            p.finished = true;
            p.current.clear();
        }
        ctx.request_repaint();
    });
}

/// FNV-1a 64 (외부 의존성 없이 빠른 검증용 해시)
#[derive(Clone, Copy)]
pub(crate) struct Fnv(pub u64);
impl Fnv {
    pub fn new() -> Self {
        Fnv(0xcbf29ce484222325)
    }
    pub fn update(&mut self, b: &[u8]) {
        let mut h = self.0;
        for &x in b {
            h ^= x as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        self.0 = h;
    }
}

pub(crate) fn hash_file(p: &Path) -> std::io::Result<u64> {
    let mut f = std::fs::File::open(p)?;
    let mut buf = vec![0u8; 4 << 20];
    let mut h = Fnv::new();
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.0)
}

fn copy_verified(src: &Path, dest: &Path, verify: bool, prog: &Arc<Mutex<Progress>>, ctx: &eframe::egui::Context) -> Result<(), String> {
    if dest.exists() {
        return Err(crate::i18n::tr("대상 파일이 이미 있음", "Target file already exists").into());
    }
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    // 중간에 끊겨도 반쪽 파일이 남지 않게 임시 이름으로 받고 마지막에 바꾼다
    let tmp = dest.with_extension(format!("{}.sc-part", dest.extension().unwrap_or_default().to_string_lossy()));
    let r = (|| -> Result<(), String> {
        let mut fi = std::fs::File::open(src).map_err(|e| e.to_string())?;
        let mut fo = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 4 << 20];
        let mut h = Fnv::new();
        let mut last = std::time::Instant::now();
        loop {
            let n = fi.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            if verify {
                h.update(&buf[..n]);
            }
            fo.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            prog.lock().unwrap().done_bytes += n as u64;
            if last.elapsed().as_millis() > 100 {
                ctx.request_repaint();
                last = std::time::Instant::now();
            }
        }
        fo.sync_all().map_err(|e| e.to_string())?;
        drop(fo);
        let (ls, ld) = (std::fs::metadata(src).map_err(|e| e.to_string())?.len(), std::fs::metadata(&tmp).map_err(|e| e.to_string())?.len());
        if ls != ld {
            return Err(t!("크기 불일치 {ls} ≠ {ld}", "Size mismatch {ls} ≠ {ld}"));
        }
        if verify && hash_file(&tmp).map_err(|e| e.to_string())? != h.0 {
            return Err(crate::i18n::tr("검증 실패: 복사본 내용이 원본과 다름", "Verification failed: the copy differs from the original").into());
        }
        if let Ok(t) = std::fs::metadata(src).and_then(|m| m.modified()) {
            let _ = std::fs::File::options().write(true).open(&tmp).and_then(|f| f.set_modified(t));
        }
        std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

fn move_file(src: &Path, dest: &Path, verify: bool, prog: &Arc<Mutex<Progress>>, ctx: &eframe::egui::Context) -> Result<(), String> {
    if dest.exists() && dest.to_string_lossy().to_lowercase() != src.to_string_lossy().to_lowercase() {
        return Err(crate::i18n::tr("대상 파일이 이미 있음", "Target file already exists").into());
    }
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    match std::fs::rename(src, dest) {
        Ok(()) => {
            prog.lock().unwrap().done_bytes += size;
            Ok(())
        }
        Err(_) => {
            // 다른 드라이브: 복사 + 검증 후 원본 삭제
            copy_verified(src, dest, verify, prog, ctx)?;
            std::fs::remove_file(src).map_err(|e| t!("복사는 됐지만 원본 삭제 실패: {e}", "Copied, but deleting the original failed: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Kind, Marks};

    fn item(p: &str) -> MediaItem {
        MediaItem {
            path: PathBuf::from(p),
            kind: Kind::Video,
            size: 10,
            captured: chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap().and_hms_opt(14, 30, 5).unwrap(),
            captured_from_exif: true,
            meta: crate::meta::Meta { make: "Panasonic".into(), model: "DC-S5M2X".into(), fps: 59.94, ..Default::default() },
            marks: Marks::default(),
            saved_marks: Marks::default(),
        }
    }

    #[test]
    fn rule() {
        let mut it = item("/a/여행/P100.MP4");
        it.marks.rating = 4;
        assert_eq!(render_rule("{촬영일}_{폴더명}_{별점}_{번호}", &it, 7), "20261128_여행_4_007");
        assert_eq!(render_rule("{원본이름}-{번호:2}", &it, 3), "P100-03");
        assert_eq!(render_rule("{년}-{월}-{일}_{시}{분}_{카메라}_{fps}", &it, 1), "2026-11-28_1430_DC-S5M2X_59.94p");
        assert_eq!(render_rule("{year}{month}{day}_{camera}_{lens}_{iso}", &it, 1), "20261128_DC-S5M2X");
        assert_eq!(render_rule("{렌즈}_{원본이름}", &it, 1), "P100");
    }

    #[test]
    fn plan_conflicts() {
        let favs = vec![Some(PathBuf::from("/nonexistent_out")), None];
        let mut a = item("/x/A.MP4");
        a.marks.copy_to = vec![0];
        let mut b = item("/y/A.MP4");
        b.marks.copy_to = vec![0];
        let mut c = item("/y/C.MP4");
        c.marks.move_to = Some(1);
        let plan = build_plan(&[a, b, c], &PlanOptions { rule: None, favorites: &favs, write_xmp: true });
        assert_eq!(plan.ops.len(), 2);
        assert!(plan.ops[1].warning.is_some());
        assert!(plan.ops[1].dest.ends_with("A_2.MP4"));
        assert_eq!(plan.errors.len(), 1);
    }

    #[test]
    fn rule_only_renames_exported_copy() {
        let favs = vec![Some(PathBuf::from("/nonexistent_out"))];
        let mut a = item("/x/여행/A.MP4");
        a.marks.copy_to = vec![0];
        let plan = build_plan(&[a], &PlanOptions { rule: Some("{폴더명}_{번호}"), favorites: &favs, write_xmp: false });
        assert_eq!(plan.ops.len(), 1);
        assert_eq!(plan.ops[0].kind, OpKind::Copy);
        assert!(plan.ops[0].dest.ends_with("여행_001.MP4"));
    }

    #[test]
    fn copy_and_move_real_files() {
        let base = std::env::temp_dir().join(format!("sc_apply_{}", std::process::id()));
        let (src, out) = (base.join("src"), base.join("out"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("A.MP4"), vec![7u8; 100_000]).unwrap();
        let mut a = item(src.join("A.MP4").to_str().unwrap());
        a.size = 100_000;
        a.marks.copy_to = vec![0];
        a.marks.new_stem = Some("새이름".into());
        a.marks.rating = 5;
        let favs = vec![Some(out.clone())];
        let items = vec![a];
        let plan = build_plan(&items, &PlanOptions { rule: None, favorites: &favs, write_xmp: true });
        assert_eq!(plan.ops.len(), 2); // 복사 + 제자리 이름 변경
        let prog = Arc::new(Mutex::new(Progress::default()));
        execute(plan, items, true, prog.clone(), eframe::egui::Context::default());
        for _ in 0..200 {
            if prog.lock().unwrap().finished {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let p = prog.lock().unwrap();
        assert!(p.finished && p.failures == 0, "{:?}", p.log);
        assert!(out.join("새이름.MP4").is_file());
        assert!(out.join("새이름.xmp").is_file());
        assert!(src.join("새이름.MP4").is_file());
        assert!(!src.join("A.MP4").exists());
        std::fs::remove_dir_all(&base).ok();
    }
}
