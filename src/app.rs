//! 화면과 단축키.
//!
//! 배치: 왼쪽 파일 목록(위쪽 '폴더' 메뉴에 폴더·즐겨찾기) / 가운데 큰 미리보기 + 타임라인 /
//! 아래 썸네일 줄 / 오른쪽 파일 정보 + 이름 바꾸기.

use crate::apply::{self, Plan, PlanOptions, Progress};
use crate::config::{Config, Store};
use crate::loader::{Done, Job, Loader};
use crate::model::{human_size, Flag, Marks, MediaItem};
use crate::video::{self, VideoInfo};
use eframe::egui::{self, Color32, Key, Modifiers, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use crate::i18n::tr;

// WSNS 색 (다크)
// 색은 다크·라이트에 따라 바뀐다(theme.rs)
fn accent() -> Color32 { crate::theme::brand() }
fn star_c() -> Color32 { crate::theme::star() }
fn pick_c() -> Color32 { crate::theme::green() }
fn reject_c() -> Color32 { crate::theme::red() }
fn move_c() -> Color32 { crate::theme::orange() }
fn copy_c() -> Color32 { crate::theme::sky() }
fn range_in() -> Color32 { crate::theme::brand() }
const RANGE_FILL: Color32 = Color32::from_rgba_premultiplied(40, 32, 80, 90);
fn marker_c() -> Color32 { Color32::from_rgb(60, 196, 140) }

#[derive(Default)]
struct Filters {
    hide_photos: bool,
    hide_videos: bool,
    min_rating: u8,
    hide_rejected: bool,
    picks_only: bool,
    label: Option<crate::model::Label>,
    camera: Option<String>,
    scene: Option<usize>,
    keyword: Option<String>,
}

/// 영상 재생 위치/요청 상태
#[derive(Default)]
struct VideoState {
    path: PathBuf,
    pos: f64,
    /// JKL 셔틀 속도(초/초). 0 이면 정지.
    shuttle: f64,
    seq: u64,
    shown_seq: u64,
    /// 마지막으로 보낸 요청 (시각, 키프레임 여부)
    last_req: Option<(f64, u32)>,
    tex: Option<TextureHandle>,
    tex_exact: bool,
    /// B 프레임을 건너뛴 빠른 재생 프레임
    tex_fast: bool,
    tex_t: f64,
    dragging: bool,
    err: Option<String>,
    /// I 로 찍어 둔 시작점(O 를 누르면 구간이 된다)
    mark_in: Option<f64>,
}

/// 실행 중인 내보내기(복사·이동)
struct ExportRun {
    prog: Arc<Mutex<Progress>>,
    xml_idxs: Vec<usize>,
    out: PathBuf,
    opts: crate::export::Opts,
}

enum ApplyStage {
    Closed,
    Review(Plan),
    Running(Arc<Mutex<Progress>>),
}

pub struct App {
    store: Store,
    cfg: Config,
    loader: Loader,
    ffmpeg_ok: bool,

    folder: Option<PathBuf>,
    items: Vec<MediaItem>,
    view: Vec<usize>,
    cur: usize, // view 안의 위치
    selected: BTreeSet<usize>, // 항목 번호(items 기준). 비어 있으면 현재 항목만.
    anchor: Option<usize>,
    filters: Filters,

    thumbs: HashMap<PathBuf, TextureHandle>,
    thumb_req: HashSet<PathBuf>,
    previews: HashMap<PathBuf, (u32, TextureHandle)>,
    preview_order: VecDeque<PathBuf>,
    preview_req: HashSet<PathBuf>,
    preview_err: HashMap<PathBuf, String>,
    probes: HashMap<PathBuf, Result<VideoInfo, String>>,
    /// 항목별 장면 번호(촬영 간격으로 나눔)
    scenes: Vec<usize>,
    /// 키워드 입력칸
    kw_buf: String,
    show_rough: bool,
    import: crate::import::ImportUi,
    probe_req: HashSet<PathBuf>,
    vs: VideoState,
    player: crate::audio::Player,
    /// 드래그용 키프레임 미리 읽기(지금 영상)
    scrub: Option<crate::scrub::Scrub>,
    scrub_shown: Option<f64>,
    waves: HashMap<PathBuf, Result<crate::audio::Peaks, String>>,
    wave_req: HashSet<PathBuf>,
    /// 모니터링 LUT·보정
    luts: crate::grade::Library,
    grader: crate::grade::Renderer,
    grade_active: bool,
    grade_dirty: bool,
    grade_err: Option<String>,
    show_grade: bool,
    show_export: bool,
    export_run: Option<ExportRun>,
    export_msg: Option<(bool, String)>,
    export_last: Option<PathBuf>,
    export_open: Option<PathBuf>,
    show_options: bool,
    show_welcome: bool,
    logo: Option<TextureHandle>,

    undo: Vec<Vec<(usize, Marks)>>,
    pending: HashMap<String, Marks>,
    pending_dirty: Option<Instant>,

    rename_buf: String,
    rename_for: Option<usize>,
    focus_rename: bool,

    tree_open: HashSet<PathBuf>,
    tree_cache: HashMap<PathBuf, Vec<PathBuf>>,

    apply: ApplyStage,
    show_help: bool,
    status: String,
    scroll_strip: bool,
    scroll_list: bool,
    /// 뒤에서 읽고 있는 폴더 (폴더, 진행, 시작 시각)
    scan_job: Option<(PathBuf, Arc<crate::scan::ScanProgress>, Instant)>,
    ctx: egui::Context,
    last_frame: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        let store = Store::new();
        let cfg = store.load_config();
        crate::theme::apply(&cc.egui_ctx, &cfg.theme);
        crate::i18n::set_english(match cfg.lang.as_str() {
            "en" => true,
            "ko" => false,
            _ => crate::i18n::system_default() == "en",
        });
        let logo = image::load_from_memory(include_bytes!("../assets/icon-64.png")).ok().map(|img| {
            let img = img.to_rgba8();
            cc.egui_ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()), egui::TextureOptions::LINEAR)
        });
        let loader = Loader::new(cc.egui_ctx.clone(), store.cache_dir());
        let pending = store.load_pending();
        let luts = crate::grade::Library::new(store.lut_dir());
        let mut app = Self {
            ffmpeg_ok: video::available(),
            store,
            loader,
            folder: None,
            items: vec![],
            view: vec![],
            cur: 0,
            selected: BTreeSet::new(),
            anchor: None,
            filters: Filters::default(),
            thumbs: HashMap::new(),
            thumb_req: HashSet::new(),
            previews: HashMap::new(),
            preview_order: VecDeque::new(),
            preview_req: HashSet::new(),
            preview_err: HashMap::new(),
            probes: HashMap::new(),
            scenes: vec![],
            kw_buf: String::new(),
            show_rough: false,
            import: Default::default(),
            probe_req: HashSet::new(),
            vs: VideoState::default(),
            player: crate::audio::Player::new(),
            scrub: None,
            scrub_shown: None,
            waves: HashMap::new(),
            wave_req: HashSet::new(),
            luts,
            grader: Default::default(),
            grade_active: false,
            grade_dirty: true,
            grade_err: None,
            show_grade: false,
            show_export: false,
            export_run: None,
            export_msg: None,
            export_last: None,
            export_open: None,
            show_options: false,
            show_welcome: false,
            logo,
            undo: vec![],
            pending,
            pending_dirty: None,
            rename_buf: String::new(),
            rename_for: None,
            focus_rename: false,
            tree_open: HashSet::new(),
            tree_cache: HashMap::new(),
            apply: ApplyStage::Closed,
            show_help: false,
            status: String::new(),
            scroll_strip: true,
            scroll_list: true,
            scan_job: None,
            ctx: cc.egui_ctx.clone(),
            last_frame: Instant::now(),
            cfg,
        };
        app.show_welcome = !app.cfg.seen_welcome;
        if !app.ffmpeg_ok {
            app.status = tr("ffmpeg 를 찾지 못했어요(개발용 빌드). 영상 미리보기를 쓰려면 ffmpeg.exe·ffprobe.exe 를 프로그램 옆에 두세요.", "ffmpeg not found (dev build). Put ffmpeg.exe and ffprobe.exe next to the program to preview videos.").into();
        }
        // 명령줄 인자로 폴더를 받으면 그걸, 아니면 마지막 폴더
        let arg = std::env::args().nth(1).map(PathBuf::from).filter(|p| p.is_dir());
        if let Some(f) = arg.or_else(|| app.cfg.last_folder.clone().filter(|p| p.is_dir())) {
            app.open_folder(f);
        }
        app
    }

    // ───────────────────────── 폴더/목록 ─────────────────────────

    /// 폴더 열기: 목록은 뒤에서 읽고(진행 바 표시), 다 읽으면 `finish_open` 이 화면에 올린다.
    fn open_folder(&mut self, dir: PathBuf) {
        if let Some((_, p, _)) = &self.scan_job {
            p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.flush_pending();
        self.loader.clear_back();
        self.thumb_req.clear();
        let prog = Arc::new(crate::scan::ScanProgress::default());
        crate::scan::scan_bg(dir.clone(), self.cfg.recursive, prog.clone(), self.ctx.clone());
        self.scan_job = Some((dir, prog, Instant::now()));
    }

    /// 뒤에서 읽던 폴더가 끝났으면 화면에 올린다
    fn poll_scan(&mut self) {
        let done = self.scan_job.as_ref().is_some_and(|(_, p, _)| p.phase.load(std::sync::atomic::Ordering::Relaxed) == 2);
        if !done {
            return;
        }
        let (dir, prog, _) = self.scan_job.take().unwrap();
        let cancelled = prog.cancel.load(std::sync::atomic::Ordering::Relaxed);
        let found = prog.found.load(std::sync::atomic::Ordering::Relaxed);
        let items = prog.result.lock().unwrap().take().unwrap_or_default();
        self.finish_open(dir, items);
        if cancelled {
            self.status = t!("불러오기를 멈췄어요: {}개 중 {}개만 읽음", "Loading stopped: {} of {} files read", found, self.items.len());
        }
    }

    fn finish_open(&mut self, dir: PathBuf, items: Vec<MediaItem>) {
        self.items = items;
        for it in &mut self.items {
            if let Some(m) = self.pending.get(&it.path.to_string_lossy().to_string()) {
                it.marks = m.clone();
            }
        }
        self.compute_scenes();
        self.filters.scene = None;
        self.filters.camera = None;
        self.filters.keyword = None;
        self.status = t!("{}개 파일", "{} files", self.items.len());
        self.cfg.last_folder = Some(dir.clone());
        self.store.save_config(&self.cfg);
        // 트리에서 현재 폴더까지 펼치기
        let mut p = dir.parent();
        while let Some(pp) = p {
            self.tree_open.insert(pp.to_path_buf());
            p = pp.parent();
        }
        self.folder = Some(dir);
        self.undo.clear();
        self.selected.clear();
        self.anchor = None;
        self.cur = 0;
        self.rebuild_view();
        self.on_current_changed();
    }

    fn rebuild_view(&mut self) {
        let keep = self.cur_item();
        let f = &self.filters;
        self.view = (0..self.items.len())
            .filter(|&i| {
                let it = &self.items[i];
                let m = &it.marks;
                !(f.hide_photos && !it.kind.is_video())
                    && !(f.hide_videos && it.kind.is_video())
                    && m.rating >= f.min_rating
                    && !(f.hide_rejected && m.flag == Flag::Reject)
                    && !(f.picks_only && m.flag != Flag::Pick)
                    && f.label.is_none_or(|l| m.label == Some(l))
                    && f.camera.as_ref().is_none_or(|c| &it.meta.model == c)
                    && f.scene.is_none_or(|s| self.scenes.get(i) == Some(&s))
                    && f.keyword.as_ref().is_none_or(|k| m.keywords.contains(k))
            })
            .collect();
        self.cur = keep.and_then(|k| self.view.iter().position(|&v| v == k)).unwrap_or(0).min(self.view.len().saturating_sub(1));
    }

    fn cur_item(&self) -> Option<usize> {
        self.view.get(self.cur).copied()
    }

    /// 단축키/버튼이 적용될 대상: 여러 개 선택돼 있으면 그것들, 아니면 현재 항목
    fn targets(&self) -> Vec<usize> {
        if self.selected.len() > 1 {
            self.selected.iter().copied().collect()
        } else {
            self.cur_item().into_iter().collect()
        }
    }

    fn go(&mut self, pos: usize) {
        if self.view.is_empty() {
            return;
        }
        let pos = pos.min(self.view.len() - 1);
        if pos != self.cur {
            self.cur = pos;
            self.on_current_changed();
        }
    }

    fn on_current_changed(&mut self) {
        self.scroll_strip = true;
        self.scroll_list = true;
        self.rename_for = None;
        self.vs = VideoState::default();
        self.player.stop();
        self.scrub = None;
        self.scrub_shown = None;
        let Some(i) = self.cur_item() else { return };
        let it = &self.items[i];
        if it.kind.is_video() {
            let path = it.path.clone();
            self.vs.path = path.clone();
            self.ensure_probe(path.clone(), true);
            if video::BUILTIN && !self.waves.contains_key(&path) && self.wave_req.insert(path.clone()) {
                self.loader.back(Job::Waveform { path }, true);
            }
        }
        // 이웃 사진 미리 읽기(앞뒤 2장)
        for d in [1isize, -1, 2] {
            let p = self.cur as isize + d;
            if p >= 0 && (p as usize) < self.view.len() {
                let idx = self.view[p as usize];
                let it = &self.items[idx];
                if !it.kind.is_video() && !self.previews.contains_key(&it.path) && self.preview_req.insert(it.path.clone()) {
                    self.loader.back(Job::Preview { path: it.path.clone(), kind: it.kind, max_side: 2560 }, true);
                }
            }
        }
    }

    fn ensure_probe(&mut self, path: PathBuf, urgent: bool) {
        if self.ffmpeg_ok && !self.probes.contains_key(&path) && self.probe_req.insert(path.clone()) {
            self.loader.back(Job::Probe { path }, urgent);
        }
    }

    // ───────────────────────── 표시 변경 ─────────────────────────

    fn edit_marks(&mut self, idxs: &[usize], f: impl Fn(&mut Marks)) {
        let mut snap = Vec::new();
        for &i in idxs {
            let before = self.items[i].marks.clone();
            let mut after = before.clone();
            f(&mut after);
            if after != before {
                snap.push((i, before));
                self.items[i].marks = after;
                self.sync_pending(i);
            }
        }
        if !snap.is_empty() {
            self.undo.push(snap);
            if self.undo.len() > 500 {
                self.undo.remove(0);
            }
        }
    }

    fn sync_pending(&mut self, i: usize) {
        let it = &self.items[i];
        let k = it.path.to_string_lossy().to_string();
        if it.dirty() {
            self.pending.insert(k, it.marks.clone());
        } else {
            self.pending.remove(&k);
        }
        self.pending_dirty.get_or_insert_with(Instant::now);
    }

    fn flush_pending(&mut self) {
        if self.pending_dirty.take().is_some() {
            self.store.save_pending(&self.pending);
        }
    }

    fn do_undo(&mut self) {
        if let Some(snap) = self.undo.pop() {
            let n = snap.len();
            for (i, m) in snap {
                if i < self.items.len() {
                    self.items[i].marks = m;
                    self.sync_pending(i);
                }
            }
            self.status = t!("되돌림 ({n}개)", "Undone ({n})");
            self.rename_for = None;
        }
    }

    fn after_mark(&mut self) {
        if self.cfg.auto_advance && self.selected.len() <= 1 {
            self.go(self.cur + 1);
        }
        // 필터에 걸려 사라질 수 있으니 다시 계산
        let before = self.view.len();
        self.rebuild_view();
        if self.view.len() != before {
            self.on_current_changed();
        }
    }

    // ───────────────────────── 로더 결과 ─────────────────────────

    fn pump(&mut self, ctx: &egui::Context) {
        let done: Vec<Done> = self.loader.poll().collect();
        for d in done {
            match d {
                Done::Thumb { path, img } => {
                    if let Ok(img) = img {
                        let tex = ctx.load_texture(format!("t:{}", path.display()), color_image(&img), egui::TextureOptions::LINEAR);
                        self.thumbs.insert(path, tex);
                    }
                }
                Done::Preview { path, max_side, img } => {
                    self.preview_req.remove(&path);
                    match img {
                        Ok(img) => {
                            let tex = ctx.load_texture(format!("p:{}", path.display()), color_image(&img), egui::TextureOptions::LINEAR);
                            self.previews.insert(path.clone(), (max_side, tex));
                            self.preview_order.retain(|p| p != &path);
                            self.preview_order.push_back(path);
                            while self.preview_order.len() > 8 {
                                if let Some(old) = self.preview_order.pop_front() {
                                    self.previews.remove(&old);
                                }
                            }
                        }
                        Err(e) => {
                            self.preview_err.insert(path, e);
                        }
                    }
                }
                Done::Waveform { path, peaks } => {
                    self.wave_req.remove(&path);
                    self.waves.insert(path, peaks);
                }
                Done::Probe { path, info } => {
                    self.probe_req.remove(&path);
                    self.probes.insert(path, info);
                }
                Done::Frame { path, t, flags, seq, img } => {
                    if path != self.vs.path || seq < self.vs.shown_seq {
                        continue; // 늦게 도착한 옛 요청
                    }
                    match img {
                        Ok(img) => {
                            self.vs.shown_seq = seq;
                            let ci = color_image(&img);
                            match &mut self.vs.tex {
                                Some(t) => t.set(ci, egui::TextureOptions::LINEAR),
                                None => self.vs.tex = Some(ctx.load_texture("frame", ci, egui::TextureOptions::LINEAR)),
                            }
                            self.vs.tex_exact = flags == 0;
                            self.vs.tex_fast = flags & video::NONREF != 0;
                            self.vs.tex_t = t;
                            self.vs.err = None;
                        }
                        Err(e) => self.vs.err = Some(e),
                    }
                }
            }
        }
    }

    /// 드래그·빠른 셔틀 중: 미리 읽은 키프레임이 있으면 그걸 띄운다
    fn show_scrub_frame(&mut self, ctx: &egui::Context) -> bool {
        let Some(sc) = &self.scrub else { return false };
        let Some((ft, jpg)) = sc.get(self.vs.pos) else { return false };
        if self.scrub_shown != Some(ft) || self.vs.tex_exact {
            let Some((w, h, rgb)) = crate::scrub::decode(&jpg) else { return false };
            let ci = egui::ColorImage::from_rgb([w, h], &rgb);
            match &mut self.vs.tex {
                Some(t) => t.set(ci, egui::TextureOptions::LINEAR),
                None => self.vs.tex = Some(ctx.load_texture("frame", ci, egui::TextureOptions::LINEAR)),
            }
            self.vs.tex_exact = false;
            self.vs.tex_fast = false;
            self.vs.tex_t = ft;
            self.scrub_shown = Some(ft);
            // 늦게 오는 이전 요청이 덮어쓰지 않게
            self.vs.seq += 1;
            self.vs.shown_seq = self.vs.seq;
            self.vs.last_req = None;
        }
        true
    }

    fn request_frame(&mut self, flags: u32, max_w: u32) {
        let Some(Ok(info)) = self.probes.get(&self.vs.path) else { return };
        let t = self.vs.pos.clamp(0.0, (info.duration - info.frame_dur()).max(0.0));
        if self.vs.last_req == Some((t, flags)) {
            return;
        }
        self.vs.last_req = Some((t, flags));
        let (w, h) = video::out_size(info, max_w);
        self.vs.seq += 1;
        self.loader.front(Job::Frame { path: self.vs.path.clone(), t, flags, w, h, seq: self.vs.seq });
    }

    // ───────────────────────── 단축키 ─────────────────────────

    fn keys(&mut self, ctx: &egui::Context) {
        if !matches!(self.apply, ApplyStage::Closed) {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                if let ApplyStage::Review(_) = self.apply {
                    self.apply = ApplyStage::Closed;
                }
            }
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            return; // 이름 입력 중에는 단축키 끔
        }
        let (events, mods) = ctx.input(|i| (i.events.clone(), i.modifiers));
        for ev in events {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = ev else { continue };
            let digit = digit_of(key);
            let t = self.targets();
            match key {
                Key::ArrowRight | Key::ArrowDown => {
                    self.selected.clear();
                    self.go(self.cur + 1)
                }
                Key::ArrowLeft | Key::ArrowUp => {
                    self.selected.clear();
                    self.go(self.cur.saturating_sub(1))
                }
                // 왼손: A 이전 · D 다음 (Shift: 선택 넓히기)
                Key::A | Key::D if !modifiers.command && !modifiers.alt => {
                    let next = if key == Key::D { (self.cur + 1).min(self.view.len().saturating_sub(1)) } else { self.cur.saturating_sub(1) };
                    if modifiers.shift {
                        if let Some(c) = self.cur_item() {
                            self.selected.insert(c);
                        }
                        if let Some(&n) = self.view.get(next) {
                            self.selected.insert(n);
                        }
                    } else {
                        self.selected.clear();
                    }
                    self.go(next);
                }
                Key::F1 => self.show_help = !self.show_help,
                Key::Home => self.go(0),
                Key::End => self.go(usize::MAX),
                Key::Z if modifiers.command => self.do_undo(),
                Key::A if modifiers.command => self.selected = self.view.iter().copied().collect(),
                Key::Enter if modifiers.command => self.open_apply(),
                Key::E if modifiers.command => {
                    self.show_export = !self.show_export;
                    self.export_msg = None;
                }
                Key::F2 => self.focus_rename = true,
                Key::Escape => self.selected.clear(),
                Key::X | Key::S if modifiers.is_none() => {
                    let all_rej = t.iter().all(|&i| self.items[i].marks.flag == Flag::Reject);
                    self.edit_marks(&t, |m| m.flag = if all_rej { Flag::None } else { Flag::Reject });
                    self.after_mark();
                }
                Key::P | Key::W if modifiers.is_none() => {
                    let all_pick = t.iter().all(|&i| self.items[i].marks.flag == Flag::Pick);
                    self.edit_marks(&t, |m| m.flag = if all_pick { Flag::None } else { Flag::Pick });
                    self.after_mark();
                }
                Key::U | Key::V if modifiers.is_none() => {
                    self.edit_marks(&t, |m| m.flag = Flag::None);
                    self.after_mark();
                }
                _ if digit.is_some() => {
                    let d = digit.unwrap();
                    if modifiers.alt && modifiers.ctrl {
                        if d == 0 {
                            self.edit_marks(&t, |m| m.copy_to.clear());
                        } else {
                            self.toggle_copy(&t, d - 1);
                        }
                    } else if modifiers.alt {
                        if d == 0 {
                            self.edit_marks(&t, |m| m.move_to = None);
                        } else {
                            self.toggle_move(&t, d - 1);
                        }
                    } else if modifiers.is_none() && d <= 5 {
                        self.edit_marks(&t, |m| m.rating = d as u8);
                        self.after_mark();
                    } else if modifiers.is_none() {
                        let l = crate::model::Label::ALL[d - 6];
                        self.toggle_label(&t, l);
                    }
                }
                Key::Backtick if modifiers.is_none() => {
                    self.edit_marks(&t, |m| m.rating = 0);
                    self.after_mark();
                }
                Key::G if modifiers.is_none() => {
                    // 라벨 차례로: 없음 → 빨강 → 노랑 → 초록 → 파랑 → 보라 → 없음
                    let cur = self.cur_item().and_then(|i| self.items[i].marks.label);
                    let all = crate::model::Label::ALL;
                    let next = match cur {
                        None => Some(all[0]),
                        Some(l) => all.iter().position(|&x| x == l).and_then(|k| all.get(k + 1).copied()),
                    };
                    self.edit_marks(&t, |m| m.label = next);
                    self.status = t!("라벨: {}", "Label: {}", next.map(|l| l.name()).unwrap_or(tr("없음", "none")));
                }
                // 영상
                Key::F if modifiers.is_none() => self.vs.shuttle = if self.vs.shuttle == 0.0 { 1.0 } else { 0.0 },
                Key::Q if modifiers.is_none() => self.mark_in(),
                Key::E if modifiers.is_none() => self.mark_out(),
                Key::R if modifiers.is_none() => self.add_marker(),
                Key::Z if !modifiers.command => self.step_frame(-1.0, modifiers.shift),
                Key::C if !modifiers.command => self.step_frame(1.0, modifiers.shift),
                Key::J => self.shuttle(-1.0),
                Key::K => self.vs.shuttle = 0.0,
                Key::L => self.shuttle(1.0),
                Key::Space => self.vs.shuttle = if self.vs.shuttle == 0.0 { 1.0 } else { 0.0 },
                Key::T if modifiers.is_none() => self.toggle_grade(0),
                Key::Y if modifiers.is_none() => self.toggle_grade(1),
                Key::B if modifiers.is_none() => self.toggle_grade(2),
                Key::M if modifiers.shift_only() => {
                    let m = !self.player.muted();
                    self.player.set_muted(m);
                    self.status = if m { tr("음소거 (Shift+M)", "Muted (Shift+M)").into() } else { tr("소리 켬", "Sound on").into() };
                }
                Key::I if modifiers.is_none() => self.mark_in(),
                Key::O if modifiers.is_none() => self.mark_out(),
                Key::M if modifiers.is_none() => self.add_marker(),
                Key::X if modifiers.command && modifiers.shift => self.clear_ranges(),
                Key::Comma | Key::Period => self.step_frame(if key == Key::Comma { -1.0 } else { 1.0 }, mods.shift),
                _ => {}
            }
        }
    }

    // ───────────────────────── 인/아웃 구간 · 마커 ─────────────────────────

    fn cur_video(&self) -> Option<usize> {
        self.cur_item().filter(|&i| self.items[i].kind.is_video())
    }

    fn mark_in(&mut self) {
        if self.cur_video().is_some() {
            self.vs.mark_in = Some(self.vs.pos);
            self.status = t!("시작점 {} — 끝낼 곳에서 E", "In at {}. Press E where it should end", fmt_time(self.vs.pos));
        }
    }

    fn mark_out(&mut self) {
        let Some(i) = self.cur_video() else { return };
        let out = self.vs.pos;
        // I 없이 O 만 누르면 앞 구간 끝(없으면 처음)부터
        let start = self.vs.mark_in.take().unwrap_or_else(|| self.items[i].marks.ranges.iter().map(|r| r.end).filter(|&e| e < out).fold(0.0, f64::max));
        let (a, b) = if start <= out { (start, out) } else { (out, start) };
        if b - a < 0.04 {
            self.status = tr("구간이 너무 짧아요", "Range is too short").into();
            return;
        }
        self.edit_marks(&[i], |m| {
            m.ranges.push(crate::model::Range { start: a, end: b, order: None });
            m.ranges.sort_by(|x, y| x.start.total_cmp(&y.start));
        });
        self.status = t!("구간 추가 {} ~ {} ({:.1}초)", "Range added {} ~ {} ({:.1}s)", fmt_time(a), fmt_time(b), b - a);
    }

    fn add_marker(&mut self) {
        let Some(i) = self.cur_video() else { return };
        let t = self.vs.pos;
        self.edit_marks(&[i], |m| {
            m.markers.push(crate::model::Marker { t, note: String::new() });
            m.markers.sort_by(|x, y| x.t.total_cmp(&y.t));
        });
        self.status = t!("마커 {} — 오른쪽에서 메모를 쓸 수 있어요", "Marker at {}. You can add a note on the right", fmt_time(t));
    }

    fn clear_ranges(&mut self) {
        let Some(i) = self.cur_video() else { return };
        self.vs.mark_in = None;
        self.edit_marks(&[i], |m| m.ranges.clear());
        self.status = tr("이 클립의 구간을 모두 지웠어요", "Cleared all ranges of this clip").into();
    }

    /// 오른쪽 패널: 구간·마커 목록
    fn ranges_panel(&mut self, ui: &mut egui::Ui, i: usize) {
        let m = self.items[i].marks.clone();
        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(t!("구간 {}개", "{} ranges", m.ranges.len())).strong().color(crate::theme::text()));
            ui.label(egui::RichText::new(tr("Q 시작 · E 끝 · R 마커", "Q in · E out · R marker")).small().color(crate::theme::text2())).on_hover_text(tr("고른 구간은 '내보내기'로 프리미어·다빈치 시퀀스가 돼요.\nCtrl+Shift+X: 이 클립 구간 모두 지우기", "Ranges become a Premiere / DaVinci sequence with 'Export'.\nCtrl+Shift+X: clear all ranges of this clip"));
        });
        if let Some(t) = self.vs.mark_in {
            ui.colored_label(range_in(), t!("시작점 {} (E 를 누르면 구간 완성)", "In at {} (press E to finish)", fmt_time(t)));
        }
        let mut del_r = None;
        for (k, r) in m.ranges.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.link(format!("{}. {} ~ {}", k + 1, fmt_time(r.start), fmt_time(r.end))).on_hover_text(tr("클릭하면 시작점으로 이동", "Click to jump to the in point")).clicked() {
                    self.vs.pos = r.start;
                    self.vs.shuttle = 0.0;
                }
                ui.weak(t!("{:.1}초", "{:.1}s", r.end - r.start));
                if ui.small_button(tr("삭제", "Delete")).clicked() {
                    del_r = Some(k);
                }
            });
        }
        if let Some(k) = del_r {
            self.edit_marks(&[i], |m| {
                m.ranges.remove(k);
            });
        }
        if !m.markers.is_empty() {
            ui.strong(t!("마커 {}개", "{} markers", m.markers.len()));
        }
        let mut del_m = None;
        let mut new_note = None;
        for (k, mk) in m.markers.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.link(fmt_time(mk.t)).clicked() {
                    self.vs.pos = mk.t;
                    self.vs.shuttle = 0.0;
                }
                let mut note = mk.note.clone();
                if ui.add(egui::TextEdit::singleline(&mut note).hint_text(tr("메모", "Note")).desired_width(120.0)).changed() {
                    new_note = Some((k, note));
                }
                if ui.small_button(tr("삭제", "Delete")).clicked() {
                    del_m = Some(k);
                }
            });
        }
        if let Some((k, note)) = new_note {
            // 글자 하나마다 되돌리기 기록을 남기지 않도록 직접 고친다
            self.items[i].marks.markers[k].note = note;
            self.sync_pending(i);
        }
        if let Some(k) = del_m {
            self.edit_marks(&[i], |m| {
                m.markers.remove(k);
            });
        }
        ui.separator();
    }

    // ───────────────────────── XML 내보내기 ─────────────────────────

    /// 지금 목록(화면 순서 = 촬영 시각 순)의 영상들로 클립 목록 만들기. 탈락은 뺀다.
    fn xml_clips(&mut self, paths: &[PathBuf]) -> Vec<crate::xmlexport::Clip> {
        let idxs: Vec<usize> = self
            .view
            .iter()
            .copied()
            .filter(|&i| {
                let it = &self.items[i];
                it.kind.is_video() && it.marks.flag != Flag::Reject && (!it.marks.ranges.is_empty() || (self.cfg.xml_whole && it.marks.flag == Flag::Pick))
            })
            .collect();
        self.clips_for(&idxs, paths)
    }

    /// 이 영상들로 XML 클립 목록(영상 정보를 못 읽으면 빠짐)
    fn clips_for(&mut self, idxs: &[usize], paths: &[PathBuf]) -> Vec<crate::xmlexport::Clip> {
        let mut out = vec![];
        for &i in idxs {
            let it = &self.items[i];
            if !it.kind.is_video() {
                continue;
            }
            let info = match self.probes.get(&it.path) {
                Some(Ok(v)) => v.clone(),
                Some(Err(_)) => continue,
                None => match video::probe(&it.path) {
                    Ok(v) => {
                        self.probes.insert(it.path.clone(), Ok(v.clone()));
                        v
                    }
                    Err(e) => {
                        self.probes.insert(it.path.clone(), Err(e));
                        continue;
                    }
                },
            };
            let it = &self.items[i];
            out.push(crate::xmlexport::Clip {
                path: paths[i].clone(),
                info,
                ranges: it.marks.ranges.clone(),
                markers: it.marks.markers.clone(),
                rating: it.marks.rating,
                label: it.marks.label,
                keywords: it.marks.keywords.clone(),
                tc: it.meta.timecode,
            });
        }
        out
    }

    fn write_xml(&mut self, dest: &Path, paths: &[PathBuf]) -> Result<usize, String> {
        let clips = self.xml_clips(paths);
        let n = crate::xmlexport::count(&clips, self.cfg.xml_whole);
        if n == 0 {
            return Err(tr("내보낼 구간이 없어요. 영상에서 I(시작)·O(끝)로 구간을 고르거나, 채택(P)한 클립을 통째로 넣는 옵션을 켜세요.", "Nothing to export. Mark ranges with I (in) and O (out), or turn on the option to include whole picked (P) clips.").into());
        }
        let name = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| tr("쎈스컬 셀렉", "Sense Cull selects").into());
        std::fs::write(dest, crate::xmlexport::build(&name, &clips, self.cfg.xml_whole)).map_err(|e| t!("저장 실패: {e}", "Save failed: {e}"))?;
        Ok(n)
    }

    /// 적용 직후: 최종 위치(사본 > 옮긴 곳 > 원래 자리)로 XML 만들기
    fn xml_after_apply(&mut self, p: &Progress) -> String {
        let mut paths: Vec<PathBuf> = self.items.iter().map(|it| it.path.clone()).collect();
        for (i, np) in &p.moved {
            paths[*i] = np.clone();
        }
        for (i, np) in &p.copied {
            paths[*i] = np.clone();
        }
        // 저장 위치: 가장 많이 보낸 폴더, 없으면 지금 폴더
        let mut dirs: HashMap<PathBuf, usize> = HashMap::new();
        for (_, np) in p.copied.iter().chain(p.moved.iter()) {
            if let Some(d) = np.parent() {
                *dirs.entry(d.to_path_buf()).or_default() += 1;
            }
        }
        let dir = dirs.into_iter().max_by_key(|(_, n)| *n).map(|(d, _)| d).or_else(|| self.folder.clone());
        let Some(dir) = dir else { return String::new() };
        let dest = dir.join(t!("쎈스컬_{}.xml", "SenseCull_{}.xml", chrono::Local::now().format("%Y%m%d_%H%M%S")));
        match self.write_xml(&dest, &paths) {
            Ok(n) => t!(" · XML 저장(구간 {n}개): {}", " · XML saved ({n} ranges): {}", dest.display()),
            Err(e) => t!(" · XML 안 만듦: {e}", " · XML not created: {e}"),
        }
    }

    fn import_window(&mut self, ctx: &egui::Context) {
        if !self.import.open {
            return;
        }
        if !self.import.cards_checked {
            self.import.cards = crate::import::find_cards(&roots());
            self.import.cards_checked = true;
            if self.import.src.is_none() {
                if let Some(c) = self.import.cards.first().cloned() {
                    self.import_set_src(c);
                }
            }
        }
        let mut open = true;
        let running = self.import.prog.as_ref().is_some_and(|p| !p.lock().unwrap().finished);
        let mut start = false;
        let mut open_after: Option<PathBuf> = None;
        egui::Window::new(tr("카드 가져오기", "Import from card")).open(&mut open).default_width(620.0).collapsible(false).show(ctx, |ui| {
            ui.label(egui::RichText::new(tr("카드는 한 번만 읽고 저장 위치와 백업에 동시에 써요. 같은 파일이 이미 있으면 건너뛰어서, 카드를 다시 꽂아도 새 파일만 가져와요. 카드 원본은 건드리지 않아요.", "The card is read once and written to the main and backup places together. Files already there are skipped, so re-inserting a card only brings new files. The card is never changed.")).color(crate::theme::text2()));
            ui.add_space(6.0);
            ui.add_enabled_ui(!running, |ui| {
                // 01 카드
                ui.horizontal(|ui| {
                    crate::theme::step_no(ui, 1);
                    ui.strong(tr("가져올 곳 (카드)", "From (card)"));
                });
                ui.horizontal_wrapped(|ui| {
                    for c in self.import.cards.clone() {
                        let on = self.import.src.as_ref() == Some(&c);
                        if crate::theme::chip(ui, on, &c.display().to_string()).clicked() {
                            self.import_set_src(c);
                        }
                    }
                    if ui.button(tr("폴더 고르기…", "Choose folder…")).clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.import_set_src(d);
                        }
                    }
                    if ui.small_button(tr("카드 다시 찾기", "Find cards again")).clicked() {
                        self.import.cards_checked = false;
                    }
                });
                if self.import.cards.is_empty() {
                    ui.label(egui::RichText::new(tr("카드를 못 찾았어요(DCIM·PRIVATE 폴더가 있는 드라이브). 폴더를 직접 골라도 돼요.", "No card found (a drive with DCIM or PRIVATE). You can choose a folder directly.")).small().color(crate::theme::text2()));
                }
                if let Some(src) = &self.import.src {
                    let n = self.import.items.len();
                    let size: u64 = self.import.items.iter().map(|i| i.size).sum();
                    let videos = self.import.items.iter().filter(|i| i.kind.is_video()).count();
                    ui.label(t!("{} · 사진 {} · 영상 {} · {}", "{} · {} photos · {} videos · {}", src.display(), n - videos, videos, human_size(size)));
                }
                ui.add_space(8.0);
                // 02 저장 위치
                ui.horizontal(|ui| {
                    crate::theme::step_no(ui, 2);
                    ui.strong(tr("저장할 곳", "Save to"));
                });
                egui::Grid::new("impdest").num_columns(3).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label(tr("저장 위치", "Main"));
                    ui.add_sized([380.0, 20.0], egui::Label::new(self.cfg.import_dest.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| tr("(고르세요)", "(choose)").into())).truncate());
                    if ui.button(tr("고르기", "Choose")).clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.cfg.import_dest = Some(d);
                            self.store.save_config(&self.cfg);
                        }
                    }
                    ui.end_row();
                    ui.label(tr("백업 (선택)", "Backup (optional)"));
                    ui.add_sized([380.0, 20.0], egui::Label::new(self.cfg.import_backup.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| tr("없음 · 다른 디스크를 고르면 더 안전해요", "None · a different disk is safer").into())).truncate());
                    ui.horizontal(|ui| {
                        if ui.button(tr("고르기", "Choose")).clicked() {
                            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                self.cfg.import_backup = Some(d);
                                self.store.save_config(&self.cfg);
                            }
                        }
                        if self.cfg.import_backup.is_some() && ui.small_button("x").clicked() {
                            self.cfg.import_backup = None;
                            self.store.save_config(&self.cfg);
                        }
                    });
                    ui.end_row();
                });
                ui.add_space(8.0);
                // 03 폴더 규칙
                ui.horizontal(|ui| {
                    crate::theme::step_no(ui, 3);
                    ui.strong(tr("폴더 이름 (촬영 날짜 기준)", "Folder name (by capture date)"));
                });
                ui.horizontal(|ui| {
                    if ui.add(egui::TextEdit::singleline(&mut self.cfg.import_rule).desired_width(240.0)).changed() {
                        self.store.save_config(&self.cfg);
                    }
                    for (label, rule) in [("2026-11-28", "{년}-{월}-{일}"), ("2026/11-28", "{년}/{월}-{일}"), ("20261128_DC-S5M2X", "{촬영일}_{카메라}")] {
                        if ui.small_button(label).clicked() {
                            self.cfg.import_rule = rule.into();
                            self.store.save_config(&self.cfg);
                        }
                    }
                });
                ui.label(egui::RichText::new(tr("/ 를 넣으면 하위 폴더가 돼요. 이름 규칙 태그를 모두 쓸 수 있어요({카메라} 등).", "Use / for subfolders. All naming tags work ({camera} etc).")).small().color(crate::theme::text2()));
                if let (Some(d), Some(first)) = (&self.cfg.import_dest, self.import.items.first()) {
                    let ex = d.join(crate::import::folder_for(&self.cfg.import_rule, first)).join(first.file_name());
                    ui.label(egui::RichText::new(t!("예: {}", "e.g. {}", ex.display())).color(crate::theme::sky()));
                    let mut days: Vec<PathBuf> = self.import.items.iter().map(|i| crate::import::folder_for(&self.cfg.import_rule, i)).collect();
                    days.dedup();
                    if days.len() > 1 {
                        ui.label(egui::RichText::new(t!("폴더 {}개로 나뉘어요", "Split into {} folders", days.len())).small().color(crate::theme::text2()));
                    }
                }
                ui.checkbox(&mut self.cfg.verify_copy, tr("복사 후 검증 (사본을 다시 읽어 원본과 비교 · 권장)", "Verify after copy (re-read each copy and compare · recommended)"));
            });
            ui.separator();
            let ready = self.import.src.is_some() && self.cfg.import_dest.is_some() && !self.import.items.is_empty();
            if let Some(p) = self.import.prog.clone() {
                let p = p.lock().unwrap();
                let frac = if p.total_bytes > 0 { p.done_bytes as f32 / p.total_bytes as f32 } else { 0.0 };
                let secs = p.started.map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0).max(0.001);
                let mbps = p.done_bytes as f64 / secs / 1e6;
                ui.add(egui::ProgressBar::new(frac).text(t!("{}/{} · {:.0} MB/s", "{}/{} · {:.0} MB/s", p.done_files, p.total_files, mbps)));
                if p.finished {
                    let col = if p.failures > 0 { reject_c() } else { pick_c() };
                    ui.colored_label(col, t!("끝: 복사 {} · 이미 있어서 건너뜀 {} · 실패 {}", "Done: {} copied · {} already there · {} failed", p.copied, p.skipped, p.failures));
                    if !p.folders.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(tr("가져온 폴더 열기:", "Open imported folder:"));
                            for f in p.folders.iter().take(8) {
                                if ui.button(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).clicked() {
                                    open_after = Some(f.clone());
                                }
                            }
                        });
                    }
                } else {
                    ui.label(egui::RichText::new(&p.current).small().color(crate::theme::text2()));
                }
                egui::ScrollArea::vertical().max_height(120.0).stick_to_bottom(true).show(ui, |ui| {
                    for l in p.log.iter().rev().take(200).rev() {
                        ui.label(egui::RichText::new(l).small().color(if l.starts_with("[OK]") { crate::theme::text2() } else { reject_c() }));
                    }
                });
            }
            ui.horizontal(|ui| {
                if running {
                    if ui.button(tr("중지", "Stop")).clicked() {
                        self.import.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                } else if ui.add_enabled(ready, crate::theme::primary(tr("가져오기 시작", "Start import"))).on_disabled_hover_text(tr("가져올 곳과 저장 위치를 고르세요", "Choose the source and the save place")).clicked() {
                    start = true;
                }
            });
        });
        if start {
            let mut dests = vec![self.cfg.import_dest.clone().unwrap()];
            if let Some(b) = self.cfg.import_backup.clone() {
                if b != dests[0] {
                    dests.push(b);
                }
            }
            let prog = Arc::new(Mutex::new(crate::import::Progress::default()));
            self.import.cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            self.import.prog = Some(prog.clone());
            let job = crate::import::Job { items: self.import.items.clone(), dests, rule: self.cfg.import_rule.clone(), verify: self.cfg.verify_copy };
            let (cancel, c) = (self.import.cancel.clone(), ctx.clone());
            std::thread::spawn(move || crate::import::run(job, prog, cancel, c));
        }
        if let Some(f) = open_after {
            self.import.open = false;
            self.open_folder(f);
            return;
        }
        if !open && !running {
            self.import.prog = None;
        }
        self.import.open = open || running;
    }

    fn import_set_src(&mut self, d: PathBuf) {
        self.import.items = crate::scan::scan(&d, true);
        self.import.src = Some(d);
        self.import.prog = None;
    }

    /// 러프컷 목록: (항목, 구간 번호) 를 시퀀스에 들어갈 순서로. XML 과 같은 기준(보이는 것, 탈락 제외).
    fn rough_rows(&self) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize, Option<i64>, f64, usize)> = vec![];
        for (vp, &i) in self.view.iter().enumerate() {
            let it = &self.items[i];
            if !it.kind.is_video() || it.marks.flag == Flag::Reject {
                continue;
            }
            for (ri, r) in it.marks.ranges.iter().enumerate() {
                if r.end > r.start {
                    v.push((i, ri, r.order, r.start, vp));
                }
            }
        }
        v.sort_by(|a, b| (a.2.is_none(), a.2.unwrap_or(0), a.4).cmp(&(b.2.is_none(), b.2.unwrap_or(0), b.4)).then(a.3.total_cmp(&b.3)));
        v.into_iter().map(|(i, ri, ..)| (i, ri)).collect()
    }

    /// 새 순서를 한 번의 되돌리기 단위로 저장. None 이면 순서 지우기(촬영 순서로).
    fn set_rough_order(&mut self, rows: &[(usize, usize)], clear: bool) {
        let mut snap: Vec<(usize, Marks)> = vec![];
        let mut touched: Vec<usize> = rows.iter().map(|r| r.0).collect();
        touched.sort();
        touched.dedup();
        for &i in &touched {
            snap.push((i, self.items[i].marks.clone()));
        }
        for (k, &(i, ri)) in rows.iter().enumerate() {
            if let Some(r) = self.items[i].marks.ranges.get_mut(ri) {
                r.order = if clear { None } else { Some(k as i64) };
            }
        }
        for &i in &touched {
            self.sync_pending(i);
        }
        if !snap.is_empty() {
            self.undo.push(snap);
        }
    }

    fn rough_window(&mut self, ctx: &egui::Context) {
        if !self.show_rough {
            return;
        }
        let mut open = true;
        let rows = self.rough_rows();
        let mut new_rows: Option<Vec<(usize, usize)>> = None;
        let mut jump: Option<(usize, f64)> = None;
        let mut clear = false;
        egui::Window::new(tr("러프컷 순서", "Rough cut order")).open(&mut open).default_width(560.0).default_height(520.0).show(ctx, |ui| {
            let total: f64 = rows.iter().filter_map(|&(i, ri)| self.items[i].marks.ranges.get(ri)).map(|r| r.end - r.start).sum();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(t!("구간 {}개 · 총 {}", "{} ranges · total {}", rows.len(), fmt_time(total))).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(tr("촬영 순서로", "Capture order")).on_hover_text(tr("정한 순서를 지우고 촬영 순서로 되돌려요", "Clear the custom order and go back to capture order")).clicked() {
                        clear = true;
                    }
                });
            });
            ui.label(egui::RichText::new(tr("끌어서 놓거나 ▲▼ 로 순서를 바꿔요. '내보내기'로 XML 을 만들면 이 순서대로 시퀀스가 만들어져요. 줄을 누르면 그 구간으로 가요.", "Drag rows or use ▲▼ to reorder. 'Export' builds the sequence in this order. Click a row to jump there.")).small().color(crate::theme::text2()));
            ui.separator();
            if rows.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.label(tr("아직 고른 구간이 없어요", "No ranges yet"));
                    ui.label(egui::RichText::new(tr("영상에서 I(시작)·O(끝)로 구간을 찍으면 여기에 쌓여요", "Mark ranges with I (in) and O (out) in a clip and they show up here")).color(crate::theme::text2()));
                });
                return;
            }
            let mut drop_to: Option<(usize, usize)> = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for (k, &(i, ri)) in rows.iter().enumerate() {
                    let it = &self.items[i];
                    let Some(r) = it.marks.ranges.get(ri).copied() else { continue };
                    let id = ui.scope_id().with(("rough", i, ri));
                    let frame = egui::Frame::new().fill(crate::theme::card()).corner_radius(8).inner_margin(6);
                    let resp = ui
                        .dnd_drag_source(id, k, |ui| {
                            frame.show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(format!("{:>2}", k + 1)).monospace().strong().color(crate::theme::brand()));
                                    if let Some(t) = self.thumbs.get(&it.path) {
                                        ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::new(64.0, 36.0)));
                                    }
                                    if let Some(l) = it.marks.label {
                                        let [cr, cg, cb] = l.rgb();
                                        let (rr, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                                        ui.painter().circle_filled(rr.center(), 5.0, Color32::from_rgb(cr, cg, cb));
                                    }
                                    ui.vertical(|ui| {
                                        if ui.link(egui::RichText::new(it.file_name()).strong()).on_hover_text(tr("이 구간으로 가기", "Go to this range")).clicked() {
                                            jump = Some((i, r.start));
                                        }
                                        let mut sub = format!("{} ~ {}  ·  {:.1}s", fmt_time(r.start), fmt_time(r.end), r.end - r.start);
                                        if it.marks.rating > 0 {
                                            sub.push_str(&format!("  {}", "★".repeat(it.marks.rating as usize)));
                                        }
                                        if !it.marks.keywords.is_empty() {
                                            sub.push_str(&format!("  ·  {}", it.marks.keywords.join(", ")));
                                        }
                                        ui.label(egui::RichText::new(sub).small().color(crate::theme::text2()));
                                    });
                                });
                            });
                        })
                        .response;
                    // ▲▼ 버튼은 끌기 영역 밖(오른쪽 위)에 겹쳐 그린다
                    let br = Rect::from_min_size(Pos2::new(resp.rect.right() - 64.0, resp.rect.top() + 10.0), Vec2::new(58.0, 26.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(br).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                        if ui.add_enabled(k > 0, egui::Button::new("▲").small()).clicked() {
                            drop_to = Some((k, k - 1));
                        }
                        if ui.add_enabled(k + 1 < rows.len(), egui::Button::new("▼").small()).clicked() {
                            drop_to = Some((k, k + 1));
                        }
                    });
                    // 다른 줄을 이 위에 놓으면 이 자리로
                    if let Some(from) = resp.dnd_release_payload::<usize>() {
                        drop_to = Some((*from, k));
                    }
                    if let (Some(_), true) = (egui::DragAndDrop::payload::<usize>(ui.ctx()), resp.hovered()) {
                        ui.painter().hline(resp.rect.x_range(), resp.rect.top() - 2.0, Stroke::new(2.0, crate::theme::brand()));
                    }
                }
            });
            if let Some((from, to)) = drop_to {
                if from != to {
                    let mut v = rows.clone();
                    let x = v.remove(from);
                    v.insert(to.min(v.len()), x);
                    new_rows = Some(v);
                }
            }
        });
        if clear {
            self.set_rough_order(&rows, true);
        } else if let Some(v) = new_rows {
            self.set_rough_order(&v, false);
        }
        if let Some((i, t)) = jump {
            if let Some(p) = self.view.iter().position(|&x| x == i) {
                self.go(p);
                self.vs.pos = t;
                self.vs.shuttle = 0.0;
            }
        }
        self.show_rough = open;
    }

    // ───────────────────────── 내보내기 (XML · 복사 · 이동) ─────────────────────────

    fn export_window(&mut self, ctx: &egui::Context) {
        use crate::export::{self, Action, Target};
        use crate::theme::step_no;
        #[allow(non_snake_case)]
        let (TEXT, TEXT2) = (crate::theme::text(), crate::theme::text2());
        if !self.show_export {
            return;
        }
        // 실행 중이던 복사·이동이 끝났으면 결과 반영(한 번만)
        if self.export_run.as_ref().is_some_and(|r| r.prog.lock().unwrap().finished) {
            let run = self.export_run.take().unwrap();
            self.finish_export(run);
        }
        let running = self.export_run.is_some();
        let mut open = true;
        let mut o = self.cfg.export.clone();
        let selected = self.targets();
        let view = self.view.clone();
        let targets = [Target::Selected, Target::Picks, Target::Rating, Target::Ranges, Target::Label, Target::Visible];
        let counts: Vec<usize> = targets.iter().map(|&t| export::pick(&self.items, &o, t, &selected, &view).len()).collect();
        let idxs = export::pick_all(&self.items, &o, &selected, &view);
        // XML 만일 때 폴더를 안 골랐으면 지금 폴더에 저장
        let out = o.out_dir.clone().or_else(|| if o.action == Action::XmlOnly { self.folder.clone() } else { None });
        let plan = export::plan(&self.items, &idxs, &crate::export::Opts { out_dir: out.clone(), ..o.clone() });
        let xml_idxs: Vec<usize> = idxs.iter().copied().filter(|&i| self.items[i].kind.is_video() && (o.whole || !self.items[i].marks.ranges.is_empty())).collect();
        let (n_ranges, n_clips) = if o.xml() {
            let paths: Vec<PathBuf> = self.items.iter().map(|it| it.path.clone()).collect();
            let clips = self.clips_for(&xml_idxs, &paths);
            (crate::xmlexport::count(&clips, o.whole), clips.len())
        } else {
            (0, 0)
        };
        let n_photos = idxs.iter().filter(|&&i| !self.items[i].kind.is_video()).count();
        let n_videos = idxs.len() - n_photos;
        let total: u64 = idxs.iter().map(|&i| self.items[i].size).sum();
        let mut go = false;

        let head = |ui: &mut egui::Ui, n: usize, title: &str, sub: &str| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                step_no(ui, n);
                ui.label(egui::RichText::new(title).strong().size(14.5).color(TEXT));
            });
            if !sub.is_empty() {
                ui.label(egui::RichText::new(sub).size(12.0).color(TEXT2));
            }
            ui.add_space(4.0);
        };
        let note = |ui: &mut egui::Ui, s: &str| {
            ui.label(egui::RichText::new(s).size(12.0).color(TEXT2));
        };

        egui::Window::new(tr("내보내기", "Export"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(940.0)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                note(ui, tr("고른 파일을 프리미어·다빈치용 XML 로 보내거나, 내보낼 폴더로 복사·이동해요. 오른쪽 아래 보라색 버튼을 누르기 전에는 아무 파일도 바뀌지 않아요.", "Send the files you chose as an XML for Premiere / DaVinci, or copy / move them to an output folder. No file changes until you press the purple button at the bottom right."));
                ui.horizontal_top(|ui| {
                    // ── 왼쪽: 옵션 ──
                    ui.vertical(|ui| {
                        ui.set_width(560.0);
                        egui::ScrollArea::vertical().id_salt("exp_opts").max_height(ctx.content_rect().height() - 190.0).min_scrolled_height(ctx.content_rect().height() - 190.0).show(ui, |ui| {
                            ui.add_enabled_ui(!running, |ui| {
                                // 01 대상
                                head(ui, 1, tr("무엇을 내보낼까요?", "What to export?"), tr("여러 개 골라도 돼요. 오른쪽 숫자는 그 항목 하나만 골랐을 때의 파일 수예요.", "You can tick several. The number is how many files each one covers alone."));
                                egui::Grid::new("exp_target").num_columns(3).spacing([10.0, 6.0]).show(ui, |ui| {
                                    for (k, &t) in targets.iter().enumerate() {
                                        let (name, desc) = match t {
                                            Target::Selected => (tr("선택한 파일", "Selected files"), tr("목록·썸네일에서 Ctrl·Shift+클릭으로 고른 것 (안 골랐으면 지금 보는 파일)", "Ctrl / Shift-clicked in the list or thumbnails (or the file you are viewing)")),
                                            Target::Picks => (tr("채택(P)한 파일", "Picked (P) files"), tr("W(P)로 채택 표시한 사진·영상", "Photos and videos picked with W (P)")),
                                            Target::Rating => (tr("별점 이상", "Rated at least"), ""),
                                            Target::Ranges => (tr("I/O 구간을 넣은 영상", "Videos with I/O ranges"), tr("Q·E(I·O)로 구간을 고른 영상만", "Only videos with ranges marked by Q·E (I·O)")),
                                            Target::Label => (tr("색 라벨", "Color label"), ""),
                                            Target::Visible => (tr("지금 목록 전체", "Everything listed now"), tr("위쪽 필터가 걸린 그대로", "As filtered in the top bar")),
                                        };
                                        let mut on = o.targets.contains(&t);
                                        if ui.checkbox(&mut on, name).changed() {
                                            if on {
                                                o.targets.push(t);
                                            } else {
                                                o.targets.retain(|&x| x != t);
                                            }
                                        }
                                        ui.label(egui::RichText::new(format!("{}", counts[k])).strong().color(if counts[k] > 0 { crate::theme::brand() } else { TEXT2 }));
                                        ui.horizontal(|ui| match t {
                                            Target::Rating => {
                                                for s in 1..=5u8 {
                                                    let on = s <= o.min_rating;
                                                    if ui.add(egui::Button::new(egui::RichText::new("★").color(if on { star_c() } else { TEXT2 })).frame(false)).clicked() {
                                                        o.min_rating = s;
                                                        if !o.targets.contains(&Target::Rating) {
                                                            o.targets.push(Target::Rating);
                                                        }
                                                    }
                                                }
                                                note(ui, &t!("{}점 이상", "{}+ stars", o.min_rating));
                                            }
                                            Target::Label => {
                                                for l in crate::model::Label::ALL {
                                                    let [r, g, b] = l.rgb();
                                                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                                    ui.painter().circle_filled(rect.center(), 7.0, Color32::from_rgb(r, g, b));
                                                    if o.label == l {
                                                        ui.painter().circle_stroke(rect.center(), 9.0, Stroke::new(1.5, TEXT));
                                                    }
                                                    if resp.on_hover_text(l.name()).clicked() {
                                                        o.label = l;
                                                        if !o.targets.contains(&Target::Label) {
                                                            o.targets.push(Target::Label);
                                                        }
                                                    }
                                                }
                                                note(ui, o.label.name());
                                            }
                                            _ => note(ui, desc),
                                        });
                                        ui.end_row();
                                    }
                                });
                                if o.targets.len() > 1 {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(tr("여러 개 골랐을 때:", "With several ticked:")).size(12.5).color(TEXT2));
                                        ui.radio_value(&mut o.all, false, tr("하나라도 맞으면 (합치기)", "Any of them (combine)"));
                                        ui.radio_value(&mut o.all, true, tr("모두 맞아야 (좁히기)", "All of them (narrow down)"));
                                    });
                                    ui.label(egui::RichText::new(if o.all { tr("예: 채택 + 별점 4 이상을 고르면 채택했고 별점도 4 이상인 파일만", "e.g. Picked + 4 stars gives only picked files rated 4 or more") } else { tr("예: 채택 + I/O 구간을 고르면 채택한 파일과 구간을 넣은 영상을 모두", "e.g. Picked + I/O ranges gives picked files and videos with ranges together") }).size(12.0).color(TEXT2));
                                }
                                ui.checkbox(&mut o.skip_rejects, tr("탈락(X) 표시한 파일은 빼기", "Leave out rejected (X) files"));

                                // 02 방법
                                head(ui, 2, tr("어떻게 내보낼까요?", "How?"), "");
                                ui.horizontal(|ui| {
                                    for (a, title, sub) in [
                                        (Action::XmlOnly, tr("XML 만", "XML only"), tr("파일은 그대로 두고, 원본을 가리키는 XML 하나만 만들어요", "Files stay where they are. One XML that points to the originals")),
                                        (Action::Copy, tr("복사", "Copy"), tr("내보낼 폴더로 복사해요. 원본은 그대로 남아요", "Copied to the output folder. Originals stay")),
                                        (Action::Move, tr("이동", "Move"), tr("내보낼 폴더로 옮겨요. 지금 폴더에서는 빠져요", "Moved to the output folder. They leave this folder")),
                                    ] {
                                        let on = o.action == a;
                                        let r = egui::Frame::new()
                                            .fill(if on { crate::theme::brand_soft() } else { crate::theme::raised() })
                                            .stroke(Stroke::new(1.0, if on { crate::theme::brand() } else { crate::theme::line() }))
                                            .corner_radius(10)
                                            .inner_margin(10)
                                            .show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    ui.set_width(150.0);
                                                    ui.set_min_height(54.0);
                                                    ui.label(egui::RichText::new(title).strong().size(14.0).color(if on { TEXT } else { TEXT2 }));
                                                    ui.label(egui::RichText::new(sub).size(11.5).color(TEXT2));
                                                });
                                            })
                                            .response
                                            .interact(Sense::click());
                                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                            o.action = a;
                                        }
                                    }
                                });
                                if o.action != Action::XmlOnly {
                                    ui.checkbox(&mut o.make_xml, tr("XML 도 같이 만들기 (복사·이동한 파일을 가리켜요)", "Also make an XML (points to the copied / moved files)"));
                                }

                                // 03 폴더
                                head(ui, 3, tr("어디로 보낼까요?", "Where to?"), if o.action == Action::XmlOnly { tr("XML 파일을 저장할 폴더예요. 안 고르면 지금 폴더에 저장해요.", "Where the XML is saved. If not set, the current folder.") } else { tr("파일과 XML 이 이 폴더로 가요.", "Files and the XML go into this folder.") });
                                ui.horizontal(|ui| {
                                    if ui.button(tr("폴더 고르기…", "Choose folder…")).clicked() {
                                        let mut d = rfd::FileDialog::new();
                                        if let Some(f) = o.out_dir.clone().or_else(|| self.folder.clone()) {
                                            d = d.set_directory(f);
                                        }
                                        if let Some(d) = d.pick_folder() {
                                            o.out_dir = Some(d);
                                        }
                                    }
                                    match &o.out_dir {
                                        Some(d) => {
                                            ui.add(egui::Label::new(egui::RichText::new(d.display().to_string()).color(TEXT)).truncate());
                                        }
                                        None if o.action == Action::XmlOnly => note(ui, &t!("지금 폴더: {}", "Current folder: {}", self.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default())),
                                        None => {
                                            ui.colored_label(accent(), tr("아직 안 골랐어요", "Not chosen yet"));
                                        }
                                    }
                                });
                                ui.add_enabled_ui(o.action != Action::XmlOnly, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.checkbox(&mut o.use_sub, tr("하위 폴더로 나누기", "Split into subfolders"));
                                        ui.add_enabled(o.use_sub, egui::TextEdit::singleline(&mut o.sub_rule).desired_width(220.0));
                                    });
                                    if o.use_sub {
                                        ui.horizontal_wrapped(|ui| {
                                            note(ui, tr("빠른 선택:", "Quick:"));
                                            for (name, rule) in [
                                                (tr("날짜별", "By date"), "{년}-{월}-{일}"),
                                                (tr("카메라별", "By camera"), "{카메라}"),
                                                (tr("사진/영상", "Photo / video"), "{종류}"),
                                                (tr("별점별", "By rating"), "{별점}"),
                                                (tr("날짜/종류", "Date / type"), "{년}-{월}-{일}/{종류}"),
                                            ] {
                                                if crate::theme::chip(ui, o.sub_rule == rule, name).on_hover_text(rule).clicked() {
                                                    o.sub_rule = rule.into();
                                                }
                                            }
                                        });
                                        note(ui, tr("/ 로 폴더를 한 단계 더 나눠요. 태그는 아래 이름 규칙과 같아요.", "Use / for another folder level. Tags are the same as the naming rule below."));
                                    }
                                });

                                // 04 이름
                                head(ui, 4, tr("파일 이름은?", "File names?"), if o.action == Action::XmlOnly { tr("XML 만 만들 때는 원본 이름을 그대로 써요.", "With XML only, the original names are kept.") } else { "" });
                                ui.add_enabled_ui(o.action != Action::XmlOnly, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.radio_value(&mut o.use_name, false, tr("원래 이름 그대로", "Keep original names"));
                                        ui.radio_value(&mut o.use_name, true, tr("규칙으로 바꾸기", "Rename with a rule"));
                                        ui.add_enabled(o.use_name, egui::TextEdit::singleline(&mut o.name_rule).desired_width(240.0));
                                    });
                                    if o.use_name {
                                        egui::Grid::new("exp_tags").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                                            for (group, tags) in apply::tag_groups() {
                                                note(ui, group);
                                                ui.horizontal_wrapped(|ui| {
                                                    for (tag, ex) in tags {
                                                        if ui.small_button(tag).on_hover_text(t!("예: {ex}", "e.g. {ex}")).clicked() {
                                                            o.name_rule.push_str(tag);
                                                        }
                                                    }
                                                });
                                                ui.end_row();
                                            }
                                        });
                                        note(ui, tr("오른쪽 '파일 이름 바꾸기'로 직접 지은 이름이 있으면 그 이름이 먼저예요. 이름이 겹치면 _2 처럼 번호를 붙여요.", "Names you typed in 'Rename' on the right win. Clashing names get _2 and so on."));
                                    }
                                });

                                // 05 그 밖에
                                head(ui, 5, tr("그 밖의 설정", "More options"), "");
                                ui.add_enabled_ui(o.xml(), |ui| {
                                    ui.checkbox(&mut o.whole, tr("XML: I/O 구간이 없는 영상은 통째로 넣기 (끄면 구간 있는 영상만)", "XML: include whole videos that have no I/O ranges (off = only videos with ranges)"));
                                });
                                ui.add_enabled_ui(o.action != Action::XmlOnly, |ui| {
                                    ui.checkbox(&mut o.write_xmp, tr("별점·라벨·키워드를 보낸 파일 옆 XMP 로 같이 쓰기 (라이트룸·브리지에서 보여요)", "Write ratings, labels and keywords to XMP next to the sent files (shows in Lightroom / Bridge)"));
                                    ui.checkbox(&mut o.verify, tr("복사 후 원본과 한 번 더 비교해서 확인", "Verify copies against the originals"));
                                });
                            });
                        });
                    });
                    ui.separator();
                    // ── 오른쪽: 결과 미리보기 ──
                    ui.vertical(|ui| {
                        ui.set_width(320.0);
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new(tr("결과 미리보기", "Preview")).strong().size(14.5).color(TEXT));
                        ui.add_space(4.0);
                        egui::Frame::new().fill(crate::theme::raised()).corner_radius(10).inner_margin(12).show(ui, |ui| {
                            ui.set_width(296.0);
                            let verb = match o.action {
                                Action::XmlOnly => tr("XML 에 넣을 파일", "Files for the XML"),
                                Action::Copy => tr("복사할 파일", "Files to copy"),
                                Action::Move => tr("옮길 파일", "Files to move"),
                            };
                            ui.label(egui::RichText::new(t!("{verb} {}개", "{verb}: {}", idxs.len())).size(18.0).strong().color(TEXT));
                            note(ui, &t!("사진 {n_photos} · 영상 {n_videos} · {}", "{n_photos} photos · {n_videos} videos · {}", human_size(total)));
                            if o.action != Action::XmlOnly {
                                ui.add_space(6.0);
                                match &out {
                                    Some(d) => {
                                        note(ui, tr("보낼 곳", "To"));
                                        ui.add(egui::Label::new(egui::RichText::new(d.display().to_string()).color(TEXT)).truncate());
                                        for op in plan.ops.iter().take(4) {
                                            let rel = op.dest.strip_prefix(d).unwrap_or(&op.dest).display().to_string();
                                            ui.add_space(2.0);
                                            ui.label(egui::RichText::new(op.src.file_name().unwrap_or_default().to_string_lossy()).size(11.5).color(TEXT));
                                            ui.add(egui::Label::new(egui::RichText::new(format!("→ {rel}")).size(11.5).color(crate::theme::sky())).wrap());
                                        }
                                        if plan.ops.len() > 4 {
                                            note(ui, &t!("… 외 {}개", "… and {} more", plan.ops.len() - 4));
                                        }
                                        let clash = plan.ops.iter().filter(|o| o.warning.is_some()).count();
                                        if clash > 0 {
                                            ui.colored_label(accent(), t!("이름 겹침 {clash}개는 번호를 붙여요", "{clash} name clashes get a number"));
                                        }
                                    }
                                    None => {
                                        ui.colored_label(accent(), tr("03 에서 보낼 폴더를 고르세요", "Choose the folder in 03"));
                                    }
                                }
                                if o.action == Action::Move && !idxs.is_empty() {
                                    ui.colored_label(move_c(), tr("옮긴 파일은 지금 목록에서 빠져요", "Moved files leave the current list"));
                                }
                            }
                            if o.xml() {
                                ui.add_space(6.0);
                                ui.separator();
                                if n_ranges > 0 {
                                    ui.label(egui::RichText::new(t!("XML: 구간 {n_ranges}개 · 클립 {n_clips}개", "XML: {n_ranges} ranges · {n_clips} clips")).strong().color(TEXT));
                                    note(ui, match o.action {
                                        Action::XmlOnly => tr("원본 위치를 가리켜요", "Points to the originals"),
                                        Action::Copy => tr("복사한 사본을 가리켜요", "Points to the copies"),
                                        Action::Move => tr("옮긴 뒤의 위치를 가리켜요", "Points to the new locations"),
                                    });
                                    if let Some(d) = &out {
                                        ui.add(egui::Label::new(egui::RichText::new(d.join(t!("쎈스컬_….xml", "SenseCull_….xml")).display().to_string()).size(11.5).color(TEXT2)).truncate());
                                    }
                                    note(ui, tr("순서: 러프컷 창의 순서(안 정했으면 촬영 순)", "Order: as in the Rough cut window (else capture order)"));
                                } else {
                                    ui.colored_label(accent(), tr("XML 에 들어갈 영상 구간이 없어요", "No video ranges for the XML"));
                                    note(ui, tr("영상에서 I·O 로 구간을 고르거나, 05 의 '통째로 넣기'를 켜세요.", "Mark ranges with I and O, or turn on 'include whole videos' in 05."));
                                }
                                if n_photos > 0 {
                                    note(ui, &t!("사진 {n_photos}개는 XML 에 안 들어가요", "{n_photos} photos are not in the XML"));
                                }
                            }
                        });
                        ui.add_space(10.0);

                        // 실행 / 진행
                        if let Some(run) = &self.export_run {
                            let p = run.prog.lock().unwrap();
                            let frac = if p.total_bytes > 0 { p.done_bytes as f32 / p.total_bytes as f32 } else { 0.0 };
                            ui.add(egui::ProgressBar::new(frac).show_percentage());
                            note(ui, &p.current);
                            ctx.request_repaint_after(std::time::Duration::from_millis(100));
                        } else {
                            let ready = !idxs.is_empty() && out.is_some() && (o.action != Action::XmlOnly || n_ranges > 0);
                            let label = match o.action {
                                Action::XmlOnly => t!("XML 만들기", "Make XML"),
                                Action::Copy => t!("{}개 복사하기", "Copy {} files", idxs.len()),
                                Action::Move => t!("{}개 옮기기", "Move {} files", idxs.len()),
                            };
                            if ui.add_enabled(ready, crate::theme::primary(&label).min_size(Vec2::new(296.0, 36.0))).clicked() {
                                go = true;
                            }
                        }
                        if let Some((ok, m)) = &self.export_msg {
                            ui.add_space(6.0);
                            ui.colored_label(if *ok { pick_c() } else { reject_c() }, m);
                            if *ok {
                                if let Some(d) = &self.export_last {
                                    if ui.button(tr("내보낸 폴더를 쎈스컬에서 열기", "Open the output folder in Sense Cull")).clicked() {
                                        self.export_open = Some(d.clone());
                                    }
                                }
                            }
                        }
                        ui.add_space(6.0);
                        egui::CollapsingHeader::new(egui::RichText::new(tr("프리미어·다빈치에서 여는 법", "Opening in Premiere / DaVinci")).size(12.0)).show(ui, |ui| {
                            note(ui, tr("프리미어: 파일 > 가져오기 에서 XML 을 고르면 시퀀스와 빈(키워드)이 생기고 영상이 자동으로 연결돼요.", "Premiere: File > Import and pick the XML. A sequence and bins (keywords) appear and the videos are linked."));
                            note(ui, tr("다빈치: 파일 > 가져오기 > 타임라인 에서 XML 을 골라요.", "DaVinci: File > Import > Timeline and pick the XML."));
                            note(ui, tr("별점·키워드는 클립 설명에, 색 라벨은 라벨 색으로, 마커 메모는 마커로 들어가요.", "Ratings and keywords go into clip comments, labels into label colors, marker notes into markers."));
                        });
                    });
                });
            });

        let changed = serde_json::to_string(&o).ok() != serde_json::to_string(&self.cfg.export).ok();
        self.cfg.export = o.clone();
        if changed {
            self.export_msg = None;
        }
        if go {
            self.store.save_config(&self.cfg);
            let out = out.unwrap();
            if o.action == Action::XmlOnly {
                let paths: Vec<PathBuf> = self.items.iter().map(|it| it.path.clone()).collect();
                self.export_msg = Some(match self.save_export_xml(&xml_idxs, &paths, &out, o.whole) {
                    Ok((dest, n)) => {
                        self.export_last = None;
                        (true, t!("XML 을 만들었어요 (구간 {n}개): {}", "XML saved ({n} ranges): {}", dest.display()))
                    }
                    Err(e) => (false, e),
                });
                self.status = self.export_msg.as_ref().unwrap().1.clone();
            } else {
                let prog = Arc::new(Mutex::new(Progress::default()));
                apply::execute(plan, self.items.clone(), o.verify, prog.clone(), ctx.clone());
                self.export_run = Some(ExportRun { prog, xml_idxs, out, opts: o });
                self.export_msg = None;
            }
        }
        if let Some(d) = self.export_open.take() {
            self.show_export = false;
            self.open_folder(d);
            return;
        }
        self.show_export = open || running;
    }

    /// 대상 영상들의 XML 을 out 폴더에 새 이름으로 저장
    fn save_export_xml(&mut self, idxs: &[usize], paths: &[PathBuf], out: &Path, whole: bool) -> Result<(PathBuf, usize), String> {
        let clips = self.clips_for(idxs, paths);
        let n = crate::xmlexport::count(&clips, whole);
        if n == 0 {
            return Err(tr("XML 에 들어갈 영상 구간이 없어요.", "No video ranges for the XML.").into());
        }
        std::fs::create_dir_all(out).map_err(|e| t!("폴더를 못 만들었어요: {e}", "Could not create the folder: {e}"))?;
        let stem = t!("쎈스컬_{}", "SenseCull_{}", chrono::Local::now().format("%Y%m%d_%H%M"));
        let (dest, _) = apply::unique_dest(out, &stem, "xml", Path::new(""), &mut HashSet::new());
        std::fs::write(&dest, crate::xmlexport::build(&stem, &clips, whole)).map_err(|e| t!("저장 실패: {e}", "Save failed: {e}"))?;
        Ok((dest, n))
    }

    /// 복사·이동이 끝난 뒤: 사본 옆 XMP, 사본을 가리키는 XML, 옮긴 파일 목록 정리
    fn finish_export(&mut self, run: ExportRun) {
        let p = run.prog.lock().unwrap();
        let (copied, moved, failures) = (p.copied.clone(), p.moved.clone(), p.failures);
        drop(p);
        let o = &run.opts;
        let mut paths: Vec<PathBuf> = self.items.iter().map(|it| it.path.clone()).collect();
        let mut done: HashSet<usize> = HashSet::new();
        for (i, np) in copied.iter().chain(moved.iter()) {
            paths[*i] = np.clone();
            done.insert(*i);
        }
        let mut xmp_fail = 0;
        if o.write_xmp {
            for (i, np) in copied.iter().chain(moved.iter()) {
                if crate::xmp::write(np, &self.items[*i].marks).is_err() {
                    xmp_fail += 1;
                }
            }
        }
        let mut msg = match o.action {
            crate::export::Action::Move => t!("{}개를 옮겼어요", "Moved {} files", moved.len()),
            _ => t!("{}개를 복사했어요", "Copied {} files", copied.len()),
        };
        if failures > 0 {
            msg += &t!(" · 실패 {failures}개", " · {failures} failed");
        }
        if xmp_fail > 0 {
            msg += &t!(" · XMP 실패 {xmp_fail}개", " · {xmp_fail} XMP failed");
        }
        let mut ok = failures == 0;
        if o.make_xml {
            let xi: Vec<usize> = run.xml_idxs.iter().copied().filter(|i| done.contains(i)).collect();
            match self.save_export_xml(&xi, &paths, &run.out, o.whole) {
                Ok((dest, n)) => msg += &t!(" · XML(구간 {n}개): {}", " · XML ({n} ranges): {}", dest.file_name().unwrap_or_default().to_string_lossy()),
                Err(e) => {
                    ok = false;
                    msg += &t!(" · XML 안 만듦: {e}", " · XML not made: {e}");
                }
            }
        }
        // 옮긴 파일: 경로를 바꾸고, 지금 폴더 밖이면 목록에서 뺀다
        if !moved.is_empty() {
            let mut remove = HashSet::new();
            for (i, np) in &moved {
                self.items[*i].path = np.clone();
                if o.write_xmp {
                    let m = &mut self.items[*i];
                    m.saved_marks.rating = m.marks.rating;
                    m.saved_marks.flag = m.marks.flag;
                    m.saved_marks.label = m.marks.label;
                    m.saved_marks.keywords = m.marks.keywords.clone();
                }
                let inside = self.folder.as_ref().is_some_and(|f| if self.cfg.recursive { np.starts_with(f) } else { np.parent() == Some(f.as_path()) });
                if !inside {
                    remove.insert(*i);
                }
            }
            let mut k = 0;
            self.items.retain(|_| {
                let keep = !remove.contains(&k);
                k += 1;
                keep
            });
            self.pending.clear();
            for it in &self.items {
                if it.dirty() {
                    self.pending.insert(it.path.to_string_lossy().to_string(), it.marks.clone());
                }
            }
            self.pending_dirty = Some(Instant::now());
            self.undo.clear();
            self.selected.clear();
            self.thumbs.clear();
            self.thumb_req.clear();
            self.previews.clear();
            self.preview_order.clear();
            self.compute_scenes();
            self.rebuild_view();
            self.on_current_changed();
            self.flush_pending();
        }
        self.status = msg.clone();
        self.export_last = Some(run.out.clone());
        self.export_msg = Some((ok, msg));
    }

    // ───────────────────────── 모니터링 LUT·보정 ─────────────────────────

    /// 0 = 테크니컬 LUT, 1 = 룩 LUT, 2 = 보정
    fn toggle_grade(&mut self, which: usize) {
        let (v, name) = match which {
            0 => (&mut self.cfg.tech_on, tr("테크니컬 LUT", "Technical LUT")),
            1 => (&mut self.cfg.look_on, tr("룩 LUT", "Look LUT")),
            _ => (&mut self.cfg.adjust_on, tr("보정", "Adjust")),
        };
        *v = !*v;
        self.status = t!("{name} {} (화면에만 적용)", "{name} {} (screen only)", if *v { tr("켬", "on") } else { tr("끔", "off") });
        self.grade_dirty = true;
    }

    /// 설정이 바뀌면 세 단계를 하나의 LUT 로 다시 굽는다
    fn rebake(&mut self) {
        if !self.grade_dirty {
            return;
        }
        self.grade_dirty = false;
        self.grade_err = None;
        let mut pick = |on: bool, name: &Option<String>| -> Option<std::sync::Arc<crate::grade::Lut>> {
            let n = name.as_ref().filter(|_| on)?;
            match self.luts.get(n) {
                Ok(l) => Some(l),
                Err(e) => {
                    self.grade_err = Some(format!("{n}: {e}"));
                    None
                }
            }
        };
        let tech = pick(self.cfg.tech_on, &self.cfg.tech_lut);
        let look = pick(self.cfg.look_on, &self.cfg.look_lut);
        let adj = self.cfg.adjust_on.then_some(&self.cfg.adjust);
        match crate::grade::bake(tech.as_deref().map(|l| (l, self.cfg.tech_mix)), adj, look.as_deref().map(|l| (l, self.cfg.look_mix))) {
            Some(b) => {
                self.grader.set_lut(b);
                self.grade_active = true;
            }
            None => self.grade_active = false,
        }
    }

    /// 지금 화면에 걸린 단계 이름(영상 위에 표시)
    fn grade_label(&self) -> Option<String> {
        if !self.grade_active {
            return None;
        }
        let mut v = vec![];
        let with_mix = |n: &str, k: f32| if k < 0.995 { format!("{n} {:.0}%", k * 100.0) } else { n.to_string() };
        if let Some(n) = self.cfg.tech_lut.as_ref().filter(|_| self.cfg.tech_on) {
            v.push(with_mix(n, self.cfg.tech_mix));
        }
        if self.cfg.adjust_on && !self.cfg.adjust.is_identity() {
            v.push(tr("보정", "Adjust").into());
        }
        if let Some(n) = self.cfg.look_lut.as_ref().filter(|_| self.cfg.look_on) {
            v.push(with_mix(n, self.cfg.look_mix));
        }
        Some(t!("모니터링: {}", "Monitoring: {}", v.join(" → ")))
    }

    fn grade_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_grade;
        let mut dirty = false;
        egui::Window::new(tr("LUT · 보정 (모니터링)", "LUT · Adjust (monitoring)")).open(&mut open).resizable(false).default_width(340.0).show(ctx, |ui| {
            ui.colored_label(accent(), tr("모니터링용이에요. 화면에만 적용되고 원본 파일에는 적용되지 않아요.", "For monitoring only. Applied on screen, never to the original files."));
            ui.small(tr("순서: 테크니컬 LUT → 보정 → 룩 LUT. 영상에만 적용돼요.", "Order: technical LUT → adjust → look LUT. Videos only."));
            ui.separator();
            let names = self.luts.names.clone();
            let mut lut_row = |ui: &mut egui::Ui, label: &str, key: &str, on: &mut bool, sel: &mut Option<String>, mix: &mut f32| {
                ui.horizontal(|ui| {
                    dirty |= ui.checkbox(on, format!("{label} ({key})")).changed();
                    egui::ComboBox::from_id_salt(label).width(180.0).selected_text(sel.clone().unwrap_or_else(|| tr("없음", "None").into())).show_ui(ui, |ui| {
                        dirty |= ui.selectable_value(sel, None, tr("없음", "None")).changed();
                        for n in &names {
                            dirty |= ui.selectable_value(sel, Some(n.clone()), n).changed();
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.label(tr("강도", "Strength"));
                    let mut pct = *mix * 100.0;
                    if ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).step_by(1.0).suffix("%")).on_hover_text(tr("0% 는 원본 색, 100% 는 LUT 그대로", "0% = original colors, 100% = full LUT")).changed() {
                        *mix = pct / 100.0;
                        dirty = true;
                    }
                });
            };
            lut_row(ui, tr("테크니컬 LUT", "Technical LUT"), "T", &mut self.cfg.tech_on, &mut self.cfg.tech_lut, &mut self.cfg.tech_mix);
            ui.small(tr("   예: V-Log → Rec.709 (카메라 색공간 변환)", "   e.g. V-Log → Rec.709 (camera color space)"));
            lut_row(ui, tr("룩 LUT", "Look LUT"), "Y", &mut self.cfg.look_on, &mut self.cfg.look_lut, &mut self.cfg.look_mix);
            ui.small(tr("   색감 LUT (709 입력용)", "   Creative LUT (expects Rec.709)"));
            ui.separator();
            dirty |= ui.checkbox(&mut self.cfg.adjust_on, tr("간단 보정 (B)", "Quick adjust (B)")).changed();
            let a = &mut self.cfg.adjust;
            egui::Grid::new("adj").num_columns(2).show(ui, |ui| {
                ui.label(tr("노출", "Exposure"));
                dirty |= ui.add(egui::Slider::new(&mut a.exposure, -3.0..=3.0).step_by(0.1).suffix(" EV")).changed();
                ui.end_row();
                ui.label(tr("대비", "Contrast"));
                dirty |= ui.add(egui::Slider::new(&mut a.contrast, -1.0..=1.0).step_by(0.05)).changed();
                ui.end_row();
                ui.label(tr("채도", "Saturation"));
                dirty |= ui.add(egui::Slider::new(&mut a.saturation, 0.0..=2.0).step_by(0.05)).changed();
                ui.end_row();
                ui.label(tr("색온도", "Temperature"));
                dirty |= ui.add(egui::Slider::new(&mut a.temperature, -1.0..=1.0).step_by(0.05)).on_hover_text(tr("- 차갑게 / + 따뜻하게", "- cooler / + warmer")).changed();
                ui.end_row();
            });
            if ui.button(tr("보정 초기화", "Reset adjust")).clicked() {
                *a = Default::default();
                dirty = true;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong(t!("LUT 보관함 ({}개)", "LUT library ({})", names.len()));
                if ui.button(tr("LUT 불러오기 (.cube)", "Import LUT (.cube)")).clicked() {
                    if let Some(files) = rfd::FileDialog::new().add_filter("LUT", &["cube", "CUBE"]).pick_files() {
                        let (mut ok, mut errs) = (0, vec![]);
                        for f in files {
                            match self.luts.import(&f) {
                                Ok(_) => ok += 1,
                                Err(e) => errs.push(e),
                            }
                        }
                        self.status = if errs.is_empty() { t!("LUT {ok}개를 보관함에 넣었어요", "Added {ok} LUTs to the library") } else { t!("LUT {ok}개 추가, 실패: {}", "Added {ok} LUTs, failed: {}", errs.join(" / ")) };
                        dirty = true;
                    }
                }
            });
            ui.small(tr("불러온 LUT 는 프로그램 안(설정 폴더)에 복사해 두므로 원래 파일을 지워도 돼요.", "Imported LUTs are copied into the app (settings folder), so the original files can be deleted."));
            let mut remove = None;
            egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                for n in &names {
                    ui.horizontal(|ui| {
                        ui.label(n);
                        if ui.small_button(tr("삭제", "Delete")).clicked() {
                            remove = Some(n.clone());
                        }
                    });
                }
            });
            if let Some(n) = remove {
                self.luts.remove(&n);
                for sel in [&mut self.cfg.tech_lut, &mut self.cfg.look_lut] {
                    if sel.as_deref() == Some(n.as_str()) {
                        *sel = None;
                    }
                }
                dirty = true;
            }
            if let Some(e) = self.grade_err.as_ref().or(self.grader.error().as_ref()) {
                ui.colored_label(reject_c(), e);
            }
        });
        self.show_grade = open;
        if dirty {
            self.grade_dirty = true;
        }
    }

    fn shuttle(&mut self, dir: f64) {
        let s = self.vs.shuttle;
        self.vs.shuttle = if s == 0.0 || s.signum() != dir { dir } else { (s * 2.0).clamp(-16.0, 16.0) };
    }

    fn toggle_label(&mut self, t: &[usize], l: crate::model::Label) {
        let all = t.iter().all(|&i| self.items[i].marks.label == Some(l));
        self.edit_marks(t, |m| m.label = if all { None } else { Some(l) });
    }

    fn add_keyword(&mut self, t: &[usize], k: &str) {
        let k = k.trim().to_string();
        if k.is_empty() {
            return;
        }
        self.edit_marks(t, |m| {
            if !m.keywords.contains(&k) {
                m.keywords.push(k.clone());
            }
        });
        self.cfg.recent_keywords.retain(|x| x != &k);
        self.cfg.recent_keywords.insert(0, k);
        self.cfg.recent_keywords.truncate(12);
        self.store.save_config(&self.cfg);
    }

    /// 촬영 시각 간격으로 장면 번호 매기기(항목은 촬영 순 정렬 상태)
    fn compute_scenes(&mut self) {
        let gap = chrono::Duration::minutes(self.cfg.scene_gap_min.max(1) as i64);
        let mut s = 0usize;
        self.scenes = Vec::with_capacity(self.items.len());
        for (i, it) in self.items.iter().enumerate() {
            if i > 0 && it.captured - self.items[i - 1].captured >= gap {
                s += 1;
            }
            self.scenes.push(s);
        }
    }

    /// 한 프레임(또는 1초) 앞/뒤로
    fn step_frame(&mut self, dir: f64, second: bool) {
        let step = if second { 1.0 } else { self.cur_info().map(|i| i.frame_dur()).unwrap_or(1.0 / 30.0) };
        self.vs.shuttle = 0.0;
        self.vs.pos += dir * step;
        self.clamp_pos();
    }

    fn clamp_pos(&mut self) {
        if let Some(info) = self.cur_info() {
            let max = (info.duration - info.frame_dur()).max(0.0);
            self.vs.pos = self.vs.pos.clamp(0.0, max);
        }
    }

    fn cur_info(&self) -> Option<&VideoInfo> {
        match self.probes.get(&self.vs.path) {
            Some(Ok(i)) => Some(i),
            _ => None,
        }
    }

    fn toggle_move(&mut self, t: &[usize], slot: usize) {
        if self.cfg.favorites[slot].is_none() {
            self.status = t!("즐겨찾기 {}번 폴더가 비어 있어요. 왼쪽에서 지정하세요.", "Favorite folder {} is empty. Set it on the left.", slot + 1);
            return;
        }
        let all = t.iter().all(|&i| self.items[i].marks.move_to == Some(slot));
        self.edit_marks(t, |m| m.move_to = if all { None } else { Some(slot) });
    }

    fn toggle_copy(&mut self, t: &[usize], slot: usize) {
        if self.cfg.favorites[slot].is_none() {
            self.status = t!("즐겨찾기 {}번 폴더가 비어 있어요. 왼쪽에서 지정하세요.", "Favorite folder {} is empty. Set it on the left.", slot + 1);
            return;
        }
        let all = t.iter().all(|&i| self.items[i].marks.copy_to.contains(&slot));
        self.edit_marks(t, |m| {
            m.copy_to.retain(|&s| s != slot);
            if !all {
                m.copy_to.push(slot);
                m.copy_to.sort();
            }
        });
    }

    fn open_apply(&mut self) {
        // MP4/MOV 가 아닌 영상(MTS 등)은 스캔 때 해상도·fps·코덱을 못 읽었으니 필요할 때만 따로 읽는다
        if self.cfg.use_rule && apply::uses_tech_tags(&self.cfg.rename_rule) {
            for k in 0..self.items.len() {
                let it = &self.items[k];
                if !it.kind.is_video() || it.meta.width > 0 || !(it.marks.move_to.is_some() || !it.marks.copy_to.is_empty()) {
                    continue;
                }
                let info = match self.probes.get(&it.path) {
                    Some(Ok(v)) => Some(v.clone()),
                    Some(Err(_)) => None,
                    None if self.ffmpeg_ok => video::probe(&it.path).ok(),
                    None => None,
                };
                if let Some(v) = info {
                    let m = &mut self.items[k].meta;
                    (m.width, m.height, m.fps) = (v.width, v.height, v.fps);
                    m.codec = match v.codec.as_str() {
                        "h264" => "H264".into(),
                        "hevc" => "HEVC".into(),
                        "prores" => "ProRes".into(),
                        c => c.to_uppercase(),
                    };
                }
            }
        }
        let plan = apply::build_plan(
            &self.items,
            &PlanOptions {
                rule: self.cfg.use_rule.then_some(self.cfg.rename_rule.as_str()),
                favorites: &self.cfg.favorites,
                write_xmp: self.cfg.write_xmp,
            },
        );
        self.apply = ApplyStage::Review(plan);
    }

    fn pending_count(&self) -> usize {
        self.items.iter().filter(|i| i.marks.needs_apply(&i.saved_marks)).count()
    }

    // ───────────────────────── 화면 ─────────────────────────

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if let Some(l) = &self.logo {
                ui.add(egui::Image::new(l).fit_to_exact_size(Vec2::splat(22.0)));
            }
            ui.label(egui::RichText::new(tr("쎈스컬", "Sense Cull")).strong().size(15.0).color(crate::theme::text()));
            ui.add_space(6.0);
            let fname = self.folder.as_ref().and_then(|f| f.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| tr("열기", "open").into());
            let fname: String = if fname.chars().count() > 14 { format!("{}…", fname.chars().take(13).collect::<String>()) } else { fname };
            ui.menu_button(t!("폴더: {fname}", "Folder: {fname}"), |ui| self.folder_menu(ui)).response.on_hover_text(tr("폴더 열기 · 카드 가져오기 · 즐겨찾기 폴더 · 폴더 둘러보기", "Open folder · import from card · favorite folders · browse"));
            ui.add_space(8.0);
            let mut changed = false;
            changed |= toggle_chip(ui, &mut self.filters.hide_photos, tr("사진 숨김", "Hide photos"));
            changed |= toggle_chip(ui, &mut self.filters.hide_videos, tr("영상 숨김", "Hide videos"));
            changed |= toggle_chip(ui, &mut self.filters.hide_rejected, tr("탈락 숨김", "Hide rejects"));
            changed |= toggle_chip(ui, &mut self.filters.picks_only, tr("채택만", "Picks only"));
            egui::ComboBox::from_id_salt("minr")
                .width(78.0)
                .selected_text(if self.filters.min_rating == 0 { tr("별점 전체", "Any rating").to_string() } else { t!("{}★ 이상", "{}★ +", self.filters.min_rating) })
                .show_ui(ui, |ui| {
                    for r in 0..=5u8 {
                        let t = if r == 0 { tr("별점 전체", "Any rating").to_string() } else { t!("{r}★ 이상", "{r}★ +") };
                        changed |= ui.selectable_value(&mut self.filters.min_rating, r, t).changed();
                    }
                })
                .response
                .on_hover_text(tr("이 별점 이상만 보여요", "Show only this rating and above"));
            // 라벨
            let lt = self.filters.label.map(|l| l.name().to_string()).unwrap_or_else(|| tr("라벨 전체", "Any label").into());
            egui::ComboBox::from_id_salt("flabel").width(76.0).selected_text(lt).show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut self.filters.label, None, tr("라벨 전체", "Any label")).changed();
                for l in crate::model::Label::ALL {
                    changed |= ui.selectable_value(&mut self.filters.label, Some(l), l.name()).changed();
                }
            });
            // 장면 · 카메라 · 키워드 (있을 때만)
            let n_scenes = self.scenes.last().map(|n| n + 1).unwrap_or(0);
            if n_scenes > 1 {
                let st = self.filters.scene.map(|s| t!("장면 {}", "Scene {}", s + 1)).unwrap_or_else(|| t!("장면 전체 {n_scenes}", "All {n_scenes} scenes"));
                egui::ComboBox::from_id_salt("fscene")
                    .width(86.0)
                    .selected_text(st)
                    .show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut self.filters.scene, None, tr("장면 전체", "All scenes")).changed();
                        for sc in 0..n_scenes {
                            let first = self.scenes.iter().position(|&x| x == sc).map(|i| self.items[i].captured.format("%m-%d %H:%M").to_string()).unwrap_or_default();
                            let cnt = self.scenes.iter().filter(|&&x| x == sc).count();
                            changed |= ui.selectable_value(&mut self.filters.scene, Some(sc), t!("장면 {} · {first} · {cnt}개", "Scene {} · {first} · {cnt}", sc + 1)).changed();
                        }
                    })
                    .response
                    .on_hover_text(t!("촬영 간격이 {}분 이상 벌어지면 새 장면으로 나눠요 (옵션에서 바꿀 수 있어요)", "A gap of {} min or more starts a new scene (change in Options)", self.cfg.scene_gap_min));
            }
            let mut cams: Vec<String> = self.items.iter().map(|i| i.meta.model.clone()).filter(|m| !m.is_empty()).collect();
            cams.sort();
            cams.dedup();
            if cams.len() > 1 || self.filters.camera.is_some() {
                let ct = self.filters.camera.clone().unwrap_or_else(|| tr("카메라 전체", "All cameras").into());
                egui::ComboBox::from_id_salt("fcam").width(96.0).selected_text(ct).show_ui(ui, |ui| {
                    changed |= ui.selectable_value(&mut self.filters.camera, None, tr("카메라 전체", "All cameras")).changed();
                    for c in cams {
                        changed |= ui.selectable_value(&mut self.filters.camera, Some(c.clone()), c).changed();
                    }
                });
            }
            let mut kws: Vec<String> = self.items.iter().flat_map(|i| i.marks.keywords.iter().cloned()).collect();
            kws.sort();
            kws.dedup();
            if !kws.is_empty() || self.filters.keyword.is_some() {
                let kt = self.filters.keyword.clone().unwrap_or_else(|| tr("키워드 전체", "All keywords").into());
                egui::ComboBox::from_id_salt("fkw").width(90.0).selected_text(kt).show_ui(ui, |ui| {
                    changed |= ui.selectable_value(&mut self.filters.keyword, None, tr("키워드 전체", "All keywords")).changed();
                    for k in kws {
                        changed |= ui.selectable_value(&mut self.filters.keyword, Some(k.clone()), k).changed();
                    }
                });
            }
            if changed {
                self.rebuild_view();
                self.on_current_changed();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tr("옵션", "Options")).on_hover_text(tr("언어, 동작 방식, 안내 다시 보기", "Language, behavior, show the guide again")).clicked() {
                    self.show_options = !self.show_options;
                }
                if ui.button(tr("단축키", "Shortcuts")).on_hover_text(tr("손가락 위치가 보이는 단축키 표 (F1)", "Shortcut map with hand position (F1)")).clicked() {
                    self.show_help = !self.show_help;
                }
                ui.separator();
                let n = self.pending_count();
                let apply_btn = if n > 0 { crate::theme::primary(&t!("적용하기 {n}", "Apply {n}")) } else { egui::Button::new(tr("적용하기", "Apply")) };
                if ui
                    .add_enabled(n > 0, apply_btn)
                    .on_hover_text(tr("표시해 둔 별점·이름·이동·복사를 실제 파일에 적용해요. 실행 전에 목록을 먼저 보여 줘요. (Ctrl+Enter)", "Apply the marked ratings, names, moves and copies to the real files. You see the list before anything runs. (Ctrl+Enter)"))
                    .on_disabled_hover_text(tr("아직 표시한 게 없어요", "Nothing marked yet"))
                    .clicked()
                {
                    self.open_apply();
                }
                let n_seg = self.rough_rows().len();
                if ui.add(egui::Button::new(t!("러프컷 {n_seg}", "Rough cut {n_seg}")).selected(self.show_rough)).on_hover_text(tr("고른 구간(I/O)을 시퀀스에 들어갈 순서대로 보고 바꿔요", "See and reorder the picked ranges as they will appear in the sequence")).clicked() {
                    self.show_rough = !self.show_rough;
                }
                if ui
                    .add(egui::Button::new(egui::RichText::new(tr("내보내기", "Export")).strong()).selected(self.show_export))
                    .on_hover_text(tr("고른 파일을 XML 로 보내거나 폴더로 복사·이동해요. 대상·방법·폴더·이름을 한 창에서 정해요. (Ctrl+E)", "Send chosen files as XML, or copy / move them to a folder. Pick what, how, where and names in one window. (Ctrl+E)"))
                    .clicked()
                {
                    self.show_export = !self.show_export;
                    self.export_msg = None;
                }
                let lut_btn = egui::Button::new(tr("LUT · 보정", "LUT · Adjust")).selected(self.grade_active);
                if ui.add(lut_btn).on_hover_text(tr("모니터링용 LUT·노출·대비 (원본에는 적용 안 돼요)", "Monitoring LUT, exposure, contrast (never applied to files)")).clicked() {
                    self.show_grade = !self.show_grade;
                }
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(tr("되돌리기", "Undo"))).on_hover_text("Ctrl+Z").clicked() {
                    self.do_undo();
                }
            });
        });
        ui.add_space(4.0);
    }

    fn options_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_options;
        egui::Window::new(tr("옵션", "Options")).open(&mut open).resizable(false).collapsible(false).default_width(360.0).show(ctx, |ui| {
            ui.label(egui::RichText::new(tr("언어", "Language")).strong());
            ui.horizontal(|ui| {
                let mut lang = if crate::i18n::en() { "en" } else { "ko" };
                let before = lang;
                ui.selectable_value(&mut lang, "ko", "한국어");
                ui.selectable_value(&mut lang, "en", "English");
                if lang != before {
                    self.cfg.lang = lang.to_string();
                    crate::i18n::set_english(lang == "en");
                    self.store.save_config(&self.cfg);
                }
            });
            ui.separator();
            ui.label(egui::RichText::new(tr("화면 모드", "Appearance")).strong());
            ui.horizontal(|ui| {
                let before = self.cfg.theme.clone();
                ui.selectable_value(&mut self.cfg.theme, "dark".to_string(), tr("다크", "Dark"));
                ui.selectable_value(&mut self.cfg.theme, "light".to_string(), tr("라이트", "Light"));
                ui.selectable_value(&mut self.cfg.theme, "system".to_string(), tr("윈도우 설정 따르기", "Follow system"));
                if self.cfg.theme != before {
                    crate::theme::apply(ui.ctx(), &self.cfg.theme);
                    self.store.save_config(&self.cfg);
                }
            });
            ui.separator();
            ui.label(egui::RichText::new(tr("동작", "Behavior")).strong());
            ui.checkbox(&mut self.cfg.auto_advance, tr("별점·채택/탈락을 매기면 다음 파일로", "Go to the next file after rating / pick / reject"));
            ui.checkbox(&mut self.cfg.write_xmp, tr("적용할 때 별점을 XMP 사이드카(.xmp)로 기록 (라이트룸·브리지 호환)", "Write ratings to XMP sidecars (.xmp) on Apply (Lightroom / Bridge)"));
            ui.checkbox(&mut self.cfg.verify_copy, tr("복사 후 내용 검증 (원본과 한 번 더 비교, 안전하지만 느려요)", "Verify copies (compare with the original again; safer but slower)"));
            ui.checkbox(&mut self.cfg.xml_whole, tr("XML: 구간을 안 고른 채택 클립은 통째로 넣기", "XML: include whole picked clips that have no ranges"));
            ui.horizontal(|ui| {
                ui.label(tr("장면 나누기: 촬영 간격", "Split scenes at a gap of"));
                if ui.add(egui::DragValue::new(&mut self.cfg.scene_gap_min).range(1..=240).suffix(tr("분", " min"))).changed() {
                    self.compute_scenes();
                    self.rebuild_view();
                }
                ui.label(tr("이상", "or more"));
            });
            ui.separator();
            ui.label(egui::RichText::new(tr("안내", "Guide")).strong());
            if ui.button(tr("처음 안내 다시 보기", "Show the welcome guide again")).clicked() {
                self.show_welcome = true;
            }
            ui.add_space(6.0);
            ui.weak(t!("쎈스컬 {} · WSNS", "Sense Cull {} · WSNS", env!("CARGO_PKG_VERSION")));
            ui.weak(tr("설정과 표시는 앱 데이터 폴더에 저장되고, 촬영 폴더에는 '적용하기' 전까지 아무것도 쓰지 않아요.", "Settings and marks live in the app data folder. Nothing is written to your footage folders until you Apply."));
        });
        self.show_options = open;
    }

    /// 처음 실행 안내: 한 화면에 쓰는 순서를 보여 준다
    fn welcome_window(&mut self, ctx: &egui::Context) {
        if !self.show_welcome {
            return;
        }
        let mut close = false;
        egui::Window::new(tr("쎈스컬 사용 안내", "How Sense Cull works"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(520.0)
            .show(ctx, |ui| {
                if let Some(l) = &self.logo {
                    ui.horizontal(|ui| {
                        ui.add(egui::Image::new(l).fit_to_exact_size(Vec2::splat(40.0)));
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(tr("무거운 영상도 가볍게 훑고, 빠르게 골라요", "Skim heavy footage lightly, pick fast")).strong().size(16.0));
                            ui.label(egui::RichText::new(tr("원본은 '적용하기' 전까지 그대로예요.", "Your originals stay untouched until you Apply.")).color(crate::theme::text2()));
                        });
                    });
                }
                ui.add_space(8.0);
                let steps: [(&str, &str); 5] = [
                    (tr("폴더 열기", "Open a folder"), tr("위쪽 '폴더' 메뉴에서 폴더를 열어요. 왼쪽에 파일 목록이 나와요. 사진·영상이 촬영 시각 순으로 섞여 나와요.", "Open a folder from the 'Folder' menu at the top. The files are listed on the left. Photos and videos are listed together by capture time.")),
                    (tr("훑어보기", "Skim"), tr("좌우 방향키로 파일 이동. 영상은 타임라인을 끌거나 J K L 로 빨리 보고, Space 로 소리와 함께 재생해요.", "Left / right arrow keys move between files. Drag the timeline or use J K L to scan videos, Space plays with sound.")),
                    (tr("고르기", "Pick"), tr("1~5 별점, W 채택, S 탈락 (왼손만으로, F1 에 손가락 그림). Alt+숫자로 즐겨찾기 폴더에 이동, Ctrl+Alt+숫자로 복사를 표시해요.", "1–5 rating, W pick, S reject (left hand only, finger map on F1). Alt+number marks a move to a favorite folder, Ctrl+Alt+number a copy.")),
                    (tr("구간 찍기", "Mark ranges"), tr("영상에서 Q(시작)·E(끝)로 쓸 구간을, R 로 마커를 찍어요. A·D 로 이전·다음 파일.", "In a video, mark usable ranges with Q (in) and E (out), and markers with R. A and D for previous / next file.")),
                    (tr("적용 · 내보내기", "Apply · export"), tr("'적용하기'에서 목록을 확인하고 실행해요. '내보내기'에서 XML·복사·이동을 한 번에 골라요.", "Review the list in 'Apply' and run it. 'Export' does XML, copy and move in one place.")),
                ];
                egui::Grid::new("welcome").striped(false).num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                    for (k, (title, body)) in steps.iter().enumerate() {
                        crate::theme::step_no(ui, k + 1);
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(*title).strong());
                            ui.add(egui::Label::new(egui::RichText::new(*body).color(crate::theme::text2())).wrap());
                        });
                        ui.end_row();
                    }
                });
                ui.add_space(8.0);
                ui.label(egui::RichText::new(tr("버튼에 마우스를 올리면 설명이 나와요. 단축키 전체는 '도움말'에 있어요.", "Hover over any button for a hint. All shortcuts are under 'Help'.")).color(crate::theme::text2()));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(crate::theme::primary(tr("시작하기", "Get started"))).clicked() {
                        close = true;
                    }
                    if self.folder.is_none() && ui.button(tr("폴더 열기", "Open folder")).clicked() {
                        close = true;
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.open_folder(d);
                        }
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            close = true;
        }
        if close {
            self.show_welcome = false;
            self.cfg.seen_welcome = true;
            self.store.save_config(&self.cfg);
        }
    }

    /// 왼쪽: 지금 폴더의 파일 목록과 표시 상태(별점·채택/탈락·라벨·구간·보낼 곳)
    fn left_panel(&mut self, ui: &mut egui::Ui) {
        #[allow(non_snake_case)]
        let (TEXT, TEXT2) = (crate::theme::text(), crate::theme::text2());
        let Some(folder) = self.folder.clone() else {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(tr("폴더를 열면 파일 목록이 여기에 나와요.", "Open a folder to see its files here.")).color(TEXT2));
            if ui.add(crate::theme::primary(tr("폴더 열기", "Open folder"))).clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.open_folder(d);
                }
            }
            return;
        };
        let name = folder.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| folder.display().to_string());
        ui.add_space(4.0);
        ui.add(egui::Label::new(egui::RichText::new(name).strong().size(14.0).color(TEXT)).truncate()).on_hover_text(folder.display().to_string());
        let picks = self.view.iter().filter(|&&i| self.items[i].marks.flag == Flag::Pick).count();
        let rejects = self.view.iter().filter(|&&i| self.items[i].marks.flag == Flag::Reject).count();
        let ranged = self.view.iter().filter(|&&i| !self.items[i].marks.ranges.is_empty()).count();
        ui.label(egui::RichText::new(t!("{}개 · 채택 {picks} · 탈락 {rejects} · 구간 {ranged}", "{} files · {picks} picked · {rejects} rejected · {ranged} with ranges", self.view.len())).size(12.0).color(TEXT2));
        ui.add_space(4.0);
        ui.separator();
        let scroll_to = std::mem::take(&mut self.scroll_list);
        let row_h = 30.0;
        let mut clicked: Option<(usize, Modifiers)> = None;
        let mut sa = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if scroll_to {
            // 지금 파일이 보이도록(가운데쯤)
            let h = ui.available_height();
            sa = sa.vertical_scroll_offset((self.cur as f32 * (row_h + ui.spacing().item_spacing.y) - h / 2.0 + row_h).max(0.0));
        }
        sa.show_rows(ui, row_h, self.view.len(), |ui, range| {
            for pos in range {
                let i = self.view[pos];
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
                let it = &self.items[i];
                let m = &it.marks;
                let p = ui.painter();
                let is_cur = pos == self.cur;
                if is_cur {
                    p.rect_filled(rect, 6.0, crate::theme::brand_soft());
                    p.rect_stroke(rect, 6.0, Stroke::new(1.0, crate::theme::brand_line()), egui::StrokeKind::Inside);
                } else if self.selected.contains(&i) {
                    p.rect_filled(rect, 6.0, crate::theme::raised());
                } else if resp.hovered() {
                    p.rect_filled(rect, 6.0, crate::theme::hover());
                }
                // 종류 아이콘
                let ic = Pos2::new(rect.left() + 12.0, rect.center().y);
                if it.kind.is_video() {
                    p.add(egui::Shape::convex_polygon(vec![ic + Vec2::new(-4.0, -5.0), ic + Vec2::new(5.0, 0.0), ic + Vec2::new(-4.0, 5.0)], copy_c(), Stroke::NONE));
                } else {
                    p.rect_stroke(Rect::from_center_size(ic, Vec2::splat(9.0)), 2.0, Stroke::new(1.3, TEXT2), egui::StrokeKind::Inside);
                }
                // 오른쪽 상태(오른쪽부터)
                let mut x = rect.right() - 6.0;
                let font = egui::FontId::proportional(12.0);
                let put = |p: &egui::Painter, s: String, c: Color32, x: &mut f32| {
                    let r = p.text(Pos2::new(*x, rect.center().y), egui::Align2::RIGHT_CENTER, s, font.clone(), c);
                    *x = r.left() - 6.0;
                };
                match m.flag {
                    Flag::Pick => {
                        let b = Rect::from_min_size(Pos2::new(x - 18.0, rect.center().y - 9.0), Vec2::splat(18.0));
                        p.rect_filled(b, 5.0, pick_c());
                        p.text(b.center(), egui::Align2::CENTER_CENTER, "P", egui::FontId::proportional(11.5), Color32::BLACK);
                        x = b.left() - 6.0;
                    }
                    Flag::Reject => {
                        let b = Rect::from_min_size(Pos2::new(x - 18.0, rect.center().y - 9.0), Vec2::splat(18.0));
                        p.rect_filled(b, 5.0, reject_c());
                        p.text(b.center(), egui::Align2::CENTER_CENTER, "X", egui::FontId::proportional(11.5), Color32::WHITE);
                        x = b.left() - 6.0;
                    }
                    Flag::None => x -= 24.0,
                }
                if m.rating > 0 {
                    put(p, format!("★{}", m.rating), star_c(), &mut x);
                }
                if let Some(l) = m.label {
                    let [r, g, b] = l.rgb();
                    p.circle_filled(Pos2::new(x - 5.0, rect.center().y), 5.0, Color32::from_rgb(r, g, b));
                    x -= 16.0;
                }
                if !m.ranges.is_empty() {
                    put(p, t!("구간{}", "IO{}", m.ranges.len()), accent(), &mut x);
                }
                if m.move_to.is_some() {
                    put(p, t!("이동{}", "mv{}", m.move_to.unwrap() + 1), move_c(), &mut x);
                }
                if !m.copy_to.is_empty() {
                    put(p, t!("복사{}", "cp{}", m.copy_to.iter().map(|s| (s + 1).to_string()).collect::<Vec<_>>().join(",")), copy_c(), &mut x);
                }
                // 파일 이름(남은 폭에 맞춰 자르기)
                let name_left = rect.left() + 24.0;
                let avail = (x - name_left).max(20.0);
                let col = if m.flag == Flag::Reject { crate::theme::text3() } else if is_cur { TEXT } else { crate::theme::text() };
                let full = it.file_name();
                let mut shown = full.clone();
                let galley = |s: &str| ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), egui::FontId::proportional(13.0), col));
                let mut g = galley(&shown);
                while g.size().x > avail && shown.chars().count() > 3 {
                    let n = shown.chars().count();
                    shown = full.chars().take(n.saturating_sub(2)).collect::<String>();
                    let cut: String = shown.chars().take(shown.chars().count().saturating_sub(1)).collect();
                    shown = format!("{cut}…");
                    g = galley(&shown);
                    if shown.chars().count() <= 4 {
                        break;
                    }
                }
                ui.painter().galley(Pos2::new(name_left, rect.center().y - g.size().y / 2.0), g, col);
                if is_cur && scroll_to {
                    ui.scroll_to_rect(rect, Some(egui::Align::Center));
                }
                let resp = resp.on_hover_text(format!("{full}\n{}", self.items[i].captured.format("%Y-%m-%d %H:%M:%S")));
                if resp.clicked() {
                    clicked = Some((pos, ui.input(|i| i.modifiers)));
                }
            }
        });
        if let Some((pos, m)) = clicked {
            self.click_item(pos, m);
        }
    }

    /// 목록·썸네일 클릭: Ctrl 은 하나씩 더하기, Shift 는 범위, 그냥은 하나만
    fn click_item(&mut self, pos: usize, m: Modifiers) {
        let i = self.view[pos];
        if m.command {
            if self.selected.is_empty() {
                if let Some(c) = self.cur_item() {
                    self.selected.insert(c);
                }
            }
            if !self.selected.remove(&i) {
                self.selected.insert(i);
            }
            self.anchor = Some(pos);
        } else if m.shift {
            let a = self.anchor.unwrap_or(self.cur);
            let (lo, hi) = (a.min(pos), a.max(pos));
            self.selected = self.view[lo..=hi].iter().copied().collect();
        } else {
            self.selected.clear();
            self.anchor = Some(pos);
        }
        self.go(pos);
    }

    /// 위쪽 '폴더' 메뉴: 폴더 열기, 카드 가져오기, 즐겨찾기(보낼 곳) 관리, 폴더 둘러보기
    fn folder_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(340.0);
        let before = self.folder.clone();
        ui.horizontal(|ui| {
            if ui.add(crate::theme::primary(tr("폴더 열기…", "Open folder…"))).clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.open_folder(d);
                }
            }
            if ui.checkbox(&mut self.cfg.recursive, tr("하위 폴더 포함", "Include subfolders")).changed() {
                if let Some(f) = self.folder.clone() {
                    self.open_folder(f);
                }
            }
        });
        if ui.button(tr("카드 가져오기…", "Import from card…")).on_hover_text(tr("SD 카드의 사진·영상을 날짜 폴더로 복사하고, 백업까지 한 번에 해요", "Copy photos and videos from an SD card into date folders, with a backup, in one go")).clicked() {
            self.import.open = true;
            self.import.cards_checked = false;
            ui.close();
        }
        ui.separator();
        ui.strong(tr("즐겨찾기 폴더 (보낼 곳)", "Favorite folders (send to)"));
        ui.small(tr("Alt+번호 이동 · Ctrl+Alt+번호 복사 · 오른쪽 '보낼 곳'에서도 눌러요", "Alt+number move · Ctrl+Alt+number copy · also on the right under 'Send to'"));
        for slot in 0..9 {
            let Some(path) = self.cfg.favorites[slot].clone() else { continue };
            ui.horizontal(|ui| {
                ui.monospace(format!("{}", slot + 1));
                let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                ui.add(egui::Label::new(name).truncate()).on_hover_text(path.display().to_string());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("x").on_hover_text(tr("지정 해제", "Clear")).clicked() {
                        self.cfg.favorites[slot] = None;
                        self.store.save_config(&self.cfg);
                    }
                    if ui.small_button(tr("변경", "Change")).clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.cfg.favorites[slot] = Some(d);
                            self.store.save_config(&self.cfg);
                        }
                    }
                });
            });
        }
        if let Some(empty) = (0..9).find(|&s| self.cfg.favorites[s].is_none()) {
            if ui.button(t!("+ 폴더 추가 ({}번)", "+ Add folder (#{})", empty + 1)).on_hover_text(tr("자주 보내는 폴더(셀렉, 백업 등)를 지정해요. 아래 폴더 둘러보기에서 오른쪽 클릭으로도 돼요.", "Set a folder you send to often (selects, backup…). You can also right-click a folder below.")).clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.cfg.favorites[empty] = Some(d);
                    self.store.save_config(&self.cfg);
                }
            }
        }
        ui.separator();
        ui.strong(tr("폴더 둘러보기", "Browse folders"));
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for root in roots() {
                self.tree_node(ui, &root, 0);
            }
        });
        if self.folder != before {
            ui.close();
        }
    }

    fn tree_node(&mut self, ui: &mut egui::Ui, dir: &Path, depth: usize) {
        let open = self.tree_open.contains(dir);
        let name = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string());
        let is_cur = self.folder.as_deref() == Some(dir);
        let mut open_folder = None;
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 12.0);
            if ui.small_button(if open { "-" } else { "+" }).clicked() {
                if open {
                    self.tree_open.remove(dir);
                } else {
                    self.tree_open.insert(dir.to_path_buf());
                    self.tree_cache.remove(dir);
                }
            }
            let r = ui.selectable_label(is_cur, name);
            if r.clicked() {
                open_folder = Some(dir.to_path_buf());
            }
            r.context_menu(|ui| {
                for s in 0..9 {
                    if ui.button(t!("즐겨찾기 {}번으로 지정", "Set as favorite {}", s + 1)).clicked() {
                        self.cfg.favorites[s] = Some(dir.to_path_buf());
                        self.store.save_config(&self.cfg);
                        ui.close();
                    }
                }
            });
        });
        if let Some(d) = open_folder {
            self.open_folder(d);
        }
        if open {
            let kids = self.tree_cache.entry(dir.to_path_buf()).or_insert_with(|| list_subdirs(dir)).clone();
            for k in kids {
                self.tree_node(ui, &k, depth + 1);
            }
        }
    }

    fn right_panel(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.cur_item() else {
            ui.label(tr("파일 없음", "No file"));
            return;
        };
        if self.selected.len() > 1 {
            ui.colored_label(accent(), t!("{}개 선택됨 — 단축키가 모두에 적용돼요", "{} selected. Shortcuts apply to all of them", self.selected.len()));
            ui.separator();
        }
        let it = self.items[i].clone();
        ui.add(egui::Label::new(egui::RichText::new(it.file_name()).size(16.0).strong()).truncate());
        let mut sub = vec![it.kind.label().to_string(), it.captured.format("%Y-%m-%d %H:%M").to_string()];
        let cam = it.meta.camera_full();
        if !cam.is_empty() {
            sub.push(cam);
        }
        ui.add(egui::Label::new(egui::RichText::new(sub.join(" · ")).color(crate::theme::text2())).truncate());
        ui.add_space(4.0);
        section(ui, tr("고르기", "Pick"), tr("1~5 별점 · W 채택 · S 탈락", "1-5 rating · W pick · S reject"));
        // 별점
        ui.horizontal(|ui| {
            for r in 1..=5u8 {
                let on = it.marks.rating >= r;
                if ui.add(egui::Button::new(egui::RichText::new("★").size(20.0).color(if on { star_c() } else { crate::theme::text3() })).frame(false)).clicked() {
                    let t = self.targets();
                    let nr = if it.marks.rating == r { 0 } else { r };
                    self.edit_marks(&t, |m| m.rating = nr);
                    self.after_mark();
                }
            }
        });
        ui.horizontal(|ui| {
            let t = self.targets();
            if ui.add(egui::Button::new(egui::RichText::new(tr("채택 W", "Pick W")).color(pick_c())).selected(it.marks.flag == Flag::Pick)).clicked() {
                let nf = if it.marks.flag == Flag::Pick { Flag::None } else { Flag::Pick };
                self.edit_marks(&t, |m| m.flag = nf);
                self.after_mark();
            }
            if ui.add(egui::Button::new(egui::RichText::new(tr("탈락 S", "Reject S")).color(reject_c())).selected(it.marks.flag == Flag::Reject)).clicked() {
                let nf = if it.marks.flag == Flag::Reject { Flag::None } else { Flag::Reject };
                self.edit_marks(&t, |m| m.flag = nf);
                self.after_mark();
            }
        });
        // 색 라벨
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr("라벨", "Label")).color(crate::theme::text2()));
            let cur = self.items[i].marks.label;
            for l in crate::model::Label::ALL {
                let [r, g, b] = l.rgb();
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                let on = cur == Some(l);
                ui.painter().circle_filled(rect.center(), if on { 9.0 } else { 7.0 }, Color32::from_rgb(r, g, b));
                if on {
                    ui.painter().circle_stroke(rect.center(), 10.5, Stroke::new(1.5, crate::theme::text()));
                }
                let tip = if l.key().is_empty() { l.name().to_string() } else { format!("{} ({})", l.name(), l.key()) };
                if resp.on_hover_text(tip).clicked() {
                    let t = self.targets();
                    self.toggle_label(&t, l);
                }
            }
        });
        // 키워드
        section(ui, tr("키워드", "Keywords"), tr("XML 에서 프리미어 빈(bin)으로 나뉘어요", "Become Premiere bins in the XML"));
        let kws = self.items[i].marks.keywords.clone();
        ui.horizontal_wrapped(|ui| {
            for k in &kws {
                let r = ui.add(egui::Button::new(egui::RichText::new(format!("{k}  ×")).color(crate::theme::text())).fill(crate::theme::brand_soft()).corner_radius(egui::CornerRadius::same(127)));
                if r.on_hover_text(tr("눌러서 빼기", "Click to remove")).clicked() {
                    let t = self.targets();
                    let k = k.clone();
                    self.edit_marks(&t, |m| m.keywords.retain(|x| x != &k));
                }
            }
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.kw_buf).hint_text(tr("키워드 입력 후 Enter", "Type a keyword, Enter")).desired_width(ui.available_width()));
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                let t = self.targets();
                let k = std::mem::take(&mut self.kw_buf);
                for part in k.split(',') {
                    self.add_keyword(&t, part);
                }
            }
        });
        let recent: Vec<String> = self.cfg.recent_keywords.iter().filter(|k| !kws.contains(k)).take(8).cloned().collect();
        if !recent.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for k in recent {
                    if crate::theme::chip(ui, false, &format!("+ {k}")).clicked() {
                        let t = self.targets();
                        self.add_keyword(&t, &k);
                    }
                }
            });
        }
        // 보낼 곳: 지정한 즐겨찾기 폴더를 여기서도 바로 누를 수 있게
        let favs: Vec<(usize, String)> = (0..9).filter(|&s| self.cfg.favorites[s].is_some()).map(|s| (s, fav_name(&self.cfg, s))).collect();
        section(ui, tr("보낼 곳", "Send to"), tr("Alt+번호 이동 · Ctrl+Alt+번호 복사", "Alt+num move · Ctrl+Alt+num copy"));
        if favs.is_empty() {
            ui.label(egui::RichText::new(tr("왼쪽 '즐겨찾기 폴더'에서 폴더를 지정하면 여기서 바로 보낼 수 있어요.", "Set a favorite folder on the left to send files from here.")).small().color(crate::theme::text2()));
        }
        let cur = self.items[i].marks.clone();
        for (slot, name) in favs {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("{}", slot + 1)).monospace().color(crate::theme::text2()));
                ui.add(egui::Label::new(name).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let t = self.targets();
                    if ui.add(egui::Button::new(egui::RichText::new(tr("복사", "Copy")).color(copy_c())).selected(cur.copy_to.contains(&slot))).on_hover_text(t!("Ctrl+Alt+{}", "Ctrl+Alt+{}", slot + 1)).clicked() {
                        self.toggle_copy(&t, slot);
                    }
                    if ui.add(egui::Button::new(egui::RichText::new(tr("이동", "Move")).color(move_c())).selected(cur.move_to == Some(slot))).on_hover_text(t!("Alt+{}", "Alt+{}", slot + 1)).clicked() {
                        self.toggle_move(&t, slot);
                    }
                });
            });
        }

        // 이름 바꾸기
        section(ui, tr("이름 바꾸기", "Rename"), "F2");
        if self.rename_for != Some(i) {
            self.rename_for = Some(i);
            self.rename_buf = it.marks.new_stem.clone().unwrap_or_else(|| it.stem());
        }
        let ext = it.ext();
        let mut commit = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.rename_buf).desired_width(ui.available_width() - 50.0));
            ui.label(format!(".{ext}"));
            if self.focus_rename {
                r.request_focus();
                self.focus_rename = false;
            }
            if r.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.rename_buf = it.marks.new_stem.clone().unwrap_or_else(|| it.stem());
                } else {
                    commit = true;
                }
            }
        });
        if commit {
            let s = apply::sanitize(&self.rename_buf);
            let ns = if s.is_empty() || s == it.stem() { None } else { Some(s) };
            if ns != it.marks.new_stem {
                self.edit_marks(&[i], |m| m.new_stem = ns.clone());
            }
            self.rename_buf = self.items[i].marks.new_stem.clone().unwrap_or_else(|| it.stem());
        }
        ui.small(tr("실제 이름은 '적용하기'에서 바뀌어요. 내보낼 때 규칙 이름도 쓸 수 있어요.", "The file is renamed when you Apply. You can also use a naming rule on export."));

        if it.kind.is_video() {
            // 오디오 피크(클리핑) 경고
            let dur = self.probes.get(&it.path).and_then(|r| r.as_ref().ok()).map(|v| v.duration).unwrap_or(0.0);
            if let (Some(Ok(p)), true) = (self.waves.get(&it.path), dur > 0.0) {
                let regs = crate::audio::clip_regions(p);
                if !regs.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::new().fill(Color32::from_rgba_unmultiplied(235, 87, 87, 28)).corner_radius(8).inner_margin(8).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new(t!("소리 찢어짐 의심 {}곳", "Possible audio clipping: {}", regs.len())).strong().color(reject_c()))
                            .on_hover_text(tr("소리가 최대치(0dBFS 근처)에 닿은 곳이에요. 파형에 빨간색으로 표시돼요. 인터뷰라면 확인해 보세요.", "Audio hits full scale (near 0 dBFS) here, shown in red on the waveform. Worth checking for interviews."));
                        ui.horizontal_wrapped(|ui| {
                            for (a, _) in regs.iter().take(12) {
                                if ui.small_button(fmt_time(a * dur)).clicked() {
                                    self.vs.pos = (a * dur - 1.0).max(0.0);
                                    self.vs.shuttle = 0.0;
                                }
                            }
                        });
                    });
                }
            }
            self.ranges_panel(ui, i);
        }
        // 예약된 작업
        section(ui, tr("예약된 작업", "Pending"), tr("'적용하기'에서 실행", "runs on Apply"));
        let m = self.items[i].marks.clone();
        if !m.has_file_ops() && !m.xmp_differs(&it.saved_marks) {
            ui.weak(tr("없음", "None"));
        }
        if m.xmp_differs(&it.saved_marks) {
            ui.label(tr("• 별점·플래그·라벨·키워드를 XMP 사이드카에 기록", "• Write rating, flag, label, keywords to XMP sidecar"));
        }
        if let Some(n) = &m.new_stem {
            ui.horizontal(|ui| {
                ui.label(t!("• 이름 → {n}.{ext}", "• Rename → {n}.{ext}"));
                if ui.small_button("x").clicked() {
                    self.edit_marks(&[i], |m| m.new_stem = None);
                }
            });
        }
        if let Some(s) = m.move_to {
            ui.horizontal(|ui| {
                ui.colored_label(move_c(), t!("• 이동 → {} {}", "• Move → {} {}", s + 1, fav_name(&self.cfg, s)));
                if ui.small_button("x").clicked() {
                    self.edit_marks(&[i], |m| m.move_to = None);
                }
            });
        }
        for &s in &m.copy_to {
            ui.horizontal(|ui| {
                ui.colored_label(copy_c(), t!("• 복사 → {} {}", "• Copy → {} {}", s + 1, fav_name(&self.cfg, s)));
                if ui.small_button("x").clicked() {
                    self.edit_marks(&[i], |m| m.copy_to.retain(|&x| x != s));
                }
            });
        }
        ui.add_space(6.0);
        egui::CollapsingHeader::new(egui::RichText::new(tr("파일 정보", "File info")).strong()).default_open(true).show(ui, |ui| {
            egui::Grid::new("info").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
                ui.label(tr("종류", "Type"));
                ui.label(it.kind.label());
                ui.end_row();
                ui.label(tr("크기", "Size"));
                ui.label(human_size(it.size));
                ui.end_row();
                ui.label(tr("촬영", "Captured"));
                ui.label(format!("{}{}", it.captured.format("%Y-%m-%d %H:%M:%S"), if it.captured_from_exif { "" } else { tr(" (수정 시각)", " (modified time)") }))
                    .on_hover_text(if it.captured_from_exif { tr("카메라가 기록한 촬영 시각", "Capture time recorded by the camera") } else { tr("파일에 촬영 시각이 없어 수정 시각을 썼어요", "No capture time in the file, so the modified time is used") });
                ui.end_row();
                let cam = it.meta.camera_full();
                if !cam.is_empty() {
                    ui.label(tr("카메라", "Camera"));
                    ui.label(cam);
                    ui.end_row();
                }
                if !it.meta.lens.is_empty() {
                    ui.label(tr("렌즈", "Lens"));
                    ui.add(egui::Label::new(&it.meta.lens).truncate());
                    ui.end_row();
                }
                let ex = it.meta.exposure_line();
                if !ex.is_empty() {
                    ui.label(tr("노출", "Exposure"));
                    ui.label(ex);
                    ui.end_row();
                }
                ui.label(tr("폴더", "Folder"));
                ui.add(egui::Label::new(it.path.parent().map(|p| p.display().to_string()).unwrap_or_default()).truncate());
                ui.end_row();
                if it.kind.is_video() {
                    match self.probes.get(&it.path) {
                        Some(Ok(v)) => {
                            ui.label(tr("코덱", "Codec"));
                            ui.label(format!("{} {}", v.codec, v.profile));
                            ui.end_row();
                            ui.label(tr("픽셀", "Pixels"));
                            ui.label(&v.pix_fmt);
                            ui.end_row();
                            ui.label(tr("해상도", "Resolution"));
                            ui.label(format!("{}×{} · {:.3} fps", v.width, v.height, v.fps));
                            ui.end_row();
                            if let Some(tc) = it.meta.timecode {
                            ui.label(tr("타임코드", "Timecode"));
                            ui.label(tc.string(0)).on_hover_text(tr("카메라가 기록한 첫 프레임 타임코드. XML 에도 들어가요.", "First-frame timecode recorded by the camera. Also written to the XML."));
                            ui.end_row();
                        }
                        ui.label(tr("길이", "Duration"));
                            ui.label(fmt_time(v.duration));
                            ui.end_row();
                            if let Some(ct) = &v.creation_time {
                                ui.label(tr("기록 시각", "Recorded"));
                                ui.label(ct.replace('T', " ").trim_end_matches('Z').split('.').next().unwrap_or("").to_string() + " (UTC)");
                                ui.end_row();
                            }
                            if v.bit_rate > 0 {
                                ui.label(tr("비트레이트", "Bit rate"));
                                ui.label(format!("{:.0} Mbps", v.bit_rate as f64 / 1e6));
                                ui.end_row();
                            }
                        }
                        Some(Err(e)) => {
                            ui.label(tr("오류", "Error"));
                            ui.colored_label(reject_c(), e);
                            ui.end_row();
                        }
                        None => {
                            ui.label(tr("정보", "Info"));
                            ui.label(tr("읽는 중…", "Reading…"));
                            ui.end_row();
                        }
                    }
                }
            });
            if let Some(Ok(v)) = self.probes.get(&it.path) {
                if v.codec == "h264" && v.pix_fmt.contains("422") {
                    ui.small(tr("H.264 4:2:2 는 GPU 디코딩이 안 돼 CPU 로 읽어요. 드래그 중엔 키프레임만 보여 줘요.", "H.264 4:2:2 can't be decoded on the GPU, so it is read on the CPU. While dragging only keyframes are shown."));
                }
            }
        });
    }

    fn thumb_strip(&mut self, ui: &mut egui::Ui) {
        let h = 96.0;
        let w = h * 16.0 / 9.0;
        let scroll_to = std::mem::take(&mut self.scroll_strip);
        let mut clicked: Option<(usize, Modifiers)> = None;
        egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                let multi_scene = self.scenes.last().is_some_and(|&n| n > 0);
                for (pos, &i) in self.view.iter().enumerate() {
                    // 장면이 바뀌는 곳에 구분선 + 장면 번호
                    let sc = self.scenes.get(i).copied().unwrap_or(0);
                    let new_scene = pos == 0 || self.view.get(pos - 1).is_some_and(|&pi| self.scenes.get(pi).copied().unwrap_or(0) != sc);
                    if multi_scene && new_scene {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(30.0, h + 18.0), Sense::hover());
                        if ui.is_rect_visible(r) {
                            let p = ui.painter_at(r);
                            p.line_segment([Pos2::new(r.center().x, r.top() + 4.0), Pos2::new(r.center().x, r.bottom() - 4.0)], Stroke::new(2.0, crate::theme::brand()));
                            p.rect_filled(Rect::from_center_size(r.center(), Vec2::new(24.0, 34.0)), 6.0, crate::theme::BRAND_DEEP);
                            p.text(r.center() - Vec2::new(0.0, 7.0), egui::Align2::CENTER_CENTER, tr("장면", "Sc"), egui::FontId::proportional(9.5), Color32::WHITE);
                            p.text(r.center() + Vec2::new(0.0, 7.0), egui::Align2::CENTER_CENTER, format!("{}", sc + 1), egui::FontId::proportional(13.0), Color32::WHITE);
                        }
                    }
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h + 18.0), Sense::click());
                    if scroll_to && pos == self.cur {
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                    }
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let it = &self.items[i];
                    if !self.thumbs.contains_key(&it.path) && (self.ffmpeg_ok || !it.kind.is_video()) && self.thumb_req.insert(it.path.clone()) {
                        self.loader.back(Job::Thumb { path: it.path.clone(), kind: it.kind }, false);
                    }
                    let p = ui.painter_at(rect);
                    let img_rect = Rect::from_min_size(rect.min, Vec2::new(w, h));
                    p.rect_filled(img_rect, 3.0, Color32::from_gray(30));
                    if let Some(t) = self.thumbs.get(&it.path) {
                        let r = fit(t.size_vec2(), img_rect.shrink(2.0));
                        p.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), if it.marks.flag == Flag::Reject { Color32::from_gray(90) } else { Color32::WHITE });
                    } else {
                        p.text(img_rect.center(), egui::Align2::CENTER_CENTER, it.kind.label(), egui::FontId::proportional(12.0), Color32::GRAY);
                    }
                    // 테두리: 현재 > 선택 > 플래그
                    let stroke = if pos == self.cur {
                        Stroke::new(3.0, accent())
                    } else if self.selected.contains(&i) {
                        Stroke::new(2.0, Color32::from_rgb(200, 200, 255))
                    } else {
                        match it.marks.flag {
                            Flag::Pick => Stroke::new(2.0, pick_c()),
                            Flag::Reject => Stroke::new(2.0, reject_c()),
                            Flag::None => Stroke::new(1.0, Color32::from_gray(60)),
                        }
                    };
                    p.rect_stroke(img_rect, 3.0, stroke, egui::StrokeKind::Inside);
                    if let Some(l) = it.marks.label {
                        let [r, g, b] = l.rgb();
                        p.rect_filled(Rect::from_min_max(Pos2::new(img_rect.left() + 3.0, img_rect.bottom() - 7.0), Pos2::new(img_rect.right() - 3.0, img_rect.bottom() - 3.0)), 2.0, Color32::from_rgb(r, g, b));
                    }
                    // 뱃지
                    let mut badges = String::new();
                    if it.kind.is_video() {
                        badges.push_str("▶ ");
                    }
                    if it.marks.move_to.is_some() {
                        badges.push_str(tr("이동 ", "Move "));
                    }
                    if !it.marks.copy_to.is_empty() {
                        badges.push_str(tr("복사 ", "Copy "));
                    }
                    if it.marks.new_stem.is_some() {
                        badges.push_str(tr("이름", "Name"));
                    }
                    if !badges.is_empty() {
                        p.text(img_rect.left_top() + Vec2::new(5.0, 4.0), egui::Align2::LEFT_TOP, badges, egui::FontId::proportional(12.0), Color32::WHITE);
                    }
                    if it.marks.flag != Flag::None {
                        let (c, s) = if it.marks.flag == Flag::Pick { (Color32::from_rgb(60, 196, 140), "P") } else { (Color32::from_rgb(239, 68, 68), "X") };
                        p.text(img_rect.right_top() + Vec2::new(-6.0, 4.0), egui::Align2::RIGHT_TOP, s, egui::FontId::proportional(13.0), c);
                    }
                    let stars = "★".repeat(it.marks.rating as usize);
                    p.text(Pos2::new(rect.left() + 3.0, rect.bottom() - 9.0), egui::Align2::LEFT_CENTER, stars, egui::FontId::proportional(11.0), star_c());
                    p.text(Pos2::new(rect.right() - 3.0, rect.bottom() - 9.0), egui::Align2::RIGHT_CENTER, truncate(&it.file_name(), 14), egui::FontId::proportional(10.0), crate::theme::text2());
                    if resp.clicked() {
                        clicked = Some((pos, ui.input(|i| i.modifiers)));
                    }
                }
            });
        });
        if let Some((pos, m)) = clicked {
            self.click_item(pos, m);
            self.scroll_strip = false;
        }
    }

    fn center(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.cur_item() else {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.35);
                if self.folder.is_none() {
                    if let Some(l) = &self.logo {
                        ui.add(egui::Image::new(l).fit_to_exact_size(Vec2::splat(56.0)));
                    }
                    ui.label(egui::RichText::new(tr("촬영 폴더를 열어 시작해요", "Open a footage folder to start")).size(16.0).strong());
                    ui.label(egui::RichText::new(tr("사진·영상을 빠르게 훑고 고른 다음, 한 번에 정리해요", "Skim photos and videos, pick, then organize in one go")).color(crate::theme::text2()));
                    ui.add_space(8.0);
                    if ui.add(crate::theme::primary(tr("폴더 열기", "Open folder"))).clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.open_folder(d);
                        }
                    }
                } else {
                    ui.label(egui::RichText::new(tr("표시할 파일이 없어요", "No files to show")).size(15.0).strong());
                    ui.label(egui::RichText::new(tr("위쪽 필터를 확인해 보세요", "Check the filters at the top")).color(crate::theme::text2()));
                }
            });
            return;
        };
        let it = self.items[i].clone();
        let ppp = ui.ctx().pixels_per_point();
        if it.kind.is_video() {
            self.center_video(ui, &it, ppp);
        } else {
            let avail = ui.available_rect_before_wrap();
            let want = ((avail.width().max(avail.height()) * ppp) as u32).clamp(1024, 3840);
            let tex = self.previews.get(&it.path).map(|(_, t)| t.clone());
            if tex.is_none() && !self.preview_req.contains(&it.path) && !self.preview_err.contains_key(&it.path) {
                self.preview_req.insert(it.path.clone());
                self.loader.front(Job::Preview { path: it.path.clone(), kind: it.kind, max_side: want });
            }
            let tex = tex.or_else(|| self.thumbs.get(&it.path).cloned());
            let (rect, _) = ui.allocate_exact_size(avail.size(), Sense::hover());
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
            if let Some(t) = tex {
                ui.painter().image(t.id(), fit(t.size_vec2(), rect), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            } else if let Some(e) = self.preview_err.get(&it.path) {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(14.0), reject_c());
            }
            self.overlay_marks(ui, rect, &it);
        }
    }

    fn center_video(&mut self, ui: &mut egui::Ui, it: &MediaItem, ppp: f32) {
        let avail = ui.available_rect_before_wrap();
        let timeline_h = 140.0;
        let img_rect = Rect::from_min_max(avail.min, Pos2::new(avail.max.x, avail.max.y - timeline_h));
        let tl_rect = Rect::from_min_max(Pos2::new(avail.min.x, avail.max.y - timeline_h), avail.max);
        ui.allocate_rect(avail, Sense::hover());
        let max_w = ((img_rect.width() * ppp) as u32).clamp(320, 1920);

        // 소리: 1배속 앞으로 재생일 때만 켠다(드래그·빠른 셔틀·뒤로는 끔)
        let has_audio = self.cur_info().is_some_and(|i| i.has_audio) && self.player.available();
        let want_sound = has_audio && self.vs.shuttle == 1.0 && !self.vs.dragging;
        if want_sound && !self.player.is_playing() {
            self.player.play(&it.path, self.vs.pos);
        } else if !want_sound && self.player.is_playing() {
            self.player.stop();
        }

        // 셔틀(JKL) 진행. 소리가 나고 있으면 소리 시계에 영상 위치를 맞춘다.
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f64().min(0.1);
        if self.vs.shuttle != 0.0 {
            match self.player.clock() {
                Some(c) if want_sound => self.vs.pos = c,
                _ => self.vs.pos += self.vs.shuttle * dt,
            }
            self.clamp_pos();
            if let Some(info) = self.cur_info() {
                if self.vs.pos <= 0.0 || self.vs.pos >= info.duration - info.frame_dur() * 1.5 {
                    self.vs.shuttle = 0.0;
                }
            }
            ui.ctx().request_repaint();
        }

        let painter = ui.painter_at(avail);
        painter.rect_filled(img_rect, 0.0, Color32::BLACK);
        if !self.ffmpeg_ok {
            painter.text(img_rect.center(), egui::Align2::CENTER_CENTER, tr("ffmpeg 가 필요해요", "ffmpeg is required"), egui::FontId::proportional(16.0), reject_c());
            return;
        }
        let info = self.cur_info().cloned();
        let Some(info) = info else {
            let msg = match self.probes.get(&it.path) {
                Some(Err(e)) => e.clone(),
                _ => tr("영상 정보 읽는 중…", "Reading video info…").into(),
            };
            if let Some(t) = self.thumbs.get(&it.path) {
                painter.image(t.id(), fit(t.size_vec2(), img_rect), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            painter.text(img_rect.center_bottom() - Vec2::new(0.0, 20.0), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(14.0), Color32::LIGHT_GRAY);
            return;
        };

        // 타임라인: 위에 오디오 파형, 아래에 재생 막대. 둘 다 클릭·드래그로 탐색
        let wave = Rect::from_min_max(Pos2::new(tl_rect.left() + 10.0, tl_rect.top() + 8.0), Pos2::new(tl_rect.right() - 10.0, tl_rect.top() + 54.0));
        let bar = Rect::from_min_max(Pos2::new(wave.left(), wave.bottom() + 4.0), Pos2::new(wave.right(), wave.bottom() + 18.0));
        let resp = ui.interact(wave.union(bar).expand2(Vec2::new(0.0, 4.0)), ui.scope_id().with("timeline"), Sense::click_and_drag());
        let dur = info.duration.max(0.001);
        if let Some(p) = resp.interact_pointer_pos() {
            if resp.dragged() || resp.clicked() || resp.drag_started() {
                self.vs.pos = (((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64) * dur;
                self.vs.shuttle = 0.0;
                self.clamp_pos();
            }
        }
        self.vs.dragging = resp.dragged();

        // 프레임 요청: 움직이는 중이면 키프레임, 멈추면 정확한 프레임
        // ffmpeg 내장 빌드는 1배속 이하 앞으로 재생을 이어서 디코딩(정확한 프레임)으로 보여 준다
        // 2배속은 B 프레임을 건너뛰며 이어서 디코딩(부드럽게), 그보다 빠르거나 뒤로는 키프레임만
        let smooth_play = video::BUILTIN && self.vs.shuttle > 0.0 && self.vs.shuttle <= 1.0;
        let fast_play = video::BUILTIN && self.vs.shuttle > 1.0 && self.vs.shuttle <= 2.0;
        let keyframe_only = self.vs.dragging || (self.vs.shuttle != 0.0 && !smooth_play && !fast_play);
        if self.scrub.as_ref().is_none_or(|s| s.path != it.path) {
            self.scrub = crate::scrub::Scrub::start(&it.path, &info, ui.ctx().clone());
            self.scrub_shown = None;
        }
        if keyframe_only && self.show_scrub_frame(ui.ctx()) {
            // 미리 읽어 둔 키프레임을 바로 보여 줬다
        } else if fast_play {
            // 이미 보여 준 프레임보다 앞을 요청하면 되감기(다시 찾기)가 되므로 건너뛴다
            if self.vs.pos > self.vs.tex_t || self.vs.tex.is_none() {
                self.request_frame(video::NONREF, max_w);
            }
        } else if keyframe_only {
            // 움직이는 동안은 작게 받아서 더 빠르게(멈추면 원래 크기로 정확한 프레임)
            self.request_frame(video::KEY, max_w.min(960));
        } else {
            self.request_frame(0, max_w);
        }

        let shown_tex = self.vs.tex.as_ref().or_else(|| self.thumbs.get(&it.path));
        if let Some(t) = shown_tex {
            let r = fit(t.size_vec2(), img_rect);
            if self.grade_active && self.grader.error().is_none() {
                self.grader.paint(&painter, t.id(), r);
            } else {
                painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            if let Some(l) = self.grade_label() {
                painter.text(r.left_bottom() + Vec2::new(8.0, -8.0), egui::Align2::LEFT_BOTTOM, l, egui::FontId::proportional(12.0), Color32::from_rgb(140, 200, 255));
            }
        }
        if let Some(e) = &self.vs.err {
            painter.text(img_rect.center_bottom() - Vec2::new(0.0, 20.0), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(13.0), reject_c());
        }
        self.overlay_marks(ui, img_rect, it);

        self.draw_wave(&painter, wave, &it.path, info.has_audio);
        painter.rect_filled(bar, 3.0, Color32::from_gray(45));
        // 고른 구간·시작점·마커
        let tx = |t: f64| bar.left() + (t / dur).clamp(0.0, 1.0) as f32 * bar.width();
        for r in &it.marks.ranges {
            let band = Rect::from_min_max(Pos2::new(tx(r.start), wave.top()), Pos2::new(tx(r.end).max(tx(r.start) + 2.0), bar.bottom()));
            painter.rect_filled(band, 0.0, RANGE_FILL);
            painter.rect_filled(Rect::from_min_max(Pos2::new(band.left(), bar.top()), Pos2::new(band.right(), bar.bottom())), 2.0, range_in());
        }
        if let Some(t) = self.vs.mark_in {
            let x = tx(t);
            painter.line_segment([Pos2::new(x, wave.top()), Pos2::new(x, bar.bottom())], Stroke::new(2.0, range_in()));
            painter.text(Pos2::new(x + 3.0, wave.top()), egui::Align2::LEFT_TOP, "IN", egui::FontId::proportional(10.0), range_in());
        }
        for mk in &it.marks.markers {
            let x = tx(mk.t);
            painter.add(egui::Shape::convex_polygon(vec![Pos2::new(x - 5.0, wave.top() - 7.0), Pos2::new(x + 5.0, wave.top() - 7.0), Pos2::new(x, wave.top() - 1.0)], marker_c(), Stroke::NONE));
        }
        let x = bar.left() + (self.vs.pos / dur) as f32 * bar.width();
        painter.line_segment([Pos2::new(x, wave.top()), Pos2::new(x, wave.bottom())], Stroke::new(1.0, accent()));
        painter.rect_filled(Rect::from_min_max(bar.min, Pos2::new(x, bar.max.y)), 3.0, Color32::from_gray(80));
        painter.line_segment([Pos2::new(x, bar.top() - 4.0), Pos2::new(x, bar.bottom() + 4.0)], Stroke::new(2.0, accent()));
        if resp.hovered() {
            if let Some(h) = resp.hover_pos() {
                let ht = (((h.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64) * dur;
                painter.line_segment([Pos2::new(h.x, wave.top()), Pos2::new(h.x, bar.bottom())], Stroke::new(1.0, Color32::from_white_alpha(60)));
                painter.text(Pos2::new(h.x, wave.top() + 1.0), egui::Align2::CENTER_TOP, fmt_time(ht), egui::FontId::monospace(11.0), Color32::WHITE);
            }
        }
        let shown = if self.vs.tex.is_some() {
            format!("{} {}", fmt_time(self.vs.tex_t), if self.vs.tex_exact { tr("정확", "exact") } else if self.vs.tex_fast { tr("빠른 재생", "fast play") } else { tr("키프레임", "keyframe") })
        } else {
            "…".into()
        };
        let mut speed = if self.vs.shuttle != 0.0 { format!("   ▶ {:+}x", self.vs.shuttle) } else { String::new() };
        if let Some(sc) = &self.scrub {
            let (n, total) = sc.progress();
            if total > 0 && n < total {
                speed.push_str(&t!("   드래그 미리 읽기 {}%", "   scrub preload {}%", n * 100 / total));
            }
        }
        if self.player.muted() {
            speed.push_str(tr("   음소거(Shift+M)", "   muted (Shift+M)"));
        } else if info.has_audio && self.player.error.is_some() {
            speed.push_str(tr("   소리 장치 없음", "   no audio device"));
        }
        painter.text(
            Pos2::new(bar.left(), bar.bottom() + 6.0),
            egui::Align2::LEFT_TOP,
            format!("{} / {}{}{}", fmt_time(self.vs.pos), fmt_time(info.duration), it.meta.timecode.map(|tc| format!("   TC {}", tc.at(self.vs.pos, info.fps))).unwrap_or_default(), speed),
            egui::FontId::monospace(12.0),
            crate::theme::text(),
        );
        painter.text(Pos2::new(bar.right(), bar.bottom() + 6.0), egui::Align2::RIGHT_TOP, t!("화면: {shown}", "Shown: {shown}"), egui::FontId::proportional(12.0), crate::theme::text2());

        // 재생 버튼 줄: 단축키를 몰라도 마우스로 다 할 수 있게(마우스를 올리면 단축키가 보임)
        let row = Rect::from_min_max(Pos2::new(bar.left(), tl_rect.bottom() - 36.0), Pos2::new(bar.right(), tl_rect.bottom() - 6.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut ui;
        let playing = self.vs.shuttle != 0.0;
        if icon_button(ui, Icon::PrevFrame, tr("한 프레임 뒤로 (Z)  ·  Shift = 1초", "Back one frame (Z)  ·  Shift = 1 s")).clicked() {
            let sh = ui.input(|i| i.modifiers.shift);
            self.step_frame(-1.0, sh);
        }
        if icon_button(ui, Icon::Rewind, tr("뒤로 빠르게 (J, 누를수록 2배씩)", "Fast backward (J, press again for 2x)")).clicked() {
            self.shuttle(-1.0);
        }
        if icon_button(ui, if playing { Icon::Pause } else { Icon::Play }, tr("재생 / 정지 (F, Space · 소리 포함)", "Play / pause (F, Space · with sound)")).clicked() {
            self.vs.shuttle = if playing { 0.0 } else { 1.0 };
        }
        if icon_button(ui, Icon::Forward, tr("앞으로 빠르게 (L, 누를수록 2배씩)", "Fast forward (L, press again for 2x)")).clicked() {
            self.shuttle(1.0);
        }
        if icon_button(ui, Icon::NextFrame, tr("한 프레임 앞으로 (C)  ·  Shift = 1초", "Forward one frame (C)  ·  Shift = 1 s")).clicked() {
            let sh = ui.input(|i| i.modifiers.shift);
            self.step_frame(1.0, sh);
        }
        ui.add_space(10.0);
        if ui.add(egui::Button::new(egui::RichText::new(tr("Q  시작점", "Q  In")).color(range_in())).selected(self.vs.mark_in.is_some())).on_hover_text(tr("구간 시작 (Q, I). 그다음 E 로 끝을 찍으면 구간 완성", "Range in (Q, I). Then set the out point with E")).clicked() {
            self.mark_in();
        }
        if ui.button(tr("E  끝점", "E  Out")).on_hover_text(tr("구간 끝 (E, O). 고른 구간은 XML 로 프리미어·다빈치에 넘어가요", "Range out (E, O). Ranges go to Premiere / DaVinci via XML")).clicked() {
            self.mark_out();
        }
        if ui.button(tr("R  마커", "R  Marker")).on_hover_text(tr("지금 위치에 마커 (R, M). 메모는 오른쪽 패널에서", "Marker here (R, M). Add a note on the right panel")).clicked() {
            self.add_marker();
        }
        if info.has_audio && self.player.available() {
            ui.add_space(10.0);
            let muted = self.player.muted();
            if ui.add(egui::Button::new(if muted { tr("소리 꺼짐", "Muted") } else { tr("소리 켜짐", "Sound on") }).selected(!muted)).on_hover_text("Shift+M").clicked() {
                self.player.set_muted(!muted);
            }
        }
    }

    /// 오디오 파형(구간별 최소/최대). 가장 큰 소리를 높이 꽉 차게 맞춘다.
    fn draw_wave(&self, painter: &egui::Painter, rect: Rect, path: &Path, has_audio: bool) {
        painter.rect_filled(rect, 3.0, Color32::from_gray(24));
        let msg = |m: &str| {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, m, egui::FontId::proportional(11.0), Color32::from_gray(110));
        };
        if !has_audio {
            return msg(tr("오디오 없음", "No audio"));
        }
        let peaks = match self.waves.get(path) {
            Some(Ok(p)) if !p.is_empty() => p,
            Some(Ok(_)) => return,
            Some(Err(e)) => return msg(e),
            None => return msg(tr("파형 읽는 중…", "Reading waveform…")),
        };
        let maxabs = peaks.iter().map(|(lo, hi)| lo.abs().max(hi.abs())).fold(0.0f32, f32::max).max(1e-4);
        let mid = rect.center().y;
        let half = rect.height() * 0.48;
        let cols = rect.width().max(1.0) as usize;
        let color = Color32::from_rgb(110, 170, 140);
        painter.line_segment([Pos2::new(rect.left(), mid), Pos2::new(rect.right(), mid)], Stroke::new(1.0, Color32::from_gray(50)));
        for c in 0..cols {
            let a = c * peaks.len() / cols;
            let b = ((c + 1) * peaks.len() / cols).max(a + 1).min(peaks.len());
            let (mut lo, mut hi) = (0f32, 0f32);
            for &(l, h) in &peaks[a..b] {
                lo = lo.min(l);
                hi = hi.max(h);
            }
            let x = rect.left() + c as f32 + 0.5;
            let (y0, y1) = (mid - hi / maxabs * half, mid - lo / maxabs * half);
            let clipped = lo.abs().max(hi.abs()) >= crate::audio::CLIP_LEVEL;
            if clipped {
                painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.0, Color32::from_rgba_unmultiplied(235, 87, 87, 60)));
            }
            painter.line_segment([Pos2::new(x, y0), Pos2::new(x, y1.max(y0 + 1.0))], Stroke::new(1.0, if clipped { reject_c() } else { color }));
        }
    }

    fn overlay_marks(&self, ui: &egui::Ui, rect: Rect, it: &MediaItem) {
        let p = ui.painter_at(rect);
        let mut x = rect.left() + 10.0;
        let y = rect.top() + 10.0;
        if it.marks.rating > 0 {
            p.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, "★".repeat(it.marks.rating as usize), egui::FontId::proportional(22.0), Color32::from_rgb(255, 201, 77));
            x += 22.0 * it.marks.rating as f32 + 8.0;
        }
        if let Some(l) = it.marks.label {
            let [r, g, b] = l.rgb();
            p.circle_filled(Pos2::new(x + 8.0, y + 12.0), 8.0, Color32::from_rgb(r, g, b));
            x += 24.0;
        }
        match it.marks.flag {
            Flag::Pick => {
                p.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, tr("채택", "Pick"), egui::FontId::proportional(20.0), Color32::from_rgb(60, 196, 140));
            }
            Flag::Reject => {
                p.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, tr("탈락", "Reject"), egui::FontId::proportional(20.0), Color32::from_rgb(239, 68, 68));
            }
            Flag::None => {}
        }
        if let (Some(pos), true) = (self.view.get(self.cur), !self.view.is_empty()) {
            let _ = pos;
            p.text(rect.right_top() + Vec2::new(-10.0, 10.0), egui::Align2::RIGHT_TOP, format!("{} / {}", self.cur + 1, self.view.len()), egui::FontId::monospace(13.0), Color32::from_gray(200));
        }
    }

    fn apply_screen(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        match &self.apply {
            ApplyStage::Closed => {}
            ApplyStage::Review(plan) => {
                let plan = plan.clone();
                ui.heading(tr("적용하기 — 실행 전에 확인하세요", "Apply. Check before running"));
                ui.label(tr("원본은 지금까지 바뀌지 않았어요. '실행'을 눌러야 아래 작업이 진행돼요.", "Nothing has been changed yet. The jobs below run only when you press 'Run'."));
                ui.separator();
                let mut replan = false;
                replan |= ui.checkbox(&mut self.cfg.write_xmp, tr("별점·채택/탈락을 XMP 사이드카(.xmp)로 기록", "Write ratings and pick/reject to XMP sidecars (.xmp)")).changed();
                ui.checkbox(&mut self.cfg.verify_copy, tr("복사 후 내용 검증(원본과 한 번 더 비교)", "Verify copies (compare with the original again)"));
                ui.checkbox(&mut self.cfg.xml_on_apply, tr("프리미어·다빈치용 XML 도 같이 만들기 (고른 구간 I/O → 시퀀스)", "Also create XML for Premiere / DaVinci (picked I/O ranges → sequence)"))
                    .on_hover_text(tr("옮기거나 복사한 뒤의 최종 위치로 XML 을 만들어요. 복사한 클립은 사본을 가리켜요.\n저장 위치: 파일을 보낸 즐겨찾기 폴더(없으면 지금 폴더)", "The XML points to the final locations after moving or copying. Copied clips point to the copy.\nSaved in: the favorite folder the files went to (or the current folder)"));
                ui.horizontal(|ui| {
                    replan |= ui.checkbox(&mut self.cfg.use_rule, tr("내보낼 때(이동/복사) 이름 규칙 사용", "Use a naming rule when exporting (move / copy)")).changed();
                    let r = ui.add_enabled(self.cfg.use_rule, egui::TextEdit::singleline(&mut self.cfg.rename_rule).desired_width(320.0));
                    replan |= r.changed();
                });
                if self.cfg.use_rule {
                    ui.label(egui::RichText::new(tr("태그를 누르면 규칙 끝에 들어가요. 파일마다 촬영 정보로 바뀌어요.", "Click a tag to add it to the rule. Each file fills it from its own shot info.")).color(crate::theme::text2()));
                    egui::Grid::new("taggroups").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        for (group, tags) in apply::tag_groups() {
                            ui.label(egui::RichText::new(group).color(crate::theme::text2()));
                            ui.horizontal_wrapped(|ui| {
                                for (tag, ex) in tags {
                                    if ui.small_button(tag).on_hover_text(t!("예: {ex}", "e.g. {ex}")).clicked() {
                                        self.cfg.rename_rule.push_str(tag);
                                        replan = true;
                                    }
                                }
                            });
                            ui.end_row();
                        }
                    });
                    ui.label(egui::RichText::new(tr("정보가 없는 태그(예: 사진의 fps)는 빈칸이 되고 남는 _ 는 정리돼요. 직접 이름을 바꾼 파일은 직접 지은 이름이 우선해요.", "Tags with no info (e.g. fps for a photo) become empty and leftover _ are cleaned up. Files you renamed yourself keep your name.")).color(crate::theme::text2()).size(12.0));
                }
                ui.separator();
                let copies: Vec<_> = plan.ops.iter().filter(|o| o.kind == apply::OpKind::Copy).collect();
                let moves = plan.ops.iter().filter(|o| o.kind == apply::OpKind::Move).count();
                let renames = plan.ops.iter().filter(|o| o.kind == apply::OpKind::Rename).count();
                let warn = plan.ops.iter().filter(|o| o.warning.is_some()).count();
                ui.horizontal(|ui| {
                    ui.label(t!("XMP 기록 {}개", "{} XMP writes", plan.xmp_writes.len()));
                    ui.separator();
                    ui.colored_label(copy_c(), t!("복사 {}개 ({})", "{} copies ({})", copies.len(), human_size(copies.iter().map(|o| o.size).sum())));
                    ui.separator();
                    ui.colored_label(move_c(), t!("이동 {moves}개", "{moves} moves"));
                    ui.separator();
                    ui.label(t!("이름 변경 {renames}개", "{renames} renames"));
                    if warn > 0 {
                        ui.separator();
                        ui.colored_label(accent(), t!("이름 겹침 {warn}개 (번호 붙임)", "{warn} name clashes (numbered)"));
                    }
                });
                for e in &plan.errors {
                    ui.colored_label(reject_c(), t!("[오류] {e} — 이 작업은 건너뛰어요", "[Error] {e}. This job is skipped"));
                }
                let footer_h = 44.0;
                egui::ScrollArea::vertical().max_height(ui.available_height() - footer_h).auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("plan").striped(true).num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                        ui.strong(tr("작업", "Job"));
                        ui.strong(tr("원본", "Source"));
                        ui.strong(tr("대상", "Target"));
                        ui.strong("");
                        ui.end_row();
                        for op in plan.ops.iter().take(2000) {
                            let c = match op.kind {
                                apply::OpKind::Copy => copy_c(),
                                apply::OpKind::Move => move_c(),
                                apply::OpKind::Rename => crate::theme::text2(),
                            };
                            ui.colored_label(c, op.kind.label());
                            ui.label(op.src.file_name().unwrap_or_default().to_string_lossy());
                            ui.label(op.dest.display().to_string());
                            match &op.warning {
                                Some(w) => ui.colored_label(accent(), t!("[겹침] {w}", "[Clash] {w}")),
                                None => ui.label(""),
                            };
                            ui.end_row();
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let n = plan.ops.len() + plan.xmp_writes.len();
                    if ui.add_enabled(n > 0, egui::Button::new(egui::RichText::new(t!("실행 ({n}개 작업)", "Run ({n} jobs)")).strong())).clicked() {
                        self.store.save_config(&self.cfg);
                        let prog = Arc::new(Mutex::new(Progress::default()));
                        apply::execute(plan.clone(), self.items.clone(), self.cfg.verify_copy, prog.clone(), ctx.clone());
                        self.apply = ApplyStage::Running(prog);
                        return;
                    }
                    if ui.button(tr("취소 (Esc)", "Cancel (Esc)")).clicked() {
                        self.apply = ApplyStage::Closed;
                    }
                });
                if replan && matches!(self.apply, ApplyStage::Review(_)) {
                    self.open_apply();
                }
            }
            ApplyStage::Running(prog) => {
                let prog = prog.clone();
                let p = prog.lock().unwrap();
                ui.heading(if p.finished { tr("완료", "Done") } else { tr("실행 중…", "Running…") });
                let frac = if p.total_bytes > 0 { p.done_bytes as f32 / p.total_bytes as f32 } else if p.finished { 1.0 } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).show_percentage().text(format!("{} / {}  {}", human_size(p.done_bytes), human_size(p.total_bytes), p.current)));
                if p.failures > 0 {
                    ui.colored_label(reject_c(), t!("실패 {}건 — 실패한 항목은 표시가 남아 있어 다시 시도할 수 있어요", "{} failed. Failed items keep their marks so you can retry", p.failures));
                }
                egui::ScrollArea::vertical().max_height(ui.available_height() - 44.0).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    for l in &p.log {
                        ui.monospace(l);
                    }
                });
                let finished = p.finished;
                drop(p);
                if finished && ui.button(tr("닫기", "Close")).clicked() {
                    self.finish_apply(&prog);
                }
            }
        }
    }

    /// 실행 결과를 목록에 반영
    fn finish_apply(&mut self, prog: &Arc<Mutex<Progress>>) {
        let xml_note = if self.cfg.xml_on_apply { self.xml_after_apply(&prog.lock().unwrap()) } else { String::new() };
        let p = prog.lock().unwrap();
        for &i in &p.xmp_ok {
            let m = &mut self.items[i];
            m.saved_marks.rating = m.marks.rating;
            m.saved_marks.flag = m.marks.flag;
            m.saved_marks.label = m.marks.label;
            m.saved_marks.keywords = m.marks.keywords.clone();
        }
        let mut remove = HashSet::new();
        for &i in &p.ok_items {
            let m = &mut self.items[i].marks;
            m.new_stem = None;
            m.move_to = None;
            m.copy_to.clear();
        }
        for (i, newp) in &p.moved {
            self.items[*i].path = newp.clone();
            let inside = self.folder.as_ref().is_some_and(|f| if self.cfg.recursive { newp.starts_with(f) } else { newp.parent() == Some(f.as_path()) });
            if !inside {
                remove.insert(*i);
            }
        }
        // 예약 목록 정리
        self.pending.clear();
        for it in &self.items {
            if it.dirty() {
                self.pending.insert(it.path.to_string_lossy().to_string(), it.marks.clone());
            }
        }
        self.pending_dirty = Some(Instant::now());
        self.status = t!("적용 완료: 성공 {} · 실패 {}{xml_note}", "Applied: {} ok · {} failed{xml_note}", p.ok_items.len() + p.xmp_ok.len(), p.failures);
        drop(p);
        if !remove.is_empty() {
            let mut k = 0;
            self.items.retain(|_| {
                let keep = !remove.contains(&k);
                k += 1;
                keep
            });
        }
        self.undo.clear();
        self.selected.clear();
        self.thumbs.clear();
        self.thumb_req.clear();
        self.previews.clear();
        self.preview_order.clear();
        self.apply = ApplyStage::Closed;
        self.rebuild_view();
        self.on_current_changed();
        self.flush_pending();
    }

    /// 폴더 불러오는 중: 진행 바와 멈추기
    fn scan_window(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering::Relaxed;
        let Some((dir, prog, started)) = &self.scan_job else { return };
        // 아주 빨리 끝나는 폴더는 창을 띄우지 않는다
        if started.elapsed().as_millis() < 250 {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return;
        }
        let (phase, dirs, found, read) = (prog.phase.load(Relaxed), prog.dirs.load(Relaxed), prog.found.load(Relaxed), prog.read.load(Relaxed));
        let cur = prog.current.lock().unwrap().clone();
        let mut stop = false;
        egui::Window::new(tr("폴더 불러오는 중", "Loading folder"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(460.0)
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.add(egui::Label::new(egui::RichText::new(dir.display().to_string()).strong().color(crate::theme::text())).truncate());
                ui.add_space(6.0);
                if phase == 0 {
                    // 몇 개인지 아직 모르니 움직이는 막대
                    ui.add(egui::ProgressBar::new(0.0).animate(true).text(t!("파일 찾는 중 · 폴더 {dirs}개 · 사진·영상 {found}개", "Finding files · {dirs} folders · {found} photos and videos")));
                } else {
                    let frac = if found > 0 { read as f32 / found as f32 } else { 1.0 };
                    ui.add(egui::ProgressBar::new(frac).show_percentage().text(t!("촬영 정보 읽는 중 {read} / {found}", "Reading shot info {read} / {found}")));
                }
                ui.add(egui::Label::new(egui::RichText::new(cur).size(12.0).color(crate::theme::text2())).truncate());
                ui.add_space(4.0);
                ui.label(egui::RichText::new(t!("{:.0}초 지남 · 하위 폴더가 많으면 시간이 걸려요. 멈추면 거기까지 읽은 파일만 보여 줘요.", "{:.0}s · Many subfolders take a while. Stop to show what has been read so far.", started.elapsed().as_secs_f32())).size(12.0).color(crate::theme::text2()));
                if ui.button(tr("멈추기", "Stop")).clicked() {
                    stop = true;
                }
            });
        if stop {
            prog.cancel.store(true, Relaxed);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(80));
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_help;
        egui::Window::new(tr("단축키 · 손 위치 (F1)", "Shortcuts · hand position (F1)")).open(&mut open).resizable(false).collapsible(false).default_width(880.0).show(ctx, |ui| {
            ui.label(egui::RichText::new(tr("오른손은 마우스, 왼손은 A S D F 에 올려 두세요. 자주 쓰는 기능은 왼손이 움직이지 않고 다 닿아요. 키에 마우스를 올리면 설명이 나와요.", "Keep your right hand on the mouse and your left on A S D F. Everything you use often is within reach. Hover a key for details.")).color(crate::theme::text2()));
            ui.add_space(6.0);
            crate::keymap::keyboard(ui);
            crate::keymap::legend(ui);
            ui.separator();
            let combos = crate::keymap::combos();
            let half = combos.len().div_ceil(2);
            ui.columns(2, |cols| {
                for (c, chunk) in combos.chunks(half).enumerate() {
                    egui::Grid::new(("combos", c)).num_columns(2).spacing([12.0, 4.0]).show(&mut cols[c], |ui| {
                        for (k, d) in chunk {
                            ui.label(egui::RichText::new(*k).monospace().size(12.0).color(crate::theme::text()));
                            ui.label(egui::RichText::new(*d).size(12.0).color(crate::theme::text2()));
                            ui.end_row();
                        }
                    });
                }
            });
            ui.add_space(4.0);
            if ui.button(tr("처음 안내 다시 보기", "Show the welcome guide")).clicked() {
                self.show_welcome = true;
            }
        });
        self.show_help = open;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Icon {
    PrevFrame,
    Rewind,
    Play,
    Pause,
    Forward,
    NextFrame,
}

/// 글꼴에 없는 재생 기호를 직접 그린 버튼
fn icon_button(ui: &mut egui::Ui, icon: Icon, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(if icon == Icon::Play || icon == Icon::Pause { 44.0 } else { 34.0 }, 28.0), Sense::click());
    let resp = resp.on_hover_text(tip);
    let p = ui.painter();
    let bg = if icon == Icon::Play || icon == Icon::Pause { crate::theme::BRAND_DEEP } else if resp.hovered() { crate::theme::raised() } else { crate::theme::card() };
    p.rect_filled(rect, 8.0, bg);
    let c = rect.center();
    let col = if icon == Icon::Play || icon == Icon::Pause { Color32::WHITE } else { crate::theme::text() };
    let tri = |p: &egui::Painter, x: f32, dir: f32, h: f32| {
        // dir 1 = 오른쪽을 가리킴
        let pts = vec![Pos2::new(x - dir * h * 0.45, c.y - h / 2.0), Pos2::new(x + dir * h * 0.55, c.y), Pos2::new(x - dir * h * 0.45, c.y + h / 2.0)];
        p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    };
    let bar = |p: &egui::Painter, x: f32, h: f32| {
        p.rect_filled(Rect::from_center_size(Pos2::new(x, c.y), Vec2::new(2.5, h)), 0.0, col);
    };
    match icon {
        Icon::Play => tri(p, c.x, 1.0, 13.0),
        Icon::Pause => {
            p.rect_filled(Rect::from_center_size(Pos2::new(c.x - 3.5, c.y), Vec2::new(3.5, 12.0)), 0.0, col);
            p.rect_filled(Rect::from_center_size(Pos2::new(c.x + 3.5, c.y), Vec2::new(3.5, 12.0)), 0.0, col);
        }
        Icon::Rewind => {
            tri(p, c.x - 4.0, -1.0, 10.0);
            tri(p, c.x + 4.0, -1.0, 10.0);
        }
        Icon::Forward => {
            tri(p, c.x - 4.0, 1.0, 10.0);
            tri(p, c.x + 4.0, 1.0, 10.0);
        }
        Icon::PrevFrame => {
            bar(p, c.x - 5.0, 10.0);
            tri(p, c.x + 1.5, -1.0, 10.0);
        }
        Icon::NextFrame => {
            tri(p, c.x - 1.5, 1.0, 10.0);
            bar(p, c.x + 5.0, 10.0);
        }
    }
    resp
}

