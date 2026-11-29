//! 촬영 정보 읽기: 촬영 시각, 카메라, 렌즈, 노출, 해상도, fps, 코덱.
//!
//! - 사진: EXIF (RAW 는 내장 JPEG 의 EXIF 도 본다)
//! - 영상(MP4/MOV): 파일 끝까지 디코딩하지 않고 moov 상자만 읽는다.
//!   · 파나소닉(루믹스): udta/PANA 안의 EXIF (카메라·렌즈·ISO·셔터·촬영 시각)
//!   · 아이폰 등: moov/meta 의 com.apple.quicktime.* 키
//!   · 소니(XAVC): NonRealTimeMeta XML 의 Device / CreationDate
//!   · 그 밖: mvhd 생성 시각(UTC → 이 컴퓨터 시간대)
//! 폴더를 열 때 파일마다 몇 번만 읽으므로(수 ms) 스캔 속도에 거의 영향이 없다.

use chrono::NaiveDateTime;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 원본 타임코드(파일 첫 프레임)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timecode {
    /// 첫 프레임의 타임코드(프레임 수)
    pub frame: u64,
    /// 타임코드 기준 속도(정수, 29.97 → 30)
    pub fps: u32,
    pub drop: bool,
}

impl Timecode {
    /// 첫 프레임에서 `offset` 프레임 지난 곳의 HH:MM:SS:FF (드롭 프레임은 ;)
    pub fn string(&self, offset: u64) -> String {
        let fps = self.fps.max(1) as u64;
        let mut f = self.frame + offset;
        if self.drop && (fps == 30 || fps == 60) {
            // 드롭 프레임: 10분마다 빼지 않고 매분 첫 2(또는 4) 프레임 번호를 건너뜀
            let d = if fps == 30 { 2 } else { 4 };
            let per10 = fps * 600 - d * 9;
            let per1 = fps * 60 - d;
            let tens = f / per10;
            let rem = f % per10;
            f += d * 9 * tens + if rem > d { d * ((rem - d) / per1) } else { 0 };
        }
        let ff = f % fps;
        let s = f / fps;
        format!("{:02}:{:02}:{:02}{}{:02}", (s / 3600) % 24, (s / 60) % 60, s % 60, if self.drop { ';' } else { ':' }, ff)
    }
    /// 영상 위치(초) → 그 위치의 타임코드
    pub fn at(&self, secs: f64, video_fps: f64) -> String {
        let fps = if video_fps > 0.0 { video_fps } else { self.fps as f64 };
        self.string((secs.max(0.0) * fps).round() as u64)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    /// 실제 촬영 시각(카메라 기록). 없으면 None → 수정 시각을 쓴다.
    pub captured: Option<NaiveDateTime>,
    pub make: String,
    pub model: String,
    pub lens: String,
    pub iso: Option<u32>,
    /// (분자, 분모) 초
    pub shutter: Option<(u32, u32)>,
    pub aperture: Option<f64>,
    pub focal: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// 짧은 코덱 이름 (H264, HEVC, ProRes…)
    pub codec: String,
    pub timecode: Option<Timecode>,
}

impl Meta {
    /// "Panasonic DC-S5M2X" 처럼. 모델명에 제조사가 이미 들어 있으면 한 번만.
    pub fn camera_full(&self) -> String {
        if self.make.is_empty() || self.model.to_lowercase().starts_with(&self.make.to_lowercase()) {
            self.model.clone()
        } else {
            format!("{} {}", self.make, self.model).trim().to_string()
        }
    }
    pub fn shutter_str(&self) -> String {
        match self.shutter {
            Some((n, d)) if n > 0 && d > 0 => {
                if n >= d {
                    let s = n as f64 / d as f64;
                    if (s - s.round()).abs() < 0.05 { format!("{}s", s.round()) } else { format!("{s:.1}s") }
                } else {
                    format!("1-{}", (d as f64 / n as f64).round())
                }
            }
            _ => String::new(),
        }
    }
    pub fn aperture_str(&self) -> String {
        self.aperture.filter(|a| *a > 0.0).map(|a| if (a - a.round()).abs() < 0.05 { format!("F{}", a.round()) } else { format!("F{a:.1}") }).unwrap_or_default()
    }
    pub fn focal_str(&self) -> String {
        self.focal.filter(|f| *f > 0.0).map(|f| format!("{}mm", f.round())).unwrap_or_default()
    }
    pub fn res_str(&self) -> String {
        if self.width > 0 && self.height > 0 { format!("{}x{}", self.width, self.height) } else { String::new() }
    }
    /// 23.976p / 25p / 59.94p
    pub fn fps_str(&self) -> String {
        if self.fps <= 0.0 {
            return String::new();
        }
        let r = (self.fps * 100.0).round() / 100.0;
        if (r - r.round()).abs() < 0.005 { format!("{}p", r.round()) } else { format!("{r}p") }
    }
    /// 화면 표시용 노출 한 줄: "ISO 800 · 1/250 · F2.8 · 35mm"
    pub fn exposure_line(&self) -> String {
        let mut v = vec![];
        if let Some(i) = self.iso {
            v.push(format!("ISO {i}"));
        }
        let s = self.shutter_str();
        if !s.is_empty() {
            v.push(s.replace('-', "/"));
        }
        for s in [self.aperture_str(), self.focal_str()] {
            if !s.is_empty() {
                v.push(s);
            }
        }
        v.join(" · ")
    }
    fn merge(&mut self, o: Meta) {
        macro_rules! fill {
            ($($f:ident),*) => {$( if is_empty(&self.$f) { self.$f = o.$f; } )*};
        }
        fill!(make, model, lens);
        if self.captured.is_none() { self.captured = o.captured; }
        if self.iso.is_none() { self.iso = o.iso; }
        if self.shutter.is_none() { self.shutter = o.shutter; }
        if self.aperture.is_none() { self.aperture = o.aperture; }
        if self.focal.is_none() { self.focal = o.focal; }
        if self.width == 0 { self.width = o.width; self.height = o.height; }
        if self.fps <= 0.0 { self.fps = o.fps; }
        if self.codec.is_empty() { self.codec = o.codec; }
        if self.timecode.is_none() { self.timecode = o.timecode; }
    }
}

fn is_empty(s: &str) -> bool {
    s.trim().is_empty()
}

pub fn read(p: &Path, kind: crate::model::Kind) -> Meta {
    use crate::model::Kind;
    match kind {
        Kind::Video => read_video(p).unwrap_or_default(),
        Kind::Photo | Kind::Raw => {
            let Ok(head) = crate::photo::read_head(p, 4 << 20) else { return Meta::default() };
            let mut m = exif_meta(&head).unwrap_or_default();
            if kind == Kind::Raw && (m.captured.is_none() || m.model.is_empty() || m.lens.is_empty()) {
                for (off, _, _) in crate::photo::embedded_jpegs(&head) {
                    if let Some(e) = exif_meta(&head[off..]) {
                        let w = (m.width, m.height);
                        m.merge(e);
                        if w.0 > 0 {
                            (m.width, m.height) = w;
                        }
                    }
                }
            }
            m
        }
    }
}

// ───────────────────────── EXIF ─────────────────────────

fn exif_meta(buf: &[u8]) -> Option<Meta> {
    let exif = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(buf)).ok()?;
    Some(from_exif(&exif))
}

