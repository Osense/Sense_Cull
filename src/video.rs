//! 영상 프레임 가져오기.
//!
//! 사용자 장비(H.264 4:2:2 10bit, GPU 디코딩 불가)를 기준으로 한 전략:
//! - 드래그·빠른 셔틀: **키프레임만** 디코딩 → 빠름
//! - 멈춤·프레임 이동·1배속 재생: 정확한 프레임. 바로 앞에서 이어지면 다시 찾지 않고 이어서 디코딩
//! - 항상 **화면 크기로 줄여서** 받는다(4K 전체를 UI 로 넘기지 않음)
//!
//! 배포 빌드는 ffmpeg 라이브러리를 exe 안에 정적 링크한다(`libav.rs`, `native/scdec.c`).
//! 파일을 열어 둔 채 탐색하므로 프레임마다 프로그램을 새로 띄우던 초안보다 훨씬 빠르다.
//! 라이브러리 없이 빌드하면(개발용) 외부 ffmpeg 실행 파일을 쓴다.

#[cfg(sc_libav)]
use std::cell::RefCell;
#[cfg(sc_libav)]
use std::path::PathBuf;
use std::path::Path;

#[derive(Clone, Debug, Default)]
pub struct VideoInfo {
    pub duration: f64,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub pix_fmt: String,
    pub profile: String,
    pub bit_rate: u64,
    pub creation_time: Option<String>,
    pub has_audio: bool,
}

impl VideoInfo {
    pub fn frame_dur(&self) -> f64 {
        if self.fps > 0.0 { 1.0 / self.fps } else { 1.0 / 30.0 }
    }
}

/// 프레임 요청 방식(비트 조합)
/// 키프레임만(가장 빠름, 드래그용)
pub const KEY: u32 = 1;
/// 디블로킹(루프 필터) 생략: 디코딩이 빨라지고 화질이 아주 약간 거칠어짐
pub const FAST: u32 = 2;
/// 참조 안 되는 프레임(B 프레임) 건너뜀: 빠른 재생용
pub const NONREF: u32 = 4;

/// ffmpeg 가 exe 안에 들어 있는지
pub const BUILTIN: bool = cfg!(sc_libav);

/// 출력 크기: 원본 비율 유지, 가로 `max_w` 이하, 짝수.
pub fn out_size(info: &VideoInfo, max_w: u32) -> (u32, u32) {
    let (sw, sh) = (info.width.max(2), info.height.max(2));
    let w = max_w.min(sw).max(16) & !1;
    let h = ((sh as f64 * w as f64 / sw as f64).round() as u32).max(2) & !1;
    (w, h)
}

pub fn available() -> bool {
    BUILTIN || external::ffmpeg_available()
}

/// 디코딩 스레드 수. 스레드마다 4K 프레임 버퍼를 잡으므로 상한을 둔다.
#[cfg(sc_libav)]
fn decode_threads(heavy: bool) -> usize {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    if heavy { n.clamp(2, 8) } else { 2 }
}

pub fn probe(p: &Path) -> Result<VideoInfo, String> {
    #[cfg(sc_libav)]
    {
        crate::libav::Decoder::open(p, 1).map(|d| d.info.clone())
    }
    #[cfg(not(sc_libav))]
    {
        external::probe(p)
    }
}

/// 한 번만 쓰는 프레임(썸네일용). 파일을 열고 바로 닫는다.
pub fn grab_once(p: &Path, t: f64, flags: u32, w: u32, h: u32) -> Result<(Vec<u8>, f64), String> {
    #[cfg(sc_libav)]
    {
        crate::libav::Decoder::open(p, decode_threads(false))?.frame(t, flags, w, h)
    }
    #[cfg(not(sc_libav))]
    {
        external::grab(p, t, flags & KEY != 0, w, h)
    }
}

#[cfg(sc_libav)]
thread_local! {
    /// 화면용 작업 스레드가 지금 보고 있는 파일의 디코더를 열어 둔다.
    static OPEN: RefCell<Option<(PathBuf, crate::libav::Decoder)>> = const { RefCell::new(None) };
}

/// 화면에 띄울 프레임. 같은 파일이면 디코더를 재사용해 이어서 디코딩한다.
pub fn grab(p: &Path, t: f64, flags: u32, w: u32, h: u32) -> Result<(Vec<u8>, f64), String> {
    #[cfg(sc_libav)]
    {
        OPEN.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.as_ref().map(|(q, _)| q.as_path()) != Some(p) {
                *slot = None; // 이전 파일 디코더 먼저 닫기(메모리)
                *slot = Some((p.to_path_buf(), crate::libav::Decoder::open(p, decode_threads(true))?));
            }
            slot.as_mut().unwrap().1.frame(t, flags, w, h)
        })
    }
    #[cfg(not(sc_libav))]
    {
        external::grab(p, t, flags & KEY != 0, w, h)
    }
}

/// 다른 파일로 넘어가면 열어 둔 디코더를 닫는다(메모리 반환).
#[allow(dead_code)]
pub fn close_open() {
    #[cfg(sc_libav)]
    OPEN.with(|c| *c.borrow_mut() = None);
}

