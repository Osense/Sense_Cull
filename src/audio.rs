//! 소리 재생(1배속일 때)과 오디오 파형.
//!
//! - 재생: 별도 스레드가 디코딩해 0.5초 정도 미리 채워 두고, 사운드카드 콜백이 꺼내 쓴다.
//!   재생 중에는 **소리 시계**(실제로 스피커로 나간 샘플 수)에 영상 위치를 맞춘다.
//! - 파형: 오디오만 낮은 샘플레이트(모노 4kHz)로 한 번 쭉 디코딩해서 구간별 최대/최소를 뽑는다.
//!   영상 데이터는 건너뛰므로 영상 디코딩보다 훨씬 가볍다. 결과는 디스크에 캐시.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const WAVE_BINS: usize = 2400;

/// 구간별 (최소, 최대) 진폭, -1..1
pub type Peaks = Vec<(f32, f32)>;

#[derive(Default)]
struct Shared {
    buf: Mutex<VecDeque<f32>>,
    played: AtomicU64, // 스피커로 나간 프레임 수
    playing: AtomicBool,
    muted: AtomicBool,
    started: AtomicBool, // 첫 샘플이 나갔는지
    feeding: AtomicBool, // 디코딩 스레드가 아직 채우는 중인지
}

pub struct Player {
    #[allow(dead_code)]
    stream: Option<cpal::Stream>,
    shared: Arc<Shared>,
    rate: u32,
    channels: usize,
    stop_feeder: Option<Arc<AtomicBool>>,
    start_t: f64,
    started_at: std::time::Instant,
    /// 출력 장치를 못 열었을 때 이유(상태 표시용)
    pub error: Option<String>,
}

impl Player {
    pub fn new() -> Self {
        let shared = Arc::new(Shared::default());
        let (stream, rate, channels, error) = match open_output(shared.clone()) {
            Ok((s, r, c)) => (Some(s), r, c, None),
            Err(e) => (None, 48000, 2, Some(e)),
        };
        Self { stream, shared, rate, channels, stop_feeder: None, start_t: 0.0, started_at: std::time::Instant::now(), error }
    }

    pub fn available(&self) -> bool {
        self.stream.is_some() && cfg!(sc_libav)
    }