fn from_exif(exif: &exif::Exif) -> Meta {
    use exif::{In, Tag, Value};
    let get = |t: Tag| exif.get_field(t, In::PRIMARY);
    let ascii = |t: Tag| -> String {
        match get(t).map(|f| &f.value) {
            Some(Value::Ascii(v)) => v.iter().map(|s| String::from_utf8_lossy(s).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()).find(|s| !s.is_empty()).unwrap_or_default(),
            _ => String::new(),
        }
    };
    let uint = |t: Tag| get(t).and_then(|f| f.value.get_uint(0));
    let rat = |t: Tag| -> Option<(u32, u32)> {
        match get(t).map(|f| &f.value) {
            Some(Value::Rational(v)) => v.first().map(|r| (r.num, r.denom)),
            _ => None,
        }
    };
    let ratf = |t: Tag| rat(t).filter(|r| r.1 > 0).map(|(n, d)| n as f64 / d as f64);
    let time = [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime].into_iter().find_map(|t| parse_exif_time(&ascii(t)));
    let mut lens = ascii(Tag::LensModel);
    if lens.is_empty() {
        lens = ascii(Tag::LensMake);
    }
    Meta {
        captured: time,
        make: tidy_make(&ascii(Tag::Make)),
        model: ascii(Tag::Model),
        lens,
        iso: uint(Tag::PhotographicSensitivity).filter(|&i| i > 0),
        shutter: rat(Tag::ExposureTime).filter(|r| r.0 > 0 && r.1 > 0),
        aperture: ratf(Tag::FNumber),
        focal: ratf(Tag::FocalLength),
        width: uint(Tag::PixelXDimension).unwrap_or(0),
        height: uint(Tag::PixelYDimension).unwrap_or(0),
        ..Default::default()
    }
}

