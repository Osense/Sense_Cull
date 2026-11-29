//! 화면과 단축키.
//!
//! 배치: 왼쪽 폴더 트리 + 즐겨찾기(1~9) / 가운데 큰 미리보기 + 타임라인 /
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

const ACCENT: Color32 = Color32::from_rgb(255, 196, 0);
const PICK: Color32 = Color32::from_rgb(80, 200, 120);
const REJECT: Color32 = Color32::from_rgb(230, 80, 80);
const MOVE: Color32 = Color32::from_rgb(90, 160, 255);
const RANGE_IN: Color32 = Color32::from_rgb(70, 170, 255);
const RANGE_FILL: Color32 = Color32::from_rgba_premultiplied(20, 50, 80, 70);
const MARKER: Color32 = Color32::from_rgb(120, 220, 120);
const COPY: Color32 = Color32::from_rgb(190, 130, 255);

#[derive(Default)]
struct Filters {
    hide_photos: bool,
    hide_videos: bool,
    min_rating: u8,
    hide_rejected: bool,
    picks_only: bool,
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
    last_req: Option<(f64, bool)>,
    tex: Option<TextureHandle>,
    tex_exact: bool,
    tex_t: f64,
    dragging: bool,
    err: Option<String>,
    /// I 로 찍어 둔 시작점(O 를 누르면 구간이 된다)
    mark_in: Option<f64>,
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
    probe_req: HashSet<PathBuf>,
    vs: VideoState,
    player: crate::audio::Player,
    waves: HashMap<PathBuf, Result<crate::audio::Peaks, String>>,
    wave_req: HashSet<PathBuf>,
    /// 모니터링 LUT·보정
    luts: crate::grade::Library,
    grader: crate::grade::Renderer,
    grade_active: bool,
    grade_dirty: bool,
    grade_err: Option<String>,
    show_grade: bool,
    show_xml: bool,
    xml_whole: bool,
    xml_msg: Option<(bool, String)>,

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
    last_frame: Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let store = Store::new();
        let cfg = store.load_config();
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
            probe_req: HashSet::new(),
            vs: VideoState::default(),
            player: crate::audio::Player::new(),
            waves: HashMap::new(),
            wave_req: HashSet::new(),
            luts,
            grader: Default::default(),
            grade_active: false,
            grade_dirty: true,
            grade_err: None,
            show_grade: false,
            show_xml: false,
            xml_whole: true,
            xml_msg: None,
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
            last_frame: Instant::now(),
            cfg,
        };
        if !app.ffmpeg_ok {
            app.status = "ffmpeg 를 찾지 못했습니다(개발용 빌드). 영상 미리보기를 쓰려면 ffmpeg.exe·ffprobe.exe 를 프로그램 옆에 두세요.".into();
        }
        // 명령줄 인자로 폴더를 받으면 그걸, 아니면 마지막 폴더
        let arg = std::env::args().nth(1).map(PathBuf::from).filter(|p| p.is_dir());
        if let Some(f) = arg.or_else(|| app.cfg.last_folder.clone().filter(|p| p.is_dir())) {
            app.open_folder(f);
        }
        app
    }

    // ───────────────────────── 폴더/목록 ─────────────────────────

    fn open_folder(&mut self, dir: PathBuf) {
        self.flush_pending();
        self.loader.clear_back();
        self.thumb_req.clear();
        self.items = crate::scan::scan(&dir, self.cfg.recursive);
        for it in &mut self.items {
            if let Some(m) = self.pending.get(&it.path.to_string_lossy().to_string()) {
                it.marks = m.clone();
            }
        }
        self.status = format!("{}개 파일", self.items.len());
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
        self.rename_for = None;
        self.vs = VideoState::default();
        self.player.stop();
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
            self.status = format!("되돌림 ({n}개)");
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
                Done::Frame { path, t, keyframe_only, seq, img } => {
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
                            self.vs.tex_exact = !keyframe_only;
                            self.vs.tex_t = t;
                            self.vs.err = None;
                        }
                        Err(e) => self.vs.err = Some(e),
                    }
                }
            }
        }
    }

    fn request_frame(&mut self, keyframe_only: bool, max_w: u32) {
        let Some(Ok(info)) = self.probes.get(&self.vs.path) else { return };
        let t = self.vs.pos.clamp(0.0, (info.duration - info.frame_dur()).max(0.0));
        if self.vs.last_req == Some((t, keyframe_only)) {
            return;
        }
        self.vs.last_req = Some((t, keyframe_only));
        let (w, h) = video::out_size(info, max_w);
        self.vs.seq += 1;
        self.loader.front(Job::Frame { path: self.vs.path.clone(), t, keyframe_only, w, h, seq: self.vs.seq });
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
                Key::Home => self.go(0),
                Key::End => self.go(usize::MAX),
                Key::Z if modifiers.command => self.do_undo(),
                Key::A if modifiers.command => self.selected = self.view.iter().copied().collect(),
                Key::Enter if modifiers.command => self.open_apply(),
                Key::F2 => self.focus_rename = true,
                Key::Escape => self.selected.clear(),
                Key::X if modifiers.is_none() => {
                    let all_rej = t.iter().all(|&i| self.items[i].marks.flag == Flag::Reject);
                    self.edit_marks(&t, |m| m.flag = if all_rej { Flag::None } else { Flag::Reject });
                    self.after_mark();
                }
                Key::P if modifiers.is_none() => {
                    let all_pick = t.iter().all(|&i| self.items[i].marks.flag == Flag::Pick);
                    self.edit_marks(&t, |m| m.flag = if all_pick { Flag::None } else { Flag::Pick });
                    self.after_mark();
                }
                Key::U if modifiers.is_none() => {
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
                    }
                }
                // 영상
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
                    self.status = if m { "음소거 (Shift+M)".into() } else { "소리 켬".into() };
                }
                Key::I if modifiers.is_none() => self.mark_in(),
                Key::O if modifiers.is_none() => self.mark_out(),
                Key::M if modifiers.is_none() => self.add_marker(),
                Key::X if modifiers.command && modifiers.shift => self.clear_ranges(),
                Key::Comma | Key::Period => {
                    let step = if mods.shift { 1.0 } else { self.cur_info().map(|i| i.frame_dur()).unwrap_or(1.0 / 30.0) };
                    self.vs.shuttle = 0.0;
                    self.vs.pos += if key == Key::Comma { -step } else { step };
                    self.clamp_pos();
                }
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
            self.status = format!("시작점 {} — 끝낼 곳에서 O", fmt_time(self.vs.pos));
        }
    }

    fn mark_out(&mut self) {
        let Some(i) = self.cur_video() else { return };
        let out = self.vs.pos;
        // I 없이 O 만 누르면 앞 구간 끝(없으면 처음)부터
        let start = self.vs.mark_in.take().unwrap_or_else(|| self.items[i].marks.ranges.iter().map(|r| r.end).filter(|&e| e < out).fold(0.0, f64::max));
        let (a, b) = if start <= out { (start, out) } else { (out, start) };
        if b - a < 0.04 {
            self.status = "구간이 너무 짧습니다".into();
            return;
        }
        self.edit_marks(&[i], |m| {
            m.ranges.push(crate::model::Range { start: a, end: b });
            m.ranges.sort_by(|x, y| x.start.total_cmp(&y.start));
        });
        self.status = format!("구간 추가 {} ~ {} ({:.1}초)", fmt_time(a), fmt_time(b), b - a);
    }

    fn add_marker(&mut self) {
        let Some(i) = self.cur_video() else { return };
        let t = self.vs.pos;
        self.edit_marks(&[i], |m| {
            m.markers.push(crate::model::Marker { t, note: String::new() });
            m.markers.sort_by(|x, y| x.t.total_cmp(&y.t));
        });
        self.status = format!("마커 {} — 오른쪽에서 메모를 쓸 수 있어요", fmt_time(t));
    }

    fn clear_ranges(&mut self) {
        let Some(i) = self.cur_video() else { return };
        self.vs.mark_in = None;
        self.edit_marks(&[i], |m| m.ranges.clear());
        self.status = "이 클립의 구간을 모두 지웠습니다".into();
    }

    /// 오른쪽 패널: 구간·마커 목록
    fn ranges_panel(&mut self, ui: &mut egui::Ui, i: usize) {
        let m = self.items[i].marks.clone();
        ui.horizontal(|ui| {
            ui.strong(format!("구간 {}개", m.ranges.len()));
            ui.small("I 시작 · O 끝 · M 마커").on_hover_text("고른 구간은 'XML 내보내기'로 프리미어·다빈치 시퀀스가 됩니다.\nCtrl+Shift+X: 이 클립 구간 모두 지우기");
        });
        if let Some(t) = self.vs.mark_in {
            ui.colored_label(RANGE_IN, format!("시작점 {} (O 를 누르면 구간 완성)", fmt_time(t)));
        }
        let mut del_r = None;
        for (k, r) in m.ranges.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.link(format!("{}. {} ~ {}", k + 1, fmt_time(r.start), fmt_time(r.end))).on_hover_text("클릭하면 시작점으로 이동").clicked() {
                    self.vs.pos = r.start;
                    self.vs.shuttle = 0.0;
                }
                ui.weak(format!("{:.1}초", r.end - r.start));
                if ui.small_button("삭제").clicked() {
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
            ui.strong(format!("마커 {}개", m.markers.len()));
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
                if ui.add(egui::TextEdit::singleline(&mut note).hint_text("메모").desired_width(120.0)).changed() {
                    new_note = Some((k, note));
                }
                if ui.small_button("삭제").clicked() {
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
        let mut out = vec![];
        let idxs: Vec<usize> = self.view.clone();
        for i in idxs {
            let it = &self.items[i];
            if !it.kind.is_video() || it.marks.flag == Flag::Reject {
                continue;
            }
            if it.marks.ranges.is_empty() && !(self.xml_whole && it.marks.flag == Flag::Pick) {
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
            out.push(crate::xmlexport::Clip { path: paths[i].clone(), info, ranges: it.marks.ranges.clone(), markers: it.marks.markers.clone(), rating: it.marks.rating });
        }
        out
    }

    fn write_xml(&mut self, dest: &Path, paths: &[PathBuf]) -> Result<usize, String> {
        let clips = self.xml_clips(paths);
        let n = crate::xmlexport::count(&clips, self.xml_whole);
        if n == 0 {
            return Err("내보낼 구간이 없습니다. 영상에서 I(시작)·O(끝)로 구간을 고르거나, 채택(P)한 클립을 통째로 넣는 옵션을 켜세요.".into());
        }
        let name = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "쎈스컬 셀렉".into());
        std::fs::write(dest, crate::xmlexport::build(&name, &clips, self.xml_whole)).map_err(|e| format!("저장 실패: {e}"))?;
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
        let dest = dir.join(format!("쎈스컬_{}.xml", chrono::Local::now().format("%Y%m%d_%H%M%S")));
        match self.write_xml(&dest, &paths) {
            Ok(n) => format!(" · XML 저장(구간 {n}개): {}", dest.display()),
            Err(e) => format!(" · XML 안 만듦: {e}"),
        }
    }

    fn xml_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_xml;
        egui::Window::new("프리미어 · 다빈치로 보내기 (XML)").open(&mut open).resizable(false).default_width(420.0).show(ctx, |ui| {
            ui.label("쎈스컬에서 고른 구간을 프리미어 프로·다빈치 리졸브 시퀀스로 보냅니다.");
            ui.add_space(4.0);
            egui::Grid::new("xmlhelp").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                for (n, t) in [
                    ("1", "영상에서 I(시작)·O(끝)로 구간을 고릅니다. 한 클립에 여러 구간도 됩니다. M 은 마커."),
                    ("2", "아래 'XML 저장'으로 파일 하나를 만듭니다."),
                    ("3", "프리미어: 파일 > 가져오기 에서 그 XML 하나만 고르면 끝. 원본 영상은 자동으로 연결됩니다."),
                    ("", "다빈치: 파일 > 가져오기 > 타임라인 에서 XML 을 고릅니다."),
                ] {
                    ui.strong(n);
                    ui.label(t);
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            ui.small("파일을 옮기거나 이름을 바꿀 예정이면, 여기 말고 '적용하기' 화면에서 'XML 도 같이 만들기'를 켜세요. 옮긴 뒤의 위치로 만들어 줍니다.");
            ui.separator();
            ui.checkbox(&mut self.xml_whole, "구간을 안 고른 채택(P) 클립은 통째로 넣기");
            ui.small("순서: 지금 목록 순서(촬영 시각). 탈락(X) 클립은 빠집니다. 별점은 클립 설명에, 마커 메모는 마커로 들어갑니다.");
            let paths: Vec<PathBuf> = self.items.iter().map(|it| it.path.clone()).collect();
            let clips = self.xml_clips(&paths);
            let n = crate::xmlexport::count(&clips, self.xml_whole);
            ui.label(format!("들어갈 구간: {n}개 (클립 {}개)", clips.iter().filter(|c| !crate::xmlexport::clip_ranges(c, self.xml_whole).is_empty()).count()));
            if ui.add_enabled(n > 0, egui::Button::new("XML 저장…")).clicked() {
                let default_dir = self.folder.clone();
                let mut dlg = rfd::FileDialog::new().add_filter("XML", &["xml"]).set_file_name(format!("쎈스컬_{}.xml", chrono::Local::now().format("%Y%m%d_%H%M")));
                if let Some(d) = default_dir {
                    dlg = dlg.set_directory(d);
                }
                if let Some(dest) = dlg.save_file() {
                    self.xml_msg = Some(match self.write_xml(&dest, &paths) {
                        Ok(n) => (true, format!("저장했습니다: {} (구간 {n}개). 프리미어에서 파일 > 가져오기로 여세요.", dest.display())),
                        Err(e) => (false, e),
                    });
                }
            }
            if let Some((ok, m)) = &self.xml_msg {
                ui.colored_label(if *ok { PICK } else { REJECT }, m);
            }
        });
        self.show_xml = open;
    }

    // ───────────────────────── 모니터링 LUT·보정 ─────────────────────────

    /// 0 = 테크니컬 LUT, 1 = 룩 LUT, 2 = 보정
    fn toggle_grade(&mut self, which: usize) {
        let (v, name) = match which {
            0 => (&mut self.cfg.tech_on, "테크니컬 LUT"),
            1 => (&mut self.cfg.look_on, "룩 LUT"),
            _ => (&mut self.cfg.adjust_on, "보정"),
        };
        *v = !*v;
        self.status = format!("{name} {} (화면에만 적용)", if *v { "켬" } else { "끔" });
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
        match crate::grade::bake(tech.as_deref(), adj, look.as_deref()) {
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
        if let Some(n) = self.cfg.tech_lut.as_ref().filter(|_| self.cfg.tech_on) {
            v.push(n.clone());
        }
        if self.cfg.adjust_on && !self.cfg.adjust.is_identity() {
            v.push("보정".into());
        }
        if let Some(n) = self.cfg.look_lut.as_ref().filter(|_| self.cfg.look_on) {
            v.push(n.clone());
        }
        Some(format!("모니터링: {}", v.join(" → ")))
    }

    fn grade_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_grade;
        let mut dirty = false;
        egui::Window::new("LUT · 보정 (모니터링)").open(&mut open).resizable(false).default_width(340.0).show(ctx, |ui| {
            ui.colored_label(ACCENT, "모니터링용입니다. 화면에만 적용되고 원본 파일에는 적용되지 않습니다.");
            ui.small("순서: 테크니컬 LUT → 보정 → 룩 LUT. 영상에만 적용됩니다.");
            ui.separator();
            let names = self.luts.names.clone();
            let mut lut_row = |ui: &mut egui::Ui, label: &str, key: &str, on: &mut bool, sel: &mut Option<String>| {
                ui.horizontal(|ui| {
                    dirty |= ui.checkbox(on, format!("{label} ({key})")).changed();
                    egui::ComboBox::from_id_salt(label).width(180.0).selected_text(sel.clone().unwrap_or_else(|| "없음".into())).show_ui(ui, |ui| {
                        dirty |= ui.selectable_value(sel, None, "없음").changed();
                        for n in &names {
                            dirty |= ui.selectable_value(sel, Some(n.clone()), n).changed();
                        }
                    });
                });
            };
            lut_row(ui, "테크니컬 LUT", "T", &mut self.cfg.tech_on, &mut self.cfg.tech_lut);
            ui.small("   예: V-Log → Rec.709 (카메라 색공간 변환)");
            lut_row(ui, "룩 LUT", "Y", &mut self.cfg.look_on, &mut self.cfg.look_lut);
            ui.small("   색감 LUT (709 입력용)");
            ui.separator();
            dirty |= ui.checkbox(&mut self.cfg.adjust_on, "간단 보정 (B)").changed();
            let a = &mut self.cfg.adjust;
            egui::Grid::new("adj").num_columns(2).show(ui, |ui| {
                ui.label("노출");
                dirty |= ui.add(egui::Slider::new(&mut a.exposure, -3.0..=3.0).step_by(0.1).suffix(" EV")).changed();
                ui.end_row();
                ui.label("대비");
                dirty |= ui.add(egui::Slider::new(&mut a.contrast, -1.0..=1.0).step_by(0.05)).changed();
                ui.end_row();
                ui.label("채도");
                dirty |= ui.add(egui::Slider::new(&mut a.saturation, 0.0..=2.0).step_by(0.05)).changed();
                ui.end_row();
                ui.label("색온도");
                dirty |= ui.add(egui::Slider::new(&mut a.temperature, -1.0..=1.0).step_by(0.05)).on_hover_text("- 차갑게 / + 따뜻하게").changed();
                ui.end_row();
            });
            if ui.button("보정 초기화").clicked() {
                *a = Default::default();
                dirty = true;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong(format!("LUT 보관함 ({}개)", names.len()));
                if ui.button("LUT 불러오기 (.cube)").clicked() {
                    if let Some(files) = rfd::FileDialog::new().add_filter("LUT", &["cube", "CUBE"]).pick_files() {
                        let (mut ok, mut errs) = (0, vec![]);
                        for f in files {
                            match self.luts.import(&f) {
                                Ok(_) => ok += 1,
                                Err(e) => errs.push(e),
                            }
                        }
                        self.status = if errs.is_empty() { format!("LUT {ok}개를 보관함에 넣었습니다") } else { format!("LUT {ok}개 추가, 실패: {}", errs.join(" / ")) };
                        dirty = true;
                    }
                }
            });
            ui.small("불러온 LUT 는 프로그램 안(설정 폴더)에 복사해 두므로 원래 파일을 지워도 됩니다.");
            let mut remove = None;
            egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                for n in &names {
                    ui.horizontal(|ui| {
                        ui.label(n);
                        if ui.small_button("삭제").clicked() {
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
                ui.colored_label(REJECT, e);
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
            self.status = format!("즐겨찾기 {}번 폴더가 비어 있습니다. 왼쪽에서 지정하세요.", slot + 1);
            return;
        }
        let all = t.iter().all(|&i| self.items[i].marks.move_to == Some(slot));
        self.edit_marks(t, |m| m.move_to = if all { None } else { Some(slot) });
    }

    fn toggle_copy(&mut self, t: &[usize], slot: usize) {
        if self.cfg.favorites[slot].is_none() {
            self.status = format!("즐겨찾기 {}번 폴더가 비어 있습니다. 왼쪽에서 지정하세요.", slot + 1);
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
        ui.horizontal(|ui| {
            ui.strong(egui::RichText::new("쎈스컬").color(ACCENT));
            ui.separator();
            let mut changed = false;
            changed |= toggle_chip(ui, &mut self.filters.hide_photos, "사진 숨김");
            changed |= toggle_chip(ui, &mut self.filters.hide_videos, "영상 숨김");
            changed |= toggle_chip(ui, &mut self.filters.hide_rejected, "탈락 숨김");
            changed |= toggle_chip(ui, &mut self.filters.picks_only, "채택만");
            ui.label("별점");
            egui::ComboBox::from_id_salt("minr")
                .width(60.0)
                .selected_text(if self.filters.min_rating == 0 { "전체".to_string() } else { format!("{}★ 이상", self.filters.min_rating) })
                .show_ui(ui, |ui| {
                    for r in 0..=5u8 {
                        let t = if r == 0 { "전체".to_string() } else { format!("{r}★ 이상") };
                        changed |= ui.selectable_value(&mut self.filters.min_rating, r, t).changed();
                    }
                });
            if changed {
                self.rebuild_view();
                self.on_current_changed();
            }
            ui.separator();
            ui.checkbox(&mut self.cfg.auto_advance, "표시 후 다음으로");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let n = self.pending_count();
                let btn = egui::Button::new(egui::RichText::new(format!("적용하기 ({n})")).strong()).fill(if n > 0 { Color32::from_rgb(70, 60, 10) } else { Color32::TRANSPARENT });
                if ui.add_enabled(n > 0, btn).on_hover_text("Ctrl+Enter").clicked() {
                    self.open_apply();
                }
                if ui.button("XML 내보내기").on_hover_text("고른 구간(I/O)을 프리미어·다빈치 시퀀스로").clicked() {
                    self.show_xml = !self.show_xml;
                    self.xml_msg = None;
                }
                let lut_btn = egui::Button::new("LUT · 보정").fill(if self.grade_active { Color32::from_rgb(30, 55, 75) } else { Color32::TRANSPARENT });
                if ui.add(lut_btn).on_hover_text("모니터링용 LUT·노출·대비 (원본에는 적용 안 됨)").clicked() {
                    self.show_grade = !self.show_grade;
                }
                if ui.button("단축키").clicked() {
                    self.show_help = !self.show_help;
                }
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("되돌리기")).on_hover_text("Ctrl+Z").clicked() {
                    self.do_undo();
                }
            });
        });
    }

    fn left_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("폴더 열기").clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.open_folder(d);
                }
            }
            if ui.checkbox(&mut self.cfg.recursive, "하위 폴더 포함").changed() {
                if let Some(f) = self.folder.clone() {
                    self.open_folder(f);
                }
            }
        });
        ui.separator();
        ui.strong("즐겨찾기 폴더");
        ui.small("Alt+번호 이동 · Ctrl+Alt+번호 복사");
        let mut counts = [(0usize, 0usize); 9];
        for it in &self.items {
            if let Some(s) = it.marks.move_to {
                counts[s].0 += 1;
            }
            for &s in &it.marks.copy_to {
                counts[s].1 += 1;
            }
        }
        let t = self.targets();
        for slot in 0..9 {
            ui.horizontal(|ui| {
                ui.monospace(format!("{}", slot + 1));
                let name = self.cfg.favorites[slot]
                    .as_ref()
                    .map(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string()))
                    .unwrap_or_else(|| "—".into());
                let full = self.cfg.favorites[slot].as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "비어 있음 (지정 버튼)".into());
                let r = ui.add(egui::Label::new(egui::RichText::new(name)).truncate().sense(Sense::click())).on_hover_text(full);
                if r.clicked() && self.cfg.favorites[slot].is_some() {
                    self.toggle_move(&t, slot);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.cfg.favorites[slot].is_some() && ui.small_button("x").on_hover_text("지정 해제").clicked() {
                        self.cfg.favorites[slot] = None;
                        self.store.save_config(&self.cfg);
                    }
                    if ui.small_button("지정").clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.cfg.favorites[slot] = Some(d);
                            self.store.save_config(&self.cfg);
                        }
                    }
                    let (m, c) = counts[slot];
                    if c > 0 {
                        ui.colored_label(COPY, format!("복사 {c}"));
                    }
                    if m > 0 {
                        ui.colored_label(MOVE, format!("이동 {m}"));
                    }
                });
            });
        }
        ui.separator();
        ui.strong("폴더");
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            for root in roots() {
                self.tree_node(ui, &root, 0);
            }
        });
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
                    if ui.button(format!("즐겨찾기 {}번으로 지정", s + 1)).clicked() {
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
            ui.label("파일 없음");
            return;
        };
        if self.selected.len() > 1 {
            ui.colored_label(ACCENT, format!("{}개 선택됨 — 단축키가 모두에 적용됩니다", self.selected.len()));
            ui.separator();
        }
        let it = self.items[i].clone();
        ui.heading(egui::RichText::new(it.file_name()).size(16.0));
        egui::Grid::new("info").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
            ui.label("종류");
            ui.label(it.kind.label());
            ui.end_row();
            ui.label("크기");
            ui.label(human_size(it.size));
            ui.end_row();
            ui.label("촬영");
            ui.label(format!("{}{}", it.captured.format("%Y-%m-%d %H:%M:%S"), if it.captured_from_exif { "" } else { " (수정 시각)" }));
            ui.end_row();
            ui.label("폴더");
            ui.add(egui::Label::new(it.path.parent().map(|p| p.display().to_string()).unwrap_or_default()).truncate());
            ui.end_row();
            if it.kind.is_video() {
                match self.probes.get(&it.path) {
                    Some(Ok(v)) => {
                        ui.label("코덱");
                        ui.label(format!("{} {}", v.codec, v.profile));
                        ui.end_row();
                        ui.label("픽셀");
                        ui.label(&v.pix_fmt);
                        ui.end_row();
                        ui.label("해상도");
                        ui.label(format!("{}×{} · {:.3} fps", v.width, v.height, v.fps));
                        ui.end_row();
                        ui.label("길이");
                        ui.label(fmt_time(v.duration));
                        ui.end_row();
                        if let Some(ct) = &v.creation_time {
                            ui.label("기록 시각");
                            ui.label(ct.replace('T', " ").trim_end_matches('Z').split('.').next().unwrap_or("").to_string() + " (UTC)");
                            ui.end_row();
                        }
                        if v.bit_rate > 0 {
                            ui.label("비트레이트");
                            ui.label(format!("{:.0} Mbps", v.bit_rate as f64 / 1e6));
                            ui.end_row();
                        }
                    }
                    Some(Err(e)) => {
                        ui.label("오류");
                        ui.colored_label(REJECT, e);
                        ui.end_row();
                    }
                    None => {
                        ui.label("정보");
                        ui.label("읽는 중…");
                        ui.end_row();
                    }
                }
            }
        });
        if let Some(Ok(v)) = self.probes.get(&it.path) {
            if v.codec == "h264" && v.pix_fmt.contains("422") {
                ui.small("H.264 4:2:2 는 GPU 디코딩이 안 돼 CPU 로 읽습니다. 드래그 중엔 키프레임만 보여 줍니다.");
            }
        }
        ui.separator();

        // 별점
        ui.horizontal(|ui| {
            for r in 1..=5u8 {
                let on = it.marks.rating >= r;
                if ui.add(egui::Button::new(egui::RichText::new("★").size(20.0).color(if on { ACCENT } else { Color32::GRAY })).frame(false)).clicked() {
                    let t = self.targets();
                    let nr = if it.marks.rating == r { 0 } else { r };
                    self.edit_marks(&t, |m| m.rating = nr);
                    self.after_mark();
                }
            }
        });
        ui.horizontal(|ui| {
            let t = self.targets();
            if ui.add(egui::Button::new(egui::RichText::new("채택 P").color(PICK)).selected(it.marks.flag == Flag::Pick)).clicked() {
                let nf = if it.marks.flag == Flag::Pick { Flag::None } else { Flag::Pick };
                self.edit_marks(&t, |m| m.flag = nf);
                self.after_mark();
            }
            if ui.add(egui::Button::new(egui::RichText::new("탈락 X").color(REJECT)).selected(it.marks.flag == Flag::Reject)).clicked() {
                let nf = if it.marks.flag == Flag::Reject { Flag::None } else { Flag::Reject };
                self.edit_marks(&t, |m| m.flag = nf);
                self.after_mark();
            }
        });
        ui.separator();

        // 이름 바꾸기
        ui.strong("이름 바꾸기 (F2)");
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
        ui.small("실제 이름은 '적용하기'에서 바뀝니다. 내보낼 때 규칙 이름도 쓸 수 있어요.");
        ui.separator();

        if it.kind.is_video() {
            self.ranges_panel(ui, i);
        }
        // 예약된 작업
        ui.strong("예약된 작업");
        let m = self.items[i].marks.clone();
        if !m.has_file_ops() && m.rating == it.saved_marks.rating && m.flag == it.saved_marks.flag {
            ui.weak("없음");
        }
        if m.rating != it.saved_marks.rating || m.flag != it.saved_marks.flag {
            ui.label("• 별점/플래그를 XMP 사이드카에 기록");
        }
        if let Some(n) = &m.new_stem {
            ui.horizontal(|ui| {
                ui.label(format!("• 이름 → {n}.{ext}"));
                if ui.small_button("x").clicked() {
                    self.edit_marks(&[i], |m| m.new_stem = None);
                }
            });
        }
        if let Some(s) = m.move_to {
            ui.horizontal(|ui| {
                ui.colored_label(MOVE, format!("• 이동 → {} {}", s + 1, fav_name(&self.cfg, s)));
                if ui.small_button("x").clicked() {
                    self.edit_marks(&[i], |m| m.move_to = None);
                }
            });
        }
        for &s in &m.copy_to {
            ui.horizontal(|ui| {
                ui.colored_label(COPY, format!("• 복사 → {} {}", s + 1, fav_name(&self.cfg, s)));
                if ui.small_button("x").clicked() {
                    self.edit_marks(&[i], |m| m.copy_to.retain(|&x| x != s));
                }
            });
        }
    }

    fn thumb_strip(&mut self, ui: &mut egui::Ui) {
        let h = 96.0;
        let w = h * 16.0 / 9.0;
        let scroll_to = std::mem::take(&mut self.scroll_strip);
        let mut clicked: Option<(usize, Modifiers)> = None;
        egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (pos, &i) in self.view.iter().enumerate() {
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
                        Stroke::new(3.0, ACCENT)
                    } else if self.selected.contains(&i) {
                        Stroke::new(2.0, Color32::from_rgb(200, 200, 255))
                    } else {
                        match it.marks.flag {
                            Flag::Pick => Stroke::new(2.0, PICK),
                            Flag::Reject => Stroke::new(2.0, REJECT),
                            Flag::None => Stroke::new(1.0, Color32::from_gray(60)),
                        }
                    };
                    p.rect_stroke(img_rect, 3.0, stroke, egui::StrokeKind::Inside);
                    // 뱃지
                    let mut badges = String::new();
                    if it.kind.is_video() {
                        badges.push_str("▶ ");
                    }
                    if it.marks.move_to.is_some() {
                        badges.push_str("이동 ");
                    }
                    if !it.marks.copy_to.is_empty() {
                        badges.push_str("복사 ");
                    }
                    if it.marks.new_stem.is_some() {
                        badges.push_str("이름");
                    }
                    if !badges.is_empty() {
                        p.text(img_rect.left_top() + Vec2::new(5.0, 4.0), egui::Align2::LEFT_TOP, badges, egui::FontId::proportional(12.0), Color32::WHITE);
                    }
                    if it.marks.flag != Flag::None {
                        let (c, s) = if it.marks.flag == Flag::Pick { (PICK, "P") } else { (REJECT, "X") };
                        p.text(img_rect.right_top() + Vec2::new(-6.0, 4.0), egui::Align2::RIGHT_TOP, s, egui::FontId::proportional(13.0), c);
                    }
                    let stars = "★".repeat(it.marks.rating as usize);
                    p.text(Pos2::new(rect.left() + 3.0, rect.bottom() - 9.0), egui::Align2::LEFT_CENTER, stars, egui::FontId::proportional(11.0), ACCENT);
                    p.text(Pos2::new(rect.right() - 3.0, rect.bottom() - 9.0), egui::Align2::RIGHT_CENTER, truncate(&it.file_name(), 14), egui::FontId::proportional(10.0), Color32::LIGHT_GRAY);
                    if resp.clicked() {
                        clicked = Some((pos, ui.input(|i| i.modifiers)));
                    }
                }
            });
        });
        if let Some((pos, m)) = clicked {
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
            self.scroll_strip = false;
        }
    }

    fn center(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.cur_item() else {
            ui.centered_and_justified(|ui| {
                ui.label(if self.folder.is_none() { "왼쪽에서 폴더를 여세요" } else { "표시할 파일이 없습니다 (필터 확인)" });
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
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(14.0), REJECT);
            }
            self.overlay_marks(ui, rect, &it);
        }
    }

    fn center_video(&mut self, ui: &mut egui::Ui, it: &MediaItem, ppp: f32) {
        let avail = ui.available_rect_before_wrap();
        let timeline_h = 104.0;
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
            painter.text(img_rect.center(), egui::Align2::CENTER_CENTER, "ffmpeg 가 필요합니다", egui::FontId::proportional(16.0), REJECT);
            return;
        }
        let info = self.cur_info().cloned();
        let Some(info) = info else {
            let msg = match self.probes.get(&it.path) {
                Some(Err(e)) => e.clone(),
                _ => "영상 정보 읽는 중…".into(),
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
        let smooth_play = video::BUILTIN && self.vs.shuttle > 0.0 && self.vs.shuttle <= 1.0;
        let keyframe_only = self.vs.dragging || (self.vs.shuttle != 0.0 && !smooth_play);
        self.request_frame(keyframe_only, max_w);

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
            painter.text(img_rect.center_bottom() - Vec2::new(0.0, 20.0), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(13.0), REJECT);
        }
        self.overlay_marks(ui, img_rect, it);

        self.draw_wave(&painter, wave, &it.path, info.has_audio);
        painter.rect_filled(bar, 3.0, Color32::from_gray(45));
        // 고른 구간·시작점·마커
        let tx = |t: f64| bar.left() + (t / dur).clamp(0.0, 1.0) as f32 * bar.width();
        for r in &it.marks.ranges {
            let band = Rect::from_min_max(Pos2::new(tx(r.start), wave.top()), Pos2::new(tx(r.end).max(tx(r.start) + 2.0), bar.bottom()));
            painter.rect_filled(band, 0.0, RANGE_FILL);
            painter.rect_filled(Rect::from_min_max(Pos2::new(band.left(), bar.top()), Pos2::new(band.right(), bar.bottom())), 2.0, RANGE_IN);
        }
        if let Some(t) = self.vs.mark_in {
            let x = tx(t);
            painter.line_segment([Pos2::new(x, wave.top()), Pos2::new(x, bar.bottom())], Stroke::new(2.0, RANGE_IN));
            painter.text(Pos2::new(x + 3.0, wave.top()), egui::Align2::LEFT_TOP, "IN", egui::FontId::proportional(10.0), RANGE_IN);
        }
        for mk in &it.marks.markers {
            let x = tx(mk.t);
            painter.add(egui::Shape::convex_polygon(vec![Pos2::new(x - 5.0, wave.top() - 7.0), Pos2::new(x + 5.0, wave.top() - 7.0), Pos2::new(x, wave.top() - 1.0)], MARKER, Stroke::NONE));
        }
        let x = bar.left() + (self.vs.pos / dur) as f32 * bar.width();
        painter.line_segment([Pos2::new(x, wave.top()), Pos2::new(x, wave.bottom())], Stroke::new(1.0, ACCENT));
        painter.rect_filled(Rect::from_min_max(bar.min, Pos2::new(x, bar.max.y)), 3.0, Color32::from_gray(80));
        painter.line_segment([Pos2::new(x, bar.top() - 4.0), Pos2::new(x, bar.bottom() + 4.0)], Stroke::new(2.0, ACCENT));
        if resp.hovered() {
            if let Some(h) = resp.hover_pos() {
                let ht = (((h.x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64) * dur;
                painter.line_segment([Pos2::new(h.x, wave.top()), Pos2::new(h.x, bar.bottom())], Stroke::new(1.0, Color32::from_white_alpha(60)));
                painter.text(Pos2::new(h.x, wave.top() + 1.0), egui::Align2::CENTER_TOP, fmt_time(ht), egui::FontId::monospace(11.0), Color32::WHITE);
            }
        }
        let shown = if self.vs.tex.is_some() {
            format!("{} {}", fmt_time(self.vs.tex_t), if self.vs.tex_exact { "정확" } else { "키프레임" })
        } else {
            "…".into()
        };
        let mut speed = if self.vs.shuttle != 0.0 { format!("   ▶ {:+}x", self.vs.shuttle) } else { String::new() };
        if self.player.muted() {
            speed.push_str("   음소거(Shift+M)");
        } else if info.has_audio && self.player.error.is_some() {
            speed.push_str("   소리 장치 없음");
        }
        painter.text(
            Pos2::new(bar.left(), bar.bottom() + 6.0),
            egui::Align2::LEFT_TOP,
            format!("{} / {}{}", fmt_time(self.vs.pos), fmt_time(info.duration), speed),
            egui::FontId::monospace(12.0),
            Color32::WHITE,
        );
        painter.text(Pos2::new(bar.right(), bar.bottom() + 6.0), egui::Align2::RIGHT_TOP, format!("화면: {shown}   J K L · , . · I/O 구간 · M 마커"), egui::FontId::proportional(11.0), Color32::GRAY);
    }

    /// 오디오 파형(구간별 최소/최대). 가장 큰 소리를 높이 꽉 차게 맞춘다.
    fn draw_wave(&self, painter: &egui::Painter, rect: Rect, path: &Path, has_audio: bool) {
        painter.rect_filled(rect, 3.0, Color32::from_gray(24));
        let msg = |m: &str| {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, m, egui::FontId::proportional(11.0), Color32::from_gray(110));
        };
        if !has_audio {
            return msg("오디오 없음");
        }
        let peaks = match self.waves.get(path) {
            Some(Ok(p)) if !p.is_empty() => p,
            Some(Ok(_)) => return,
            Some(Err(e)) => return msg(e),
            None => return msg("파형 읽는 중…"),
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
            painter.line_segment([Pos2::new(x, y0), Pos2::new(x, y1.max(y0 + 1.0))], Stroke::new(1.0, color));
        }
    }

    fn overlay_marks(&self, ui: &egui::Ui, rect: Rect, it: &MediaItem) {
        let p = ui.painter_at(rect);
        let mut x = rect.left() + 10.0;
        let y = rect.top() + 10.0;
        if it.marks.rating > 0 {
            p.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, "★".repeat(it.marks.rating as usize), egui::FontId::proportional(22.0), ACCENT);
            x += 22.0 * it.marks.rating as f32 + 8.0;
        }
        match it.marks.flag {
            Flag::Pick => {
                p.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, "채택", egui::FontId::proportional(20.0), PICK);
            }
            Flag::Reject => {
                p.text(Pos2::new(x, y), egui::Align2::LEFT_TOP, "탈락", egui::FontId::proportional(20.0), REJECT);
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
                ui.heading("적용하기 — 실행 전에 확인하세요");
                ui.label("원본은 지금까지 바뀌지 않았습니다. '실행'을 눌러야 아래 작업이 진행됩니다.");
                ui.separator();
                let mut replan = false;
                replan |= ui.checkbox(&mut self.cfg.write_xmp, "별점·채택/탈락을 XMP 사이드카(.xmp)로 기록").changed();
                ui.checkbox(&mut self.cfg.verify_copy, "복사 후 내용 검증(원본과 한 번 더 비교)");
                ui.checkbox(&mut self.cfg.xml_on_apply, "프리미어·다빈치용 XML 도 같이 만들기 (고른 구간 I/O → 시퀀스)")
                    .on_hover_text("옮기거나 복사한 뒤의 최종 위치로 XML 을 만듭니다. 복사한 클립은 사본을 가리킵니다.\n저장 위치: 파일을 보낸 즐겨찾기 폴더(없으면 지금 폴더)");
                ui.horizontal(|ui| {
                    replan |= ui.checkbox(&mut self.cfg.use_rule, "내보낼 때(이동/복사) 이름 규칙 사용").changed();
                    let r = ui.add_enabled(self.cfg.use_rule, egui::TextEdit::singleline(&mut self.cfg.rename_rule).desired_width(320.0));
                    replan |= r.changed();
                });
                if self.cfg.use_rule {
                    ui.horizontal_wrapped(|ui| {
                        ui.small("태그 넣기:");
                        for (tag, desc) in apply::TAGS {
                            if ui.small_button(*tag).on_hover_text(*desc).clicked() {
                                self.cfg.rename_rule.push_str(tag);
                                replan = true;
                            }
                        }
                    });
                    ui.small("직접 이름을 바꾼 파일은 직접 지은 이름이 우선합니다.");
                }
                ui.separator();
                let copies: Vec<_> = plan.ops.iter().filter(|o| o.kind == apply::OpKind::Copy).collect();
                let moves = plan.ops.iter().filter(|o| o.kind == apply::OpKind::Move).count();
                let renames = plan.ops.iter().filter(|o| o.kind == apply::OpKind::Rename).count();
                let warn = plan.ops.iter().filter(|o| o.warning.is_some()).count();
                ui.horizontal(|ui| {
                    ui.label(format!("XMP 기록 {}개", plan.xmp_writes.len()));
                    ui.separator();
                    ui.colored_label(COPY, format!("복사 {}개 ({})", copies.len(), human_size(copies.iter().map(|o| o.size).sum())));
                    ui.separator();
                    ui.colored_label(MOVE, format!("이동 {moves}개"));
                    ui.separator();
                    ui.label(format!("이름 변경 {renames}개"));
                    if warn > 0 {
                        ui.separator();
                        ui.colored_label(ACCENT, format!("이름 겹침 {warn}개 (번호 붙임)"));
                    }
                });
                for e in &plan.errors {
                    ui.colored_label(REJECT, format!("[오류] {e} — 이 작업은 건너뜁니다"));
                }
                let footer_h = 44.0;
                egui::ScrollArea::vertical().max_height(ui.available_height() - footer_h).auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("plan").striped(true).num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                        ui.strong("작업");
                        ui.strong("원본");
                        ui.strong("대상");
                        ui.strong("");
                        ui.end_row();
                        for op in plan.ops.iter().take(2000) {
                            let c = match op.kind {
                                apply::OpKind::Copy => COPY,
                                apply::OpKind::Move => MOVE,
                                apply::OpKind::Rename => Color32::LIGHT_GRAY,
                            };
                            ui.colored_label(c, op.kind.label());
                            ui.label(op.src.file_name().unwrap_or_default().to_string_lossy());
                            ui.label(op.dest.display().to_string());
                            match &op.warning {
                                Some(w) => ui.colored_label(ACCENT, format!("[겹침] {w}")),
                                None => ui.label(""),
                            };
                            ui.end_row();
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let n = plan.ops.len() + plan.xmp_writes.len();
                    if ui.add_enabled(n > 0, egui::Button::new(egui::RichText::new(format!("실행 ({n}개 작업)")).strong())).clicked() {
                        self.store.save_config(&self.cfg);
                        let prog = Arc::new(Mutex::new(Progress::default()));
                        apply::execute(plan.clone(), self.items.clone(), self.cfg.verify_copy, prog.clone(), ctx.clone());
                        self.apply = ApplyStage::Running(prog);
                        return;
                    }
                    if ui.button("취소 (Esc)").clicked() {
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
                ui.heading(if p.finished { "완료" } else { "실행 중…" });
                let frac = if p.total_bytes > 0 { p.done_bytes as f32 / p.total_bytes as f32 } else if p.finished { 1.0 } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).show_percentage().text(format!("{} / {}  {}", human_size(p.done_bytes), human_size(p.total_bytes), p.current)));
                if p.failures > 0 {
                    ui.colored_label(REJECT, format!("실패 {}건 — 실패한 항목은 표시가 남아 있어 다시 시도할 수 있습니다", p.failures));
                }
                egui::ScrollArea::vertical().max_height(ui.available_height() - 44.0).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                    for l in &p.log {
                        ui.monospace(l);
                    }
                });
                let finished = p.finished;
                drop(p);
                if finished && ui.button("닫기").clicked() {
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
        self.status = format!("적용 완료: 성공 {} · 실패 {}{xml_note}", p.ok_items.len() + p.xmp_ok.len(), p.failures);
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

    fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_help;
        egui::Window::new("단축키").open(&mut open).resizable(false).show(ctx, |ui| {
            egui::Grid::new("keys").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                for (k, d) in [
                    ("← →", "이전/다음 파일"),
                    ("1~5 / 0", "별점 / 별점 지우기"),
                    ("P / X / U", "채택 / 탈락 / 플래그 지우기"),
                    ("Alt+1~9", "즐겨찾기 폴더로 이동 예약(다시 누르면 취소)"),
                    ("Ctrl+Alt+1~9", "즐겨찾기 폴더로 복사 예약"),
                    ("Alt+0 / Ctrl+Alt+0", "이동 / 복사 예약 지우기"),
                    ("F2", "이름 바꾸기"),
                    ("Ctrl+Z", "되돌리기"),
                    ("Ctrl+클릭 / Shift+클릭", "여러 개 선택 → 한꺼번에 적용"),
                    ("Ctrl+A / Esc", "전체 선택 / 선택 해제"),
                    ("J K L", "뒤로 / 정지 / 앞으로 (반복하면 2배씩, 2배 이상은 키프레임만)"),
                    ("Space", "재생/정지 (1배속, 소리 포함)"),
                    ("I / O", "구간 시작 / 끝 (한 클립에 여러 구간 가능)"),
                    ("M", "마커 (메모는 오른쪽 패널)"),
                    ("Ctrl+Shift+X", "이 클립의 구간 모두 지우기"),
                    ("Shift+M", "음소거 켜기/끄기"),
                    ("T / Y / B", "테크니컬 LUT / 룩 LUT / 보정 켜기·끄기 (화면에만)"),
                    (", .", "한 프레임 이동 (Shift = 1초)"),
                    ("타임라인 드래그", "빠른 탐색(키프레임) → 놓으면 정확한 프레임"),
                    ("Ctrl+Enter", "적용하기 화면"),
                ] {
                    ui.monospace(k);
                    ui.label(d);
                    ui.end_row();
                }
            });
        });
        self.show_help = open;
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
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
            egui::Panel::left("left").default_size(250.0).show(ui, |ui| self.left_panel(ui));
            egui::Panel::right("right").default_size(270.0).show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.right_panel(ui));
            });
            egui::Panel::bottom("strip").exact_size(128.0).show(ui, |ui| self.thumb_strip(ui));
            egui::CentralPanel::default().show(ui, |ui| self.center(ui));
        } else {
            egui::CentralPanel::default().show(ui, |ui| self.apply_screen(ui));
        }
        self.help_window(&ctx);
        self.grade_window(&ctx);
        self.xml_window(&ctx);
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
    let r = ui.add(egui::Button::new(label).selected(*v));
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