    pub fn muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }
    pub fn set_muted(&self, m: bool) {
        self.shared.muted.store(m, Ordering::Relaxed);
    }

    /// t 초부터 재생 시작
    pub fn play(&mut self, path: &Path, t: f64) {
        self.stop();
        if !self.available() {
            return;
        }
        self.start_t = t;
        self.started_at = std::time::Instant::now();
        self.shared.feeding.store(true, Ordering::Relaxed);
        self.shared.played.store(0, Ordering::Relaxed);
        self.shared.started.store(false, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        self.stop_feeder = Some(stop.clone());
        let shared = self.shared.clone();
        let (rate, ch, path) = (self.rate, self.channels, path.to_path_buf());
        shared.playing.store(true, Ordering::Relaxed);
        std::thread::Builder::new().name("audio-feed".into()).spawn(move || feed(path, t, rate, ch, shared, stop)).ok();
    }

    pub fn stop(&mut self) {
        if let Some(s) = self.stop_feeder.take() {
            s.store(true, Ordering::Relaxed);
        }
        self.shared.playing.store(false, Ordering::Relaxed);
        self.shared.buf.lock().unwrap().clear();
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    /// 소리 시계(초). 영상 위치를 여기에 맞춘다.
    /// 소리가 시작되기 전(최대 0.4초)에는 시작 위치에 멈춰 기다리고,
    /// 소리가 끝났거나(오디오가 영상보다 짧음) 장치가 멈춰 나오지 않으면 None → 화면 시계로 진행.
    pub fn clock(&self) -> Option<f64> {
        if !self.is_playing() {
            return None;
        }
        let s = &self.shared;
        if !s.started.load(Ordering::Relaxed) {
            return (self.started_at.elapsed().as_secs_f64() < 0.4).then_some(self.start_t);
        }
        if !s.feeding.load(Ordering::Relaxed) && s.buf.lock().unwrap().is_empty() {
            return None;
        }
        Some(self.start_t + s.played.load(Ordering::Relaxed) as f64 / self.rate as f64)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

fn open_output(shared: Arc<Shared>) -> Result<(cpal::Stream, u32, usize), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let dev = host.default_output_device().ok_or(crate::i18n::tr("소리 출력 장치 없음", "No audio output device"))?;
    let sup = dev.default_output_config().map_err(|e| e.to_string())?;
    let cfg = sup.config();
    let (rate, ch) = (cfg.sample_rate, cfg.channels as usize);
    let err_cb = |e| eprintln!("오디오 출력 오류: {e}");
    let stream = match sup.sample_format() {
        cpal::SampleFormat::F32 => dev.build_output_stream::<f32, _, _>(cfg, move |out, _| fill(out, &shared, ch, |v| v), err_cb, None),
        cpal::SampleFormat::I16 => dev.build_output_stream::<i16, _, _>(cfg, move |out, _| fill(out, &shared, ch, |v| (v * 32767.0) as i16), err_cb, None),
        f => return Err(t!("지원하지 않는 출력 형식 {f:?}", "Unsupported output format {f:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rate, ch))
}

fn fill<T: Copy + Default>(out: &mut [T], s: &Shared, ch: usize, conv: impl Fn(f32) -> T) {
    let playing = s.playing.load(Ordering::Relaxed);
    let muted = s.muted.load(Ordering::Relaxed);
    let mut taken = 0usize;
    if playing {
        let mut buf = s.buf.lock().unwrap();
        for o in out.iter_mut() {
            match buf.pop_front() {
                Some(v) => {
                    *o = if muted { T::default() } else { conv(v.clamp(-1.0, 1.0)) };
                    taken += 1;
                }
                None => *o = T::default(),
            }
        }
    } else {
        out.iter_mut().for_each(|o| *o = T::default());
    }
    if taken > 0 {
        s.started.store(true, Ordering::Relaxed);
        s.played.fetch_add((taken / ch) as u64, Ordering::Relaxed);
    }
}

#[cfg(sc_libav)]
fn feed(path: PathBuf, t: f64, rate: u32, ch: usize, s: Arc<Shared>, stop: Arc<AtomicBool>) {
    let Ok(mut dec) = crate::libav::AudioDecoder::open(&path, rate, ch) else {
        s.feeding.store(false, Ordering::Relaxed);
        return;
    };
    dec.seek(t);
    let ahead = rate as usize * ch / 2; // 0.5초
    let mut chunk = vec![0f32; 1024 * ch];
    while !stop.load(Ordering::Relaxed) {
        if s.buf.lock().unwrap().len() >= ahead {
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        let n = dec.read(&mut chunk);
        if n == 0 {
            break;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        s.buf.lock().unwrap().extend(&chunk[..n * ch]);
    }
    if !stop.load(Ordering::Relaxed) {
        s.feeding.store(false, Ordering::Relaxed);
    }
}

#[cfg(not(sc_libav))]
fn feed(_: PathBuf, _: f64, _: u32, _: usize, s: Arc<Shared>, _: Arc<AtomicBool>) {
    s.feeding.store(false, Ordering::Relaxed);
}

/// 소리가 찢어졌다고(클리핑) 볼 기준. 리샘플링으로 조금 깎이므로 -0.13dBFS.
pub const CLIP_LEVEL: f32 = 0.985;

/// 클리핑 구간들 (시작, 끝) — 전체 길이 대비 0..1
pub fn clip_regions(peaks: &[(f32, f32)]) -> Vec<(f64, f64)> {
    let n = peaks.len().max(1) as f64;
    let mut out: Vec<(f64, f64)> = vec![];
    for (i, &(lo, hi)) in peaks.iter().enumerate() {
        if lo.abs().max(hi.abs()) >= CLIP_LEVEL {
            let (a, b) = (i as f64 / n, (i + 1) as f64 / n);
            match out.last_mut() {
                // 붙어 있거나 아주 가까우면(0.5% 이내) 한 구간으로
                Some(l) if a - l.1 < 0.005 => l.1 = b,
                _ => out.push((a, b)),
            }
        }
    }
    out
}

/// 파형 계산(백그라운드 스레드에서 호출). 오디오가 없으면 Err.
pub fn waveform(path: &Path) -> Result<Peaks, String> {
    #[cfg(sc_libav)]
    {
        const RATE: u32 = 4000;
        // 원본 채널 그대로 읽는다: 한쪽 채널만 찢어져도 피크 경고가 나오게(섞으면 레벨이 바뀜)
        let mut dec = crate::libav::AudioDecoder::open(path, RATE, 0)?;
        let ch = dec.channels();
        let total = (dec.duration * RATE as f64).max(1.0);
        let mut peaks = vec![(0f32, 0f32); WAVE_BINS];
        let mut buf = vec![0f32; 8192];
        let mut idx = 0usize;
        loop {
            let n = dec.read(&mut buf);
            if n == 0 {
                break;
            }
            for &v in &buf[..n * ch] {
                let b = (((idx / ch) as f64 / total) * WAVE_BINS as f64) as usize;
                if let Some(p) = peaks.get_mut(b.min(WAVE_BINS - 1)) {
                    p.0 = p.0.min(v);
                    p.1 = p.1.max(v);
                }
                idx += 1;
            }
        }
        Ok(peaks)
    }
    #[cfg(not(sc_libav))]
    {
        let _ = path;
        Err("파형은 ffmpeg 내장 빌드에서만".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn clips() {
        let mut p = vec![(-0.2f32, 0.2f32); 1000];
        p[100] = (-1.0, 0.99);
        p[102] = (-0.5, 1.0);
        p[800] = (-0.99, 0.3);
        let r = super::clip_regions(&p);
        assert_eq!(r.len(), 2);
        assert!((r[0].0 - 0.1).abs() < 1e-9 && (r[0].1 - 0.103).abs() < 1e-9);
    }

    /// SC_WAVE=파일 cargo test wave_file -- --ignored --nocapture
    #[test]
    #[ignore]
    fn wave_file() {
        let p = std::env::var("SC_WAVE").unwrap();
        let t = std::time::Instant::now();
        let w = super::waveform(std::path::Path::new(&p));
        let w = w.unwrap();
        let max = w.iter().map(|(l, h)| l.abs().max(h.abs())).fold(0.0f32, f32::max);
        println!("{} bins, max {max}, clips {:?}, {:?}", w.len(), super::clip_regions(&w).len(), t.elapsed());
    }
}
