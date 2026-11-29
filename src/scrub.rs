//! 드래그(스크러빙)용 키프레임 미리 읽기.
//!
//! 영상을 고르면 뒤에서 키프레임만 작은 크기로 차례로 디코딩해 메모리에 JPEG 로 들고 있는다.
//! 타임라인을 끌 때 이미 읽어 둔 구간은 디코딩 없이 바로 보여 준다(놓으면 원래대로 정확한 프레임).
//! 4K 키프레임 하나 ≈ 30ms 이므로 1분짜리 클립(키프레임 약 120개)은 몇 초면 다 찬다.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// 미리 읽기 크기(가로). 드래그 중에는 움직이므로 이 정도면 충분하다.
pub const W: u32 = 640;

struct Inner {
    /// (실제 프레임 시각, JPEG)
    frames: Mutex<Vec<(f64, Vec<u8>)>>,
    stop: AtomicBool,
    total: AtomicUsize,
}

pub struct Scrub {
    pub path: PathBuf,
    inner: Arc<Inner>,
}

impl Scrub {
    /// `info` 의 영상을 백그라운드에서 읽기 시작. 키프레임 색인이 없는 형식이면 None.
    pub fn start(path: &Path, info: &crate::video::VideoInfo, ctx: eframe::egui::Context) -> Option<Scrub> {
        if !crate::video::BUILTIN {
            return None;
        }
        let size = crate::video::out_size(info, W);
        let inner = Arc::new(Inner { frames: Mutex::new(vec![]), stop: AtomicBool::new(false), total: AtomicUsize::new(0) });
        let (p, inn) = (path.to_path_buf(), inner.clone());
        std::thread::Builder::new()
            .name("scrub".into())
            .spawn(move || {
                #[cfg(sc_libav)]
                run(&p, size, &inn, &ctx);
                #[cfg(not(sc_libav))]
                let _ = (&p, &inn, &ctx, size);
            })
            .ok()?;
        Some(Scrub { path: path.to_path_buf(), inner })
    }

    /// t 직전의 미리 읽은 키프레임(JPEG). 다음 키프레임까지 아직 안 읽었으면 None
    /// (틀린 그림을 보여 주지 않도록, t 를 사이에 둔 두 키프레임이 모두 있을 때만 돌려준다).
    pub fn get(&self, t: f64) -> Option<(f64, Vec<u8>)> {
        let f = self.inner.frames.lock().unwrap();
        let i = f.partition_point(|(ft, _)| *ft <= t + 1e-3);
        if i == 0 {
            return None;
        }
        let done = self.inner.total.load(Ordering::Relaxed) > 0 && f.len() >= self.inner.total.load(Ordering::Relaxed);
        if i == f.len() && !done {
            return None; // 뒤쪽은 아직
        }
        Some(f[i - 1].clone())
    }

    /// (읽은 수, 전체)
    pub fn progress(&self) -> (usize, usize) {
        (self.inner.frames.lock().unwrap().len(), self.inner.total.load(Ordering::Relaxed))
    }
}

impl Drop for Scrub {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(sc_libav)]
fn run(path: &Path, (w, h): (u32, u32), inner: &Inner, ctx: &eframe::egui::Context) {
    use image::codecs::jpeg::JpegEncoder;
    // 화면용 디코더와 CPU 를 나눠 쓰도록 스레드 1개
    let Ok(mut dec) = crate::libav::Decoder::open(path, 1) else { return };
    let kfs = dec.keyframes();
    if kfs.len() < 2 {
        return;
    }
    inner.total.store(kfs.len(), Ordering::Relaxed);
    let mut last_got = f64::NEG_INFINITY;
    for (k, &t) in kfs.iter().enumerate() {
        if inner.stop.load(Ordering::Relaxed) {
            return;
        }
        // 색인 시각이 디코딩 순서 기준일 수 있어 살짝 뒤를 요청한다
        let Ok((rgb, got)) = dec.frame(t + 0.02, crate::video::KEY, w, h) else { continue };
        if got <= last_got + 1e-4 {
            inner.total.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        last_got = got;
        let mut jpg = Vec::with_capacity(40_000);
        if JpegEncoder::new_with_quality(&mut jpg, 80).encode(&rgb, w, h, image::ExtendedColorType::Rgb8).is_ok() {
            let mut f = inner.frames.lock().unwrap();
            let i = f.partition_point(|(ft, _)| *ft < got);
            f.insert(i, (got, jpg));
        }
        if k % 16 == 0 {
            ctx.request_repaint();
        }
    }
    // 중복 제거로 줄어든 전체 개수를 실제 개수로 맞춘다
    let n = inner.frames.lock().unwrap().len();
    inner.total.store(n, Ordering::Relaxed);
    ctx.request_repaint();
}

/// JPEG → (w, h, RGB)
pub fn decode(jpg: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let img = image::load_from_memory_with_format(jpg, image::ImageFormat::Jpeg).ok()?.to_rgb8();
    Some((img.width() as usize, img.height() as usize, img.into_raw()))
}