/// 오른쪽 패널 섹션 제목: 구분선 + 굵은 제목 + 흐린 힌트(단축키 등)
fn section(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).strong().color(crate::theme::text()));
        if !hint.is_empty() {
            ui.label(egui::RichText::new(hint).small().color(crate::theme::text2()));
        }
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::theme::set_light(ctx.theme() == egui::Theme::Light);
        self.poll_scan();
        self.pump(&ctx);
        self.keys(&ctx);
        self.rebake();

        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.small(self.folder.as_ref().map(|f| f.display().to_string()).unwrap_or_default());
                ui.separator();
                ui.small(&self.status);
            });
        });
        if matches!(self.apply, ApplyStage::Closed) {
            egui::Panel::left("left").default_size(250.0).size_range(220.0..=380.0).show(ui, |ui| self.left_panel(ui));
            egui::Panel::right("right").default_size(300.0).size_range(280.0..=440.0).show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.right_panel(ui));
            });
            egui::Panel::bottom("strip").exact_size(128.0).show(ui, |ui| self.thumb_strip(ui));
            egui::CentralPanel::default().show(ui, |ui| self.center(ui));
        } else {
            egui::CentralPanel::default().show(ui, |ui| self.apply_screen(ui));
        }
        self.help_window(&ctx);
        self.grade_window(&ctx);
        self.export_window(&ctx);
        self.rough_window(&ctx);
        self.import_window(&ctx);
        self.options_window(&ctx);
        self.welcome_window(&ctx);
        self.scan_window(&ctx);
        if self.grade_dirty {
            ctx.request_repaint();
        }

        if let Some(t) = self.pending_dirty {
            if t.elapsed().as_secs() >= 2 {
                self.flush_pending();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(2));
            }
        }
        self.last_frame = Instant::now();
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            self.grader.destroy(gl);
        }
        self.pending_dirty = Some(Instant::now());
        self.flush_pending();
        self.store.save_config(&self.cfg);
    }
}

