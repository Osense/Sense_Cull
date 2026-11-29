//! 백그라운드 디코딩. UI 스레드는 절대 디코딩하지 않는다.
//!
//! - `front` 슬롯: 지금 보고 있는 미리보기/프레임. **최신 요청만** 남기고 이전 요청은 버린다
//!   (스크러빙 중에 밀린 요청이 쌓이지 않게).
//! - `back` 큐: 썸네일, 영상 정보, 이웃 파일 미리 읽기. 작업 스레드 2개.

use crate::model::Kind;
use crate::{photo, video};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Debug)]
pub enum Job {
    Thumb { path: PathBuf, kind: Kind },
    Preview { path: PathBuf, kind: Kind, max_side: u32 },
    Probe { path: PathBuf },
    Waveform { path: PathBuf },
    Frame { path: PathBuf, t: f64, keyframe_only: bool, w: u32, h: u32, seq: u64 },
}

pub struct Img {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
}

pub enum Done {
    Thumb { path: PathBuf, img: Result<Img, String> },
    Preview { path: PathBuf, max_side: u32, img: Result<Img, String> },
    Probe { path: PathBuf, info: Result<video::VideoInfo, String> },
    Waveform { path: PathBuf, peaks: Result<crate::audio::Peaks, String> },
    Frame { path: PathBuf, t: f64, keyframe_only: bool, seq: u64, img: Result<Img, String> },
}

#[derive(Default)]
struct Queues {
    front: Option<Job>,
    back: VecDeque<Job>,
    quit: bool,
}

pub struct Loader {
    q: Arc<(Mutex<Queues>, Condvar)>,
    rx: std::sync::mpsc::Receiver<Done>,
}

