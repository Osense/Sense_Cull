//! native/scdec.c (libav 직접 연결) 의 얇은 Rust 래퍼.

use crate::video::VideoInfo;
use std::ffi::{c_char, c_int, CStr, CString};
use std::path::Path;

#[repr(C)]
struct ScInfo {
    duration: f64,
    fps: f64,
    width: i32,
    height: i32,
    bit_rate: i64,
    codec: [c_char; 32],
    profile: [c_char; 64],
    pix_fmt: [c_char; 32],
    creation_time: [c_char; 64],
    has_audio: i32,
}

#[repr(C)]
struct ScDec {
    _p: [u8; 0],
}

extern "C" {
    fn sc_open(path: *const c_char, threads: c_int, info: *mut ScInfo, err: *mut c_char, errlen: c_int) -> *mut ScDec;
    fn sc_keyframes(d: *mut ScDec, out: *mut f64, max: c_int) -> c_int;
    fn sc_frame(d: *mut ScDec, t: f64, flags: c_int, w: c_int, h: c_int, rgb: *mut u8, got_t: *mut f64, err: *mut c_char, errlen: c_int) -> c_int;
    fn sc_close(d: *mut ScDec);
}

fn cstr(b: &[c_char]) -> String {
    unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned()
}

pub struct Decoder {
    d: *mut ScDec,
    pub info: VideoInfo,
}

// 한 번에 한 스레드만 쓴다(스레드 간 이동만 허용)
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn open(p: &Path, threads: usize) -> Result<Self, String> {
        let cpath = CString::new(p.to_string_lossy().as_bytes()).map_err(|_| "경로에 NUL 문자")?;
        let mut info: ScInfo = unsafe { std::mem::zeroed() };
        let mut err = [0 as c_char; 256];
        let d = unsafe { sc_open(cpath.as_ptr(), threads as c_int, &mut info, err.as_mut_ptr(), err.len() as c_int) };
        if d.is_null() {
            return Err(cstr(&err));
        }
        let info = VideoInfo {
            duration: info.duration,
            fps: info.fps,
            width: info.width.max(0) as u32,
            height: info.height.max(0) as u32,
            codec: cstr(&info.codec),
            pix_fmt: cstr(&info.pix_fmt),
            profile: cstr(&info.profile),
            bit_rate: info.bit_rate.max(0) as u64,
            creation_time: Some(cstr(&info.creation_time)).filter(|s| !s.is_empty()),
            has_audio: info.has_audio != 0,
        };
        Ok(Self { d, info })
    }

    /// 키프레임 시각들(컨테이너 색인). 색인이 없으면 빈 목록.
    pub fn keyframes(&mut self) -> Vec<f64> {
        let mut v = vec![0f64; 200_000];
        let n = unsafe { sc_keyframes(self.d, v.as_mut_ptr(), v.len() as c_int) }.max(0) as usize;
        v.truncate(n);
        v.sort_by(|a, b| a.total_cmp(b));
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        v
    }

    /// (RGB24 바이트, 실제 프레임 시각)
    pub fn frame(&mut self, t: f64, flags: u32, w: u32, h: u32) -> Result<(Vec<u8>, f64), String> {
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        let mut got = t;
        let mut err = [0 as c_char; 256];
        let r = unsafe { sc_frame(self.d, t, flags as c_int, w as c_int, h as c_int, rgb.as_mut_ptr(), &mut got, err.as_mut_ptr(), err.len() as c_int) };
        if r < 0 {
            return Err(cstr(&err));
        }
        Ok((rgb, got))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { sc_close(self.d) }
    }
}

#[repr(C)]
struct ScAudio {
    _p: [u8; 0],
}

extern "C" {
    fn sc_audio_open(path: *const c_char, out_rate: c_int, out_ch: c_int, duration: *mut f64, err: *mut c_char, errlen: c_int) -> *mut ScAudio;
    fn sc_audio_seek(a: *mut ScAudio, t: f64) -> c_int;
    fn sc_audio_read(a: *mut ScAudio, out: *mut f32, max_frames: c_int) -> c_int;
    fn sc_audio_close(a: *mut ScAudio);
    fn sc_audio_channels(a: *mut ScAudio) -> c_int;
}

/// 오디오 디코더: 원하는 샘플레이트·채널의 f32 로 변환해 준다.
pub struct AudioDecoder {
    a: *mut ScAudio,
    pub channels: usize,
    pub duration: f64,
}

unsafe impl Send for AudioDecoder {}

impl AudioDecoder {
    /// 오디오가 없으면 Err("오디오 없음")
    pub fn open(p: &Path, rate: u32, channels: usize) -> Result<Self, String> {
        let cpath = CString::new(p.to_string_lossy().as_bytes()).map_err(|_| "경로에 NUL 문자")?;
        let mut err = [0 as c_char; 256];
        let mut duration = 0.0;
        let a = unsafe { sc_audio_open(cpath.as_ptr(), rate as c_int, channels as c_int, &mut duration, err.as_mut_ptr(), err.len() as c_int) };
        if a.is_null() {
            return Err(cstr(&err));
        }
        // channels 0 = 원본 채널 수
        let channels = unsafe { sc_audio_channels(a) }.max(1) as usize;
        Ok(Self { a, channels, duration })
    }
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn seek(&mut self, t: f64) {
        unsafe { sc_audio_seek(self.a, t) };
    }
    /// buf 에 채운 프레임 수(0 = 끝)
    pub fn read(&mut self, buf: &mut [f32]) -> usize {
        let max = (buf.len() / self.channels) as c_int;
        let n = unsafe { sc_audio_read(self.a, buf.as_mut_ptr(), max) };
        n.max(0) as usize
    }
}

impl Drop for AudioDecoder {
    fn drop(&mut self) {
        unsafe { sc_audio_close(self.a) }
    }
}