// ───────────────────────── 도우미 ─────────────────────────

fn color_image(img: &crate::loader::Img) -> egui::ColorImage {
    egui::ColorImage::from_rgb([img.w, img.h], &img.rgb)
}

/// 비율 유지하며 rect 안에 맞추기
fn fit(size: Vec2, rect: Rect) -> Rect {
    let s = (rect.width() / size.x).min(rect.height() / size.y);
    Rect::from_center_size(rect.center(), size * s)
}

fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0) as u64;
    let s = t - (m * 60) as f64;
    format!("{m:02}:{s:05.2}")
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

fn fav_name(cfg: &Config, s: usize) -> String {
    cfg.favorites[s].as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn toggle_chip(ui: &mut egui::Ui, v: &mut bool, label: &str) -> bool {
    let r = crate::theme::chip(ui, *v, label);
    if r.clicked() {
        *v = !*v;
        true
    } else {
        false
    }
}

fn digit_of(k: Key) -> Option<usize> {
    Some(match k {
        Key::Num0 => 0,
        Key::Num1 => 1,
        Key::Num2 => 2,
        Key::Num3 => 3,
        Key::Num4 => 4,
        Key::Num5 => 5,
        Key::Num6 => 6,
        Key::Num7 => 7,
        Key::Num8 => 8,
        Key::Num9 => 9,
        _ => return None,
    })
}

fn roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        (b'A'..=b'Z').map(|c| PathBuf::from(format!("{}:\\", c as char))).filter(|p| p.exists()).collect()
    }
    #[cfg(not(windows))]
    {
        let mut v = vec![];
        if let Some(h) = directories::UserDirs::new() {
            v.push(h.home_dir().to_path_buf());
        }
        #[cfg(target_os = "macos")]
        v.push(PathBuf::from("/Volumes"));
        v.push(PathBuf::from("/"));
        v
    }
}

fn list_subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .filter(|p| !p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.') || n.starts_with('$')))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    v
}
