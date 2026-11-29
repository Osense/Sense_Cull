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
}

#[repr(C)]
struct ScDec {
    _p: [u8; 0],
}

extern "C" {
    fn sc_open(path: *const c_char, threads: c_int, info: *mut ScInfo, err: *mut c_char, errlen: c_int) -> *mut ScDec;
    fn sc_frame(d: *mut ScDec, t: f64, keyframe_only: c_int, w: c_int, h: c_int, rgb: *mut u8, got_t: *mut f64, err: *mut c_char, errlen: c_int) -> c_int;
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
        };
        Ok(Self { d, info })
    }

    /// (RGB24 바이트, 실제 프레임 시각)
    pub fn frame(&mut self, t: f64, keyframe_only: bool, w: u32, h: u32) -> Result<(Vec<u8>, f64), String> {
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        let mut got = t;
        let mut err = [0 as c_char; 256];
        let r = unsafe { sc_frame(self.d, t, keyframe_only as c_int, w as c_int, h as c_int, rgb.as_mut_ptr(), &mut got, err.as_mut_ptr(), err.len() as c_int) };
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