impl Loader {
    pub fn new(ctx: eframe::egui::Context, cache_dir: Option<PathBuf>) -> Self {
        let q = Arc::new((Mutex::new(Queues::default()), Condvar::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        // 화면용 스레드: ffmpeg 내장이면 1개(디코더를 열어 두고 이어서 디코딩), 외부 실행이면 2개(실행 지연 겹치기)
        let n_front = if video::BUILTIN { 1 } else { 2 };
        for i in 0..n_front + 2 {
            let front = i < n_front;
            let q = q.clone();
            let tx = tx.clone();
            let ctx = ctx.clone();
            let cache = cache_dir.clone();
            std::thread::Builder::new()
                .name(format!("loader-{i}"))
                .spawn(move || worker(front, q, tx, ctx, cache))
                .expect("thread");
        }
        Self { q, rx }
    }

    /// 화면에 띄울 작업. 이전 대기 작업은 버려진다.
    pub fn front(&self, job: Job) {
        let (m, cv) = &*self.q;
        m.lock().unwrap().front = Some(job);
        cv.notify_all();
    }

    pub fn back(&self, job: Job, urgent: bool) {
        let (m, cv) = &*self.q;
        let mut g = m.lock().unwrap();
        if urgent { g.back.push_front(job) } else { g.back.push_back(job) }
        cv.notify_all();
    }

    pub fn clear_back(&self) {
        self.q.0.lock().unwrap().back.clear();
    }

    pub fn poll(&self) -> impl Iterator<Item = Done> + '_ {
        self.rx.try_iter()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        let (m, cv) = &*self.q;
        m.lock().unwrap().quit = true;
        cv.notify_all();
    }
}

fn worker(front: bool, q: Arc<(Mutex<Queues>, Condvar)>, tx: std::sync::mpsc::Sender<Done>, ctx: eframe::egui::Context, cache: Option<PathBuf>) {
    loop {
        let job = {
            let (m, cv) = &*q;
            let mut g = m.lock().unwrap();
            loop {
                if g.quit {
                    return;
                }
                // 앞 작업 스레드는 front 우선, 뒤 작업 스레드는 back 만(front 가 비었으면 도와줌 X: 응답성 유지)
                let j = if front { g.front.take().or_else(|| g.back.pop_front()) } else { g.back.pop_front() };
                if let Some(j) = j {
                    break j;
                }
                g = cv.wait(g).unwrap();
            }
        };
        let done = run(job, cache.as_deref());
        if tx.send(done).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn to_img(d: image::DynamicImage) -> Img {
    let rgb = d.to_rgb8();
    Img { w: rgb.width() as usize, h: rgb.height() as usize, rgb: rgb.into_raw() }
}

pub const THUMB_SIDE: u32 = 256;

fn run(job: Job, cache: Option<&Path>) -> Done {
    match job {
        Job::Thumb { path, kind } => {
            let img = thumb(&path, kind, cache);
            Done::Thumb { path, img }
        }
        Job::Preview { path, kind, max_side } => {
            let img = photo::load_preview(&path, kind == Kind::Raw, max_side).map(to_img);
            Done::Preview { path, max_side, img }
        }
        Job::Probe { path } => {
            let info = video::probe(&path);
            Done::Probe { path, info }
        }
        Job::Waveform { path } => {
            let peaks = waveform_cached(&path, cache);
            Done::Waveform { path, peaks }
        }
        Job::Frame { path, t, keyframe_only, w, h, seq } => {
            match video::grab(&path, t, keyframe_only, w, h) {
                Ok((rgb, got)) => Done::Frame { path, t: got, keyframe_only, seq, img: Ok(Img { w: w as usize, h: h as usize, rgb }) },
                Err(e) => Done::Frame { path, t, keyframe_only, seq, img: Err(e) },
            }
        }
    }
}

/// 캐시 파일 이름: 경로 + 크기 + 수정 시각 해시
fn cache_key(path: &Path, cache: Option<&Path>, ext: &str) -> Option<PathBuf> {
    let c = cache?;
    let md = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    md.len().hash(&mut h);
    md.modified().ok().hash(&mut h);
    Some(c.join(format!("{:016x}.{ext}", h.finish())))
}

/// 파형 + 디스크 캐시
fn waveform_cached(path: &Path, cache: Option<&Path>) -> Result<crate::audio::Peaks, String> {
    let key = cache_key(path, cache, "wave");
    if let Some(bytes) = key.as_ref().and_then(|k| std::fs::read(k).ok()) {
        if bytes.len() == crate::audio::WAVE_BINS * 8 {
            let f = |i: usize| f32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
            return Ok((0..crate::audio::WAVE_BINS).map(|i| (f(i * 8), f(i * 8 + 4))).collect());
        }
    }
    let peaks = crate::audio::waveform(path)?;
    if let Some(k) = &key {
        let mut b = Vec::with_capacity(peaks.len() * 8);
        for (lo, hi) in &peaks {
            b.extend_from_slice(&lo.to_le_bytes());
            b.extend_from_slice(&hi.to_le_bytes());
        }
        let _ = std::fs::write(k, b);
    }
    Ok(peaks)
}

/// 썸네일 + 디스크 캐시(작은 JPEG). 두 번째 열 때는 거의 즉시 뜬다.
fn thumb(path: &Path, kind: Kind, cache: Option<&Path>) -> Result<Img, String> {
    let key = cache_key(path, cache, "jpg");
    if let Some(k) = &key {
        if let Ok(img) = image::open(k) {
            return Ok(to_img(img));
        }
    }
    let img = if kind.is_video() {
        let info = video::probe(path)?;
        let (w, h) = video::out_size(&info, THUMB_SIDE);
        let t = (info.duration * 0.1).min(1.0);
        let (rgb, _) = video::grab_once(path, t, true, w, h).or_else(|_| video::grab_once(path, 0.0, true, w, h))?;
        image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, rgb).ok_or(crate::i18n::tr("크기 불일치", "Size mismatch"))?)
    } else {
        photo::load_thumb(path, kind == Kind::Raw, THUMB_SIDE)?
    };
    if let Some(k) = &key {
        let _ = img.to_rgb8().save_with_format(k, image::ImageFormat::Jpeg);
    }
    Ok(to_img(img))
}