fn parse_exif_time(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if s.len() < 19 || s.starts_with("0000") {
        return None;
    }
    NaiveDateTime::parse_from_str(&s[..19], "%Y:%m:%d %H:%M:%S").ok()
}

/// "Panasonic Corporation" → "Panasonic", "SONY" → "Sony", "Canon Inc." → "Canon"
fn tidy_make(s: &str) -> String {
    let w = s.split_whitespace().next().unwrap_or("");
    let lower = w.to_lowercase();
    match lower.as_str() {
        "sony" => "Sony".into(),
        "nikon" => "Nikon".into(),
        "olympus" | "om" => if s.to_lowercase().starts_with("om digital") { "OM System".into() } else { "Olympus".into() },
        "fujifilm" => "Fujifilm".into(),
        "" => String::new(),
        _ => w.trim_end_matches([',', '.']).to_string(),
    }
}

// ───────────────────────── MP4 / MOV ─────────────────────────

fn read_video(p: &Path) -> Option<Meta> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "3gp") {
        return None;
    }
    let mut f = std::fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    let mut pos = 0u64;
    let mut moov = None;
    let mut extra: Vec<Vec<u8>> = vec![]; // 최상위 uuid 등 작은 상자(소니 XML 이 여기 있기도 함)
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u32::from_be_bytes(h[0..4].try_into().unwrap()) as u64;
        let typ = [h[4], h[5], h[6], h[7]];
        let mut hdr = 8;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes(h[8..16].try_into().unwrap());
            hdr = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < hdr {
            break;
        }
        let body = size - hdr;
        if &typ == b"moov" && body < (64 << 20) {
            let mut b = vec![0u8; body as usize];
            f.read_exact(&mut b).ok()?;
            moov = Some(b);
        } else if (&typ == b"uuid" || &typ == b"meta" || &typ == b"udta") && body < (1 << 20) {
            let mut b = vec![0u8; body as usize];
            if f.read_exact(&mut b).is_ok() {
                extra.push(b);
            }
        }
        pos += size;
    }
    let moov = moov?;
    let mut m = Meta::default();
    let mut mvhd_time = None;
    for (typ, b) in boxes(&moov) {
        match &typ {
            b"mvhd" => mvhd_time = mvhd_created(b),
            b"trak" => {
                if let Some(t) = video_track(b) {
                    if m.width == 0 {
                        (m.width, m.height, m.fps, m.codec) = t;
                    }
                } else if let Some((tc, off)) = tmcd_track(b) {
                    // 타임코드 샘플(4바이트 프레임 번호)은 mdat 안에 있다
                    let mut buf = [0u8; 4];
                    if m.timecode.is_none() && f.seek(SeekFrom::Start(off)).is_ok() && f.read_exact(&mut buf).is_ok() {
                        m.timecode = Some(Timecode { frame: u32::from_be_bytes(buf) as u64, ..tc });
                    }
                }
            }
            b"udta" => m.merge(udta(b)),
            b"meta" => m.merge(apple_meta(b)),
            _ => {}
        }
    }
    // 소니 XML (moov 안 또는 최상위 상자)
    if m.model.is_empty() || m.captured.is_none() {
        for b in std::iter::once(&moov).chain(extra.iter()) {
            m.merge(sony_xml(b));
        }
    }
    if m.captured.is_none() {
        m.captured = mvhd_time;
    }
    Some(m)
}

