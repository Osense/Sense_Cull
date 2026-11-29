//! 영상: 외부 ffmpeg/ffprobe 실행 파일로 프레임을 뽑는다.
//!
//! 사용자 장비(H.264 4:2:2 10bit, GPU 디코딩 불가)를 기준으로 한 전략:
//! - 드래그 중: `-skip_frame nokey` + 입력 앞 `-ss` 로 **키프레임만** 디코딩 → 빠름
//! - 멈췄을 때: 정확한 프레임(키프레임부터 목표 시점까지 디코딩)
//! - 항상 **화면 크기로 줄여서** 받는다(4K 전체를 UI 로 넘기지 않음)
//!
//! TODO(다음 단계): 프로세스를 매번 띄우지 않고 libav 를 직접 링크해 디코더를 열어둔 채
//! 탐색하면 지연이 크게 준다. 지금은 초안이라 외부 실행 방식.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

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
}

impl VideoInfo {
    pub fn frame_dur(&self) -> f64 {
        if self.fps > 0.0 { 1.0 / self.fps } else { 1.0 / 30.0 }
    }
}

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_ffmpeg.rs"));
}

/// exe 안에 ffmpeg 가 들어 있는지
pub fn is_embedded() -> bool {
    embedded::FFMPEG.is_some() && embedded::FFPROBE.is_some()
}

/// ffmpeg 위치: 실행 파일 옆(사용자가 직접 둔 것) → exe 에 내장된 것 → PATH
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
    if let Some(p) = extracted(name, &exe_name) {
        return p;
    }
    PathBuf::from(exe_name)
}

/// 내장 ffmpeg 를 처음 한 번만 앱 캐시 폴더에 풀어 둔다.
fn extracted(name: &str, exe_name: &str) -> Option<PathBuf> {
    static FF: OnceLock<Option<PathBuf>> = OnceLock::new();
    static PROBE: OnceLock<Option<PathBuf>> = OnceLock::new();
    let (cell, data) = match name {
        "ffmpeg" => (&FF, embedded::FFMPEG),
        "ffprobe" => (&PROBE, embedded::FFPROBE),
        _ => return None,
    };
    cell.get_or_init(|| {
        let (packed, raw_len) = data?;
        let dirs = directories::ProjectDirs::from("", "Osense", "SenseCull")?;
        let dir = dirs.cache_dir().join("ffmpeg").join(format!("{}-{}-{}", env!("CARGO_PKG_VERSION"), packed.len(), raw_len));
        let path = dir.join(exe_name);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() == raw_len as u64) {
            return Some(path);
        }
        std::fs::create_dir_all(&dir).ok()?;
        let raw = miniz_oxide::inflate::decompress_to_vec(packed).ok()?;
        let tmp = dir.join(format!("{exe_name}.part{}", std::process::id()));
        std::fs::write(&tmp, &raw).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).ok()?;
        }
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            // 다른 프로세스가 먼저 풀었으면 그걸 쓴다
            if !std::fs::metadata(&path).is_ok_and(|m| m.len() == raw_len as u64) {
                return None;
            }
        }
        Some(path)
    })
    .clone()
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
    let s = pr.streams.first().ok_or("영상 스트림 없음")?;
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
    })
}

/// 출력 크기: 원본 비율 유지, 가로 `max_w` 이하, 짝수.
pub fn out_size(info: &VideoInfo, max_w: u32) -> (u32, u32) {
    let (sw, sh) = (info.width.max(2), info.height.max(2));
    let w = max_w.min(sw).max(16) & !1;
    let h = ((sh as f64 * w as f64 / sw as f64).round() as u32).max(2) & !1;
    (w, h)
}

/// 한 프레임을 RGB 로 받는다. `keyframe_only` 면 t 직전 키프레임(빠름), 아니면 정확한 프레임.
pub fn grab(p: &Path, t: f64, keyframe_only: bool, w: u32, h: u32) -> Result<Vec<u8>, String> {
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
        return Err(if err.is_empty() { "프레임 없음(끝 지점?)".into() } else { err });
    }
    let mut v = out.stdout;
    v.truncate(need);
    Ok(v)
}