/// 개발용 대체 경로: ffmpeg 라이브러리 없이 빌드했을 때 외부 ffmpeg/ffprobe 실행 파일 사용.
#[cfg_attr(sc_libav, allow(dead_code))]
mod external {
    use super::VideoInfo;
    use serde::Deserialize;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;

    /// ffmpeg 위치: 실행 파일 옆 → 실행 파일 옆 ffmpeg/bin → PATH
    pub fn tool(name: &str) -> PathBuf {
        let exe_name = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
        if let Ok(me) = std::env::current_exe() {
            if let Some(dir) = me.parent() {
                for cand in [dir.join(&exe_name), dir.join("ffmpeg").join("bin").join(&exe_name), dir.join("ffmpeg").join(&exe_name)] {
                    if cand.is_file() {
                        return cand;
                    }
                }
            }
        }
        PathBuf::from(exe_name)
    }

    pub fn ffmpeg_available() -> bool {
        static OK: OnceLock<bool> = OnceLock::new();
        *OK.get_or_init(|| quiet(Command::new(tool("ffmpeg"))).arg("-version").output().is_ok_and(|o| o.status.success()))
    }

    /// 윈도우에서 콘솔 창이 번쩍이지 않게
    fn quiet(mut c: Command) -> Command {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c.stdin(Stdio::null());
        c
    }

    #[derive(Deserialize)]
    struct Probe {
        #[serde(default)]
        streams: Vec<PStream>,
        format: Option<PFormat>,
    }
    #[derive(Deserialize)]
    struct PStream {
        codec_name: Option<String>,
        profile: Option<String>,
        pix_fmt: Option<String>,
        width: Option<u32>,
        height: Option<u32>,
        avg_frame_rate: Option<String>,
        r_frame_rate: Option<String>,
    }
    #[derive(Deserialize)]
    struct PFormat {
        duration: Option<String>,
        bit_rate: Option<String>,
        #[serde(default)]
        tags: std::collections::HashMap<String, String>,
    }

    fn parse_rate(s: &str) -> f64 {
        match s.split_once('/') {
            Some((a, b)) => {
                let (a, b) = (a.parse::<f64>().unwrap_or(0.0), b.parse::<f64>().unwrap_or(0.0));
                if b > 0.0 { a / b } else { 0.0 }
            }
            None => s.parse().unwrap_or(0.0),
        }
    }

    pub fn probe(p: &Path) -> Result<VideoInfo, String> {
        let out = quiet(Command::new(tool("ffprobe")))
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
            .arg("stream=codec_name,profile,pix_fmt,width,height,avg_frame_rate,r_frame_rate:format=duration,bit_rate:format_tags=creation_time")
            .args(["-of", "json"])
            .arg(p)
            .output()
            .map_err(|e| format!("ffprobe 실행 실패: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let pr: Probe = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        let s = pr.streams.first().ok_or(crate::i18n::tr("영상 스트림 없음", "No video stream"))?;
        let f = pr.format.as_ref();
        let mut fps = s.avg_frame_rate.as_deref().map(parse_rate).unwrap_or(0.0);
        if fps <= 0.0 {
            fps = s.r_frame_rate.as_deref().map(parse_rate).unwrap_or(0.0);
        }
        Ok(VideoInfo {
            duration: f.and_then(|f| f.duration.as_deref()).and_then(|d| d.parse().ok()).unwrap_or(0.0),
            fps,
            width: s.width.unwrap_or(0),
            height: s.height.unwrap_or(0),
            codec: s.codec_name.clone().unwrap_or_default(),
            pix_fmt: s.pix_fmt.clone().unwrap_or_default(),
            profile: s.profile.clone().unwrap_or_default(),
            bit_rate: f.and_then(|f| f.bit_rate.as_deref()).and_then(|d| d.parse().ok()).unwrap_or(0),
            creation_time: f.and_then(|f| f.tags.get("creation_time").cloned()),
                has_audio: false,
        })
    }

    /// 한 프레임을 RGB 로 받는다. `keyframe_only` 면 t 직전 키프레임(빠름), 아니면 정확한 프레임.
    pub fn grab(p: &Path, t: f64, keyframe_only: bool, w: u32, h: u32) -> Result<(Vec<u8>, f64), String> {
        let mut c = quiet(Command::new(tool("ffmpeg")));
        c.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-noautorotate"]);
        if keyframe_only {
            c.args(["-skip_frame", "nokey"]);
        }
        c.args(["-ss", &format!("{:.3}", t.max(0.0))]);
        if keyframe_only {
            c.arg("-noaccurate_seek");
        }
        c.arg("-i").arg(p);
        c.args(["-map", "0:v:0", "-an", "-sn", "-dn", "-frames:v", "1"]);
        c.args(["-vf", &format!("scale={w}:{h}:flags=fast_bilinear")]);
        c.args(["-pix_fmt", "rgb24", "-f", "rawvideo", "-"]);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = c.output().map_err(|e| format!("ffmpeg 실행 실패: {e}"))?;
        let need = (w * h * 3) as usize;
        if out.stdout.len() < need {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() { crate::i18n::tr("프레임 없음(끝 지점?)", "No frame (end of file?)").into() } else { err });
        }
        let mut v = out.stdout;
        v.truncate(need);
        Ok((v, t))
    }

}