/// 상자 목록 (종류, 내용)
fn boxes(b: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = vec![];
    let mut i = 0usize;
    while i + 8 <= b.len() {
        let mut size = u32::from_be_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        let typ: [u8; 4] = b[i + 4..i + 8].try_into().unwrap();
        let mut hdr = 8;
        if size == 1 {
            if i + 16 > b.len() {
                break;
            }
            size = u64::from_be_bytes(b[i + 8..i + 16].try_into().unwrap()) as usize;
            hdr = 16;
        } else if size == 0 {
            size = b.len() - i;
        }
        if size < hdr || i + size > b.len() {
            break;
        }
        out.push((typ, &b[i + hdr..i + size]));
        i += size;
    }
    out
}

fn child<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let (first, rest) = path.split_first()?;
    let (_, c) = boxes(b).into_iter().find(|(t, _)| t == *first)?;
    if rest.is_empty() { Some(c) } else { child(c, rest) }
}

fn be32(b: &[u8], i: usize) -> Option<u32> {
    b.get(i..i + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap()))
}
fn be16(b: &[u8], i: usize) -> Option<u16> {
    b.get(i..i + 2).map(|s| u16::from_be_bytes(s.try_into().unwrap()))
}
fn be64(b: &[u8], i: usize) -> Option<u64> {
    b.get(i..i + 8).map(|s| u64::from_be_bytes(s.try_into().unwrap()))
}

/// mvhd 생성 시각(1904년 기준 초, UTC) → 이 컴퓨터 시간대
fn mvhd_created(b: &[u8]) -> Option<NaiveDateTime> {
    let secs = if b.first()? == &1 { be64(b, 4)? } else { be32(b, 4)? as u64 };
    const EPOCH_1904: i64 = 2_082_844_800;
    let unix = secs as i64 - EPOCH_1904;
    if unix < 946_684_800 {
        return None; // 2000년 이전 = 카메라 시계 미설정 등
    }
    let utc = chrono::DateTime::<chrono::Utc>::from_timestamp(unix, 0)?;
    Some(utc.with_timezone(&chrono::Local).naive_local())
}

/// 영상 트랙이면 (가로, 세로, fps, 코덱)
fn video_track(trak: &[u8]) -> Option<(u32, u32, f64, String)> {
    let mdia = child(trak, &[b"mdia"])?;
    let hdlr = child(mdia, &[b"hdlr"])?;
    if hdlr.get(8..12)? != b"vide" {
        return None;
    }
    let mdhd = child(mdia, &[b"mdhd"])?;
    let timescale = if mdhd[0] == 1 { be32(mdhd, 20)? } else { be32(mdhd, 12)? };
    let stbl = child(mdia, &[b"minf", b"stbl"])?;
    let stsd = child(stbl, &[b"stsd"])?;
    // stsd: ver/flags(4) count(4) → 첫 항목: size(4) type(4) reserved(6) dref(2) pre(16) w(2) h(2)
    let fourcc: [u8; 4] = stsd.get(12..16)?.try_into().ok()?;
    let w = be16(stsd, 16 + 24)? as u32;
    let h = be16(stsd, 16 + 26)? as u32;
    let mut fps = 0.0;
    if let Some(stts) = child(stbl, &[b"stts"]) {
        let n = be32(stts, 4).unwrap_or(0) as usize;
        let (mut count, mut dur) = (0u64, 0u64);
        for k in 0..n.min(100_000) {
            let (Some(c), Some(d)) = (be32(stts, 8 + k * 8), be32(stts, 12 + k * 8)) else { break };
            count += c as u64;
            dur += c as u64 * d as u64;
        }
        if dur > 0 && timescale > 0 {
            fps = count as f64 * timescale as f64 / dur as f64;
        }
    }
    Some((w, h, fps, codec_name(&fourcc)))
}

/// 타임코드 트랙이면 (속도·드롭 정보, 첫 샘플 위치)
fn tmcd_track(trak: &[u8]) -> Option<(Timecode, u64)> {
    let mdia = child(trak, &[b"mdia"])?;
    let hdlr = child(mdia, &[b"hdlr"])?;
    if hdlr.get(8..12)? != b"tmcd" {
        return None;
    }
    let stbl = child(mdia, &[b"minf", b"stbl"])?;
    let stsd = child(stbl, &[b"stsd"])?;
    // stsd 항목: size(4) 'tmcd'(4) reserved(6) dref(2) reserved(4) flags(4) timescale(4) frameDuration(4) numberOfFrames(1)
    let e = stsd.get(8..)?;
    if e.get(4..8)? != b"tmcd" {
        return None;
    }
    let flags = be32(e, 20)?;
    let nf = *e.get(32)? as u32;
    let off = if let Some(stco) = child(stbl, &[b"stco"]) { be32(stco, 8)? as u64 } else { be64(child(stbl, &[b"co64"])?, 8)? };
    Some((Timecode { frame: 0, fps: nf.max(1), drop: flags & 1 != 0 }, off))
}

fn codec_name(f: &[u8; 4]) -> String {
    match f {
        b"avc1" | b"avc3" => "H264".into(),
        b"hvc1" | b"hev1" => "HEVC".into(),
        b"apch" | b"apcn" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => "ProRes".into(),
        b"av01" => "AV1".into(),
        b"vp09" => "VP9".into(),
        b"mp4v" => "MPEG4".into(),
        b"jpeg" | b"mjpa" | b"mjpb" => "MJPEG".into(),
        _ => String::from_utf8_lossy(f).trim().to_uppercase(),
    }
}

/// udta: 파나소닉 PANA(EXIF), QuickTime ©mak/©mod, 그 밖의 상자에 든 EXIF
fn udta(b: &[u8]) -> Meta {
    let mut m = Meta::default();
    for (typ, c) in boxes(b) {
        match &typ {
            [0xA9, b'm', b'a', b'k'] => m.make = qt_string(c).map(|s| tidy_make(&s)).unwrap_or_default(),
            [0xA9, b'm', b'o', b'd'] => m.model = qt_string(c).unwrap_or_default(),
            b"meta" => m.merge(apple_meta(c)),
            _ => {
                if let Some(e) = find_exif(c) {
                    m.merge(e);
                }
            }
        }
    }
    m
}

/// QuickTime 국제 문자열: len(2) lang(2) text
fn qt_string(c: &[u8]) -> Option<String> {
    let n = be16(c, 0)? as usize;
    let s = c.get(4..4 + n)?;
    Some(String::from_utf8_lossy(s).trim_matches('\0').trim().to_string()).filter(|s| !s.is_empty())
}

/// 바이트 안에서 TIFF 머리("II*\0" / "MM\0*")를 찾아 EXIF 로 읽는다.
fn find_exif(c: &[u8]) -> Option<Meta> {
    let mut i = 0;
    while i + 8 <= c.len() {
        let h = &c[i..i + 4];
        if h == b"II*\0" || h == b"MM\0*" {
            if let Ok(e) = exif::Reader::new().read_raw(c[i..].to_vec()) {
                let m = from_exif(&e);
                if !m.model.is_empty() || m.captured.is_some() {
                    return Some(m);
                }
            }
        }
        i += 1;
    }
    None
}

/// moov/meta (아이폰 등): keys + ilst
fn apple_meta(b: &[u8]) -> Meta {
    let mut m = Meta::default();
    // QuickTime meta 는 버전/플래그가 없고, MP4 meta 는 4바이트 있다.
    let body = if b.get(4..8) == Some(b"hdlr") { b } else { b.get(4..).unwrap_or(&[]) };
    let kids = boxes(body);
    let Some((_, keys)) = kids.iter().find(|(t, _)| t == b"keys") else { return m };
    let Some((_, ilst)) = kids.iter().find(|(t, _)| t == b"ilst") else { return m };
    let n = be32(keys, 4).unwrap_or(0) as usize;
    let mut names = vec![];
    let mut i = 8;
    for _ in 0..n.min(200) {
        let Some(sz) = be32(keys, i) else { break };
        let sz = sz as usize;
        if sz < 8 || i + sz > keys.len() {
            break;
        }
        names.push(String::from_utf8_lossy(&keys[i + 8..i + sz]).into_owned());
        i += sz;
    }
    for (typ, item) in boxes(ilst) {
        let idx = u32::from_be_bytes(typ) as usize;
        let Some(name) = idx.checked_sub(1).and_then(|k| names.get(k)) else { continue };
        let Some((_, data)) = boxes(item).into_iter().find(|(t, _)| t == b"data") else { continue };
        let val = String::from_utf8_lossy(data.get(8..).unwrap_or(&[])).trim_matches('\0').trim().to_string();
        match name.as_str() {
            "com.apple.quicktime.make" => m.make = tidy_make(&val),
            "com.apple.quicktime.model" => m.model = val,
            "com.apple.quicktime.creationdate" => m.captured = parse_iso_local(&val),
            "com.apple.quicktime.camera.lens_model" => m.lens = val,
            _ => {}
        }
    }
    m
}

/// "2026-11-28T14:30:05+0900" → 그 지역 시각 그대로(오프셋은 버림)
fn parse_iso_local(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    NaiveDateTime::parse_from_str(&s[..19].replace(' ', "T"), "%Y-%m-%dT%H:%M:%S").ok()
}

/// 소니 NonRealTimeMeta XML: <Device manufacturer="Sony" modelName="ILCE-7SM3"/>, <CreationDate value="…"/>
fn sony_xml(b: &[u8]) -> Meta {
    let mut m = Meta::default();
    let Some(start) = find(b, b"<NonRealTimeMeta") else { return m };
    let end = find(&b[start..], b"</NonRealTimeMeta>").map(|e| start + e).unwrap_or(b.len().min(start + 65536));
    let x = String::from_utf8_lossy(&b[start..end]);
    let attr = |tag: &str, name: &str| -> String {
        let Some(i) = x.find(&format!("<{tag}")) else { return String::new() };
        let rest = &x[i..];
        let rest = &rest[..rest.find('>').unwrap_or(rest.len())];
        let key = format!("{name}=\"");
        let Some(j) = rest.find(&key) else { return String::new() };
        let v = &rest[j + key.len()..];
        v[..v.find('"').unwrap_or(v.len())].to_string()
    };
    m.make = tidy_make(&attr("Device", "manufacturer"));
    m.model = attr("Device", "modelName");
    m.captured = parse_iso_local(&attr("CreationDate", "value"));
    m
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings() {
        let m = Meta { shutter: Some((1, 250)), aperture: Some(2.8), focal: Some(35.0), iso: Some(800), fps: 59.94, width: 3840, height: 2160, ..Default::default() };
        assert_eq!(m.shutter_str(), "1-250");
        assert_eq!(m.aperture_str(), "F2.8");
        assert_eq!(m.focal_str(), "35mm");
        assert_eq!(m.fps_str(), "59.94p");
        assert_eq!(m.res_str(), "3840x2160");
        assert_eq!(m.exposure_line(), "ISO 800 · 1/250 · F2.8 · 35mm");
        let m = Meta { fps: 25.0, shutter: Some((2, 1)), aperture: Some(4.0), ..Default::default() };
        assert_eq!(m.fps_str(), "25p");
        assert_eq!(m.shutter_str(), "2s");
        assert_eq!(m.aperture_str(), "F4");
        assert_eq!(tidy_make("Panasonic Corporation"), "Panasonic");
        assert_eq!(tidy_make("SONY"), "Sony");
        let m = Meta { make: "Panasonic".into(), model: "DC-S5M2X".into(), ..Default::default() };
        assert_eq!(m.camera_full(), "Panasonic DC-S5M2X");
    }

    #[test]
    fn timecode() {
        let t = Timecode { frame: 0, fps: 30, drop: false };
        assert_eq!(t.string(30 * 3600 + 15), "01:00:00:15");
        let d = Timecode { frame: 0, fps: 30, drop: true };
        assert_eq!(d.string(1800), "00:01:00;02"); // 1분째 00,01 건너뜀
        assert_eq!(d.string(17982), "00:10:00;00");
        assert_eq!(Timecode { frame: 25 * 60, fps: 25, drop: false }.at(1.0, 25.0), "00:01:01:00");
    }

    #[test]
    fn sony() {
        let x = br#"junk<NonRealTimeMeta xmlns="x"><CreationDate value="2023-05-01T12:34:56+09:00"/><Device manufacturer="Sony" modelName="ILCE-7SM3" serialNo="1"/></NonRealTimeMeta>"#;
        let m = sony_xml(x);
        assert_eq!(m.model, "ILCE-7SM3");
        assert_eq!(m.make, "Sony");
        assert_eq!(m.captured.unwrap().to_string(), "2023-05-01 12:34:56");
    }
}
