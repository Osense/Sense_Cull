//! 프리미어 프로 · 다빈치 리졸브용 XML(Final Cut Pro 7 XML, "xmeml") 내보내기.
//!
//! XML 파일 하나만 프리미어에서 `파일 > 가져오기` 하면
//! - 고른 구간(인/아웃)을 순서대로 이어 붙인 **시퀀스**
//! - 클립 마커(메모 포함)
//! - 색 라벨(프리미어 라벨 색), 별점(코멘트), 원본 타임코드
//! - 푸티지(마스터 클립): 첫 구간이 인/아웃, 모든 구간이 길이 있는 마커. 키워드가 있으면 키워드별 빈(bin)
//! - "구간 (서브클립)" 빈: 고른 구간마다 서브클립
//!
//! 가 만들어진다. 원본 영상은 XML 안의 경로로 프리미어가 직접 찾아 연결한다(프록시 불필요).

use crate::meta::Timecode;
use crate::model::{Label, Marker, Range};
use crate::video::VideoInfo;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub struct Clip {
    pub path: PathBuf,
    pub info: VideoInfo,
    pub ranges: Vec<Range>,
    pub markers: Vec<Marker>,
    pub rating: u8,
    pub label: Option<Label>,
    pub keywords: Vec<String>,
    pub tc: Option<Timecode>,
}

/// 프레임 수 계산용 속도. 29.97 같은 NTSC 속도는 timebase 30 + ntsc TRUE 로 적는다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate {
    pub timebase: u32,
    pub ntsc: bool,
}

impl Rate {
    pub fn from_fps(fps: f64) -> Rate {
        let fps = if fps > 0.0 { fps } else { 30.0 };
        let r = fps.round();
        let ntsc = (fps - r).abs() > 0.001 && (fps * 1.001 - r).abs() < 0.01;
        Rate { timebase: r.max(1.0) as u32, ntsc }
    }
    pub fn fps(self) -> f64 {
        if self.ntsc { self.timebase as f64 * 1000.0 / 1001.0 } else { self.timebase as f64 }
    }
    pub fn frames(self, secs: f64) -> i64 {
        (secs.max(0.0) * self.fps()).round() as i64
    }
    fn xml(self) -> String {
        format!("<rate><timebase>{}</timebase><ntsc>{}</ntsc></rate>", self.timebase, if self.ntsc { "TRUE" } else { "FALSE" })
    }
}

/// 내보낼 구간: 구간이 있으면 그것들, 없고 `whole` 이면 클립 전체
pub fn clip_ranges(c: &Clip, whole: bool) -> Vec<Range> {
    let mut r: Vec<Range> = c.ranges.iter().copied().filter(|r| r.end > r.start).collect();
    r.sort_by(|a, b| a.start.total_cmp(&b.start));
    if r.is_empty() && whole {
        r.push(Range { start: 0.0, end: c.info.duration, order: None });
    }
    r
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// 파일 경로 → file://localhost/... (프리미어가 쓰는 형식, 한글은 UTF-8 퍼센트 인코딩)
pub fn path_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s).to_string();
    let mut out = String::from("file://localhost");
    if !s.starts_with('/') {
        out.push('/');
    }
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => {
                let _ = write!(out, "%{b:02x}");
            }
        }
    }
    out
}

/// 러프컷 순서로 늘어놓은 (클립 번호, 구간). 순서를 정한 구간이 먼저, 나머지는 클립 순서(촬영 순) → 시작 시각.
pub fn segments(clips: &[Clip], whole: bool) -> Vec<(usize, Range)> {
    let mut v: Vec<(usize, Range)> = clips.iter().enumerate().flat_map(|(ci, c)| clip_ranges(c, whole).into_iter().map(move |r| (ci, r))).collect();
    v.sort_by_key(|(_, r)| (r.order.is_none(), r.order.unwrap_or(0)));
    v
}

fn file_name(c: &Clip) -> String {
    c.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// <file> 요소. 처음 나올 때만 전체를 쓰고 그다음부터는 id 만.
fn file_xml(ci: usize, c: &Clip, defined: &mut [bool]) -> String {
    let file_id = format!("file-{}", ci + 1);
    if defined[ci] {
        return format!("<file id=\"{file_id}\"/>");
    }
    defined[ci] = true;
    let r = Rate::from_fps(c.info.fps);
    let audio_media = if c.info.has_audio { "<audio><samplecharacteristics><depth>16</depth><samplerate>48000</samplerate></samplecharacteristics><channelcount>2</channelcount></audio>" } else { "" };
    let tc = c.tc.map(|t| format!("<timecode>{}<string>{}</string><frame>{}</frame><displayformat>{}</displayformat></timecode>", r.xml(), t.string(0), t.frame, if t.drop { "DF" } else { "NDF" })).unwrap_or_default();
    format!(
        "<file id=\"{file_id}\"><name>{}</name><pathurl>{}</pathurl>{}<duration>{}</duration>{tc}<media><video><samplecharacteristics>{}<width>{}</width><height>{}</height><anamorphic>FALSE</anamorphic><pixelaspectratio>square</pixelaspectratio><fielddominance>none</fielddominance></samplecharacteristics></video>{audio_media}</media></file>",
        esc(&file_name(c)),
        esc(&path_url(&c.path)),
        r.xml(),
        r.frames(c.info.duration).max(1),
        r.xml(),
        c.info.width,
        c.info.height
    )
}

fn labels_xml(c: &Clip) -> String {
    c.label.map(|l| format!("<labels><label2>{}</label2></labels>", l.premiere())).unwrap_or_default()
}

fn comment_xml(c: &Clip) -> String {
    let mut parts = vec![];
    if c.rating > 0 {
        parts.push("★".repeat(c.rating as usize));
    }
    if !c.keywords.is_empty() {
        parts.push(c.keywords.join(", "));
    }
    if parts.is_empty() { String::new() } else { format!("<comments><mastercomment1>{}</mastercomment1></comments>", esc(&parts.join("  "))) }
}

/// 클립 안 프레임 범위(인, 아웃)
fn frame_range(r: &Range, rate: Rate, total: i64) -> (i64, i64) {
    let fin = rate.frames(r.start).min(total - 1);
    let fout = rate.frames(r.end).clamp(fin + 1, total);
    (fin, fout)
}

/// 빈(bin) 안에 들어갈 클립 하나. `sub` 가 있으면 그 구간만 쓰는 서브클립.
fn bin_clip(ci: usize, c: &Clip, defined: &mut [bool], sub: Option<(usize, i64, i64)>, extra: &str) -> String {
    let r = Rate::from_fps(c.info.fps);
    let total = r.frames(c.info.duration).max(1);
    let master = format!("masterclip-{}", ci + 1);
    let fname = file_name(c);
    let file = file_xml(ci, c, defined);
    let (id, name, ismaster, inout, subinfo) = match sub {
        None => {
            // 푸티지 자체의 인/아웃: 첫 구간(시간 순). 구간이 없으면 표시 안 함.
            let io = clip_ranges(c, false).first().map(|x| frame_range(x, r, total)).map(|(i, o)| format!("<in>{i}</in><out>{o}</out>")).unwrap_or_default();
            (master.clone(), fname.clone(), "TRUE", io, String::new())
        }
        Some((k, i, o)) => (
            format!("subclip-{}-{k}", ci + 1),
            format!("{fname} ({k})"),
            "FALSE",
            format!("<in>{i}</in><out>{o}</out>"),
            format!("<subclipinfo><startoffset>{i}</startoffset><endoffset>{}</endoffset></subclipinfo>", total - o),
        ),
    };
    let name = esc(&name);
    let audio = if c.info.has_audio {
        format!("<audio><track><clipitem id=\"{id}-a\"><masterclipid>{master}</masterclipid><name>{name}</name>{}{inout}<file id=\"file-{}\"/>{subinfo}<sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack></clipitem></track></audio>", r.xml(), ci + 1)
    } else {
        String::new()
    };
    format!(
        "<clip id=\"{id}\" explodedTracks=\"true\"><masterclipid>{master}</masterclipid><ismasterclip>{ismaster}</ismasterclip><duration>{total}</duration>{}{inout}<name>{name}</name>{}{}<media><video><track><clipitem id=\"{id}-v\"><masterclipid>{master}</masterclipid><name>{name}</name>{}{inout}{file}{subinfo}</clipitem></track></video>{audio}</media>{extra}</clip>",
        r.xml(),
        labels_xml(c),
        comment_xml(c),
        r.xml()
    )
}

/// 푸티지에 붙일 마커: 고른 구간마다 길이 있는 마커("구간 1"…) + 찍어 둔 마커
fn master_markers(c: &Clip) -> String {
    let r = Rate::from_fps(c.info.fps);
    let total = r.frames(c.info.duration).max(1);
    let mut x = String::new();
    for (k, rg) in clip_ranges(c, false).iter().enumerate() {
        let (i, o) = frame_range(rg, r, total);
        let _ = write!(x, "<marker><name>{}</name><comment></comment><in>{i}</in><out>{o}</out></marker>", esc(&t!("구간 {}", "Range {}", k + 1)));
    }
    for m in &c.markers {
        let label = if m.note.trim().is_empty() { crate::i18n::tr("마커", "Marker").to_string() } else { m.note.trim().to_string() };
        let _ = write!(x, "<marker><name>{}</name><comment>{}</comment><in>{}</in><out>-1</out></marker>", esc(&label), esc(m.note.trim()), r.frames(m.t));
    }
    x
}

/// 빈 구성:
/// - 푸티지(마스터 클립): 키워드가 있으면 첫 키워드 빈, 없으면 '쎈스컬 클립' 빈. 첫 구간이 인/아웃으로, 모든 구간이 길이 있는 마커로 들어간다.
/// - '구간 (서브클립)' 빈: 고른 구간마다 서브클립 하나(그 구간만 인/아웃).
fn bins_xml(clips: &[Clip], defined: &mut [bool]) -> String {
    let plain = crate::i18n::tr("쎈스컬 클립", "Sense Cull clips").to_string();
    let mut order: Vec<String> = vec![];
    for c in clips {
        let k = c.keywords.first().cloned().unwrap_or_else(|| plain.clone());
        if !order.contains(&k) {
            order.push(k);
        }
    }
    let mut x = String::new();
    for k in order {
        let mut kids = String::new();
        for (ci, c) in clips.iter().enumerate() {
            if c.keywords.first().unwrap_or(&plain) != &k {
                continue;
            }
            kids.push_str(&bin_clip(ci, c, defined, None, &master_markers(c)));
        }
        let _ = write!(x, "<bin><name>{}</name><children>{kids}</children></bin>\n", esc(&k));
    }
    let mut subs = String::new();
    for (ci, c) in clips.iter().enumerate() {
        let r = Rate::from_fps(c.info.fps);
        let total = r.frames(c.info.duration).max(1);
        for (k, rg) in clip_ranges(c, false).iter().enumerate() {
            let (i, o) = frame_range(rg, r, total);
            subs.push_str(&bin_clip(ci, c, defined, Some((k + 1, i, o)), ""));
        }
    }
    if !subs.is_empty() {
        let _ = write!(x, "<bin><name>{}</name><children>{subs}</children></bin>\n", esc(crate::i18n::tr("구간 (서브클립)", "Ranges (subclips)")));
    }
    x
}

/// 시퀀스 XML 만들기. `whole` = 구간이 없는 클립은 통째로 넣기.
pub fn build(seq_name: &str, clips: &[Clip], whole: bool) -> String {
    let first = clips.first().map(|c| c.info.clone()).unwrap_or_default();
    let rate = Rate::from_fps(first.fps);
    let (sw, sh) = (first.width.max(16), first.height.max(16));
    let mut video = String::new();
    let mut audio = String::new();
    let mut t = 0i64; // 시퀀스 위 현재 위치(프레임)
    let mut n = 0usize; // clipitem 번호
    let mut defined = vec![false; clips.len()];
    let bins = bins_xml(clips, &mut defined);
    let segs = segments(clips, whole);
    let multi: Vec<usize> = clips.iter().map(|c| clip_ranges(c, whole).len()).collect();

    for (ci, r) in segs {
        let c = &clips[ci];
        let name = file_name(c);
        let total = rate.frames(c.info.duration).max(1);
        let file_id = format!("file-{}", ci + 1);
        let master = format!("masterclip-{}", ci + 1);
        // 같은 클립의 몇 번째 구간인지(시간 순)
        let nth = clip_ranges(c, whole).iter().position(|x| x.start == r.start && x.end == r.end).unwrap_or(0) + 1;
        let fin = rate.frames(r.start).min(total - 1);
        let fout = rate.frames(r.end).clamp(fin + 1, total);
        let len = fout - fin;
        n += 1;
        let (vid, aid) = (format!("clipitem-{}", 2 * n - 1), format!("clipitem-{}", 2 * n));
        let file = file_xml(ci, c, &mut defined);
        // 이 구간 안의 마커(원본 기준 프레임)
        let mut markers = String::new();
        for m in &c.markers {
            if m.t >= r.start && m.t <= r.end {
                let label = if m.note.trim().is_empty() { crate::i18n::tr("마커", "Marker").to_string() } else { m.note.trim().to_string() };
                let _ = write!(markers, "<marker><name>{}</name><comment>{}</comment><in>{}</in><out>-1</out></marker>", esc(&label), esc(m.note.trim()), rate.frames(m.t));
            }
        }
        let label = if multi[ci] > 1 { format!("{name} ({nth})") } else { name.clone() };
        let links = if c.info.has_audio {
            format!(
                "<link><linkclipref>{vid}</linkclipref><mediatype>video</mediatype><trackindex>1</trackindex><clipindex>{n}</clipindex></link><link><linkclipref>{aid}</linkclipref><mediatype>audio</mediatype><trackindex>1</trackindex><clipindex>{n}</clipindex><groupindex>1</groupindex></link>"
            )
        } else {
            String::new()
        };
        let common = format!(
            "<masterclipid>{master}</masterclipid><name>{}</name><enabled>TRUE</enabled><duration>{total}</duration>{}<start>{t}</start><end>{}</end><in>{fin}</in><out>{fout}</out>",
            esc(&label),
            rate.xml(),
            t + len
        );
        let (lab, com) = (labels_xml(c), comment_xml(c));
        let _ = write!(video, "<clipitem id=\"{vid}\">{common}{file}{markers}{com}{lab}{links}</clipitem>");
        if c.info.has_audio {
            let _ = write!(audio, "<clipitem id=\"{aid}\">{common}<file id=\"{file_id}\"/><sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>{lab}{links}</clipitem>");
        }
        t += len;
    }

    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE xmeml>\n<xmeml version=\"4\">\n");
    x.push_str(&bins);
    let _ = write!(
        x,
        "<sequence id=\"sequence-1\"><name>{}</name><duration>{t}</duration>{}<timecode>{}<string>00:00:00:00</string><frame>0</frame><displayformat>NDF</displayformat></timecode><media><video><format><samplecharacteristics>{}<width>{sw}</width><height>{sh}</height><anamorphic>FALSE</anamorphic><pixelaspectratio>square</pixelaspectratio><fielddominance>none</fielddominance></samplecharacteristics></format><track>{video}</track></video><audio><numOutputChannels>2</numOutputChannels><format><samplecharacteristics><depth>16</depth><samplerate>48000</samplerate></samplecharacteristics></format><track premiereTrackType=\"Stereo\">{audio}</track></audio></media></sequence>\n",
        esc(seq_name),
        rate.xml(),
        rate.xml(),
        rate.xml()
    );
    x.push_str("</xmeml>\n");
    x
}

/// 들어갈 구간 수(안내용)
pub fn count(clips: &[Clip], whole: bool) -> usize {
    clips.iter().map(|c| clip_ranges(c, whole).len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(path: &str, ranges: &[(f64, f64)], audio: bool) -> Clip {
        Clip {
            path: PathBuf::from(path),
            info: VideoInfo { duration: 20.0, fps: 29.97, width: 3840, height: 2160, has_audio: audio, ..Default::default() },
            ranges: ranges.iter().map(|&(start, end)| Range { start, end, order: None }).collect(),
            markers: vec![Marker { t: 2.0, note: "웃음 <좋음>".into() }],
            rating: 4,
            label: None,
            keywords: vec![],
            tc: None,
        }
    }

    #[test]
    fn rates() {
        assert_eq!(Rate::from_fps(29.97002997), Rate { timebase: 30, ntsc: true });
        assert_eq!(Rate::from_fps(23.976), Rate { timebase: 24, ntsc: true });
        assert_eq!(Rate::from_fps(25.0), Rate { timebase: 25, ntsc: false });
        assert_eq!(Rate::from_fps(59.94), Rate { timebase: 60, ntsc: true });
        assert_eq!(Rate { timebase: 30, ntsc: true }.frames(10.0), 300);
    }

    #[test]
    fn url_windows_korean() {
        let u = path_url(Path::new("D:\\촬영\\a b.MP4"));
        assert_eq!(u, "file://localhost/D%3a/%ec%b4%ac%ec%98%81/a%20b.MP4");
        assert_eq!(path_url(Path::new("/Volumes/SSD/x.mov")), "file://localhost/Volumes/SSD/x.mov");
    }

    #[test]
    fn sequence_layout() {
        let clips = vec![clip("D:\\a.MP4", &[(1.0, 3.0), (5.0, 6.0)], true), clip("D:\\b.MP4", &[], false)];
        let x = build("셀렉", &clips, true);
        // a: 2구간(60f + 30f), b: 통째로(599f)
        assert!(x.contains("<start>0</start><end>60</end><in>30</in><out>90</out>"), "{x}");
        assert!(x.contains("<start>60</start><end>90</end><in>150</in><out>180</out>"));
        assert!(x.contains("<start>90</start><end>689</end><in>0</in><out>599</out>"));
        // 파일 정의는 한 번만, 다음부터는 참조
        assert_eq!(x.matches("<pathurl>").count(), 2);
        assert!(x.contains("<file id=\"file-1\"/>"));
        // 마커는 구간 안에 있는 것만, 특수문자 이스케이프
        assert_eq!(x.matches("웃음 &lt;좋음&gt;</name>").count(), 4); // 시퀀스(a 1구간 + b 전체) + 푸티지 2개
        assert!(x.contains("premiereTrackType=\"Stereo\""));
        assert_eq!(count(&clips, false), 2);
        assert!(x.starts_with("<?xml"));
        // 키워드가 없으면 '쎈스컬 클립' 빈에 푸티지, 구간마다 서브클립
        assert!(x.contains("<bin><name>쎈스컬 클립</name>") || x.contains("<bin><name>Sense Cull clips</name>"));
        // 푸티지 a: 첫 구간이 인/아웃, 두 구간 모두 길이 있는 마커
        assert!(x.contains("<ismasterclip>TRUE</ismasterclip><duration>599</duration><rate><timebase>30</timebase><ntsc>TRUE</ntsc></rate><in>30</in><out>90</out>"), "{x}");
        assert!(x.contains("<in>150</in><out>180</out></marker>"));
        // 서브클립 2개(a 의 구간), b 는 구간이 없어 서브클립 없음
        assert_eq!(x.matches("<ismasterclip>FALSE</ismasterclip>").count(), 2);
        assert!(x.contains("<subclipinfo><startoffset>150</startoffset><endoffset>419</endoffset></subclipinfo>"));
    }

    #[test]
    fn order_labels_bins() {
        let mut clips = vec![clip("D:\\a.MP4", &[(1.0, 3.0), (5.0, 6.0)], true), clip("D:\\b.MP4", &[(0.0, 1.0)], false)];
        // 러프컷: b 를 맨 앞, a 의 두 번째 구간을 그다음
        clips[1].ranges[0].order = Some(0);
        clips[0].ranges[1].order = Some(1);
        clips[0].label = Some(Label::Red);
        clips[0].keywords = vec!["인터뷰".into(), "실내".into()];
        clips[1].tc = Some(Timecode { frame: 30 * 3600, fps: 30, drop: false });
        let segs = segments(&clips, false);
        assert_eq!(segs.iter().map(|(c, r)| (*c, r.start)).collect::<Vec<_>>(), vec![(1, 0.0), (0, 5.0), (0, 1.0)]);
        let x = build("s", &clips, false);
        assert!(x.contains("<start>0</start><end>30</end><in>0</in><out>30</out>"), "{x}");
        assert!(x.contains("<label2>Rose</label2>"));
        // 빈은 시퀀스보다 먼저, 파일 정의는 빈에서
        let bin = x.find("<bin><name>인터뷰</name>").unwrap();
        assert!(bin < x.find("<sequence").unwrap());
        assert!(x[bin..].find("<pathurl>").unwrap() < x[bin..].find("</bin>").unwrap());
        // 키워드 없는 b 는 '쎈스컬 클립' 빈, 서브클립 빈은 따로
        assert_eq!(x.matches("<bin>").count(), 3);
        assert_eq!(x.matches("<pathurl>").count(), 2);
        assert!(x.contains("<string>01:00:00:00</string>"));
    }
}

#[cfg(test)]
mod dump {
    /// SC_XML_DUMP=파일 cargo test dump_xml -- --ignored
    #[test]
    #[ignore]
    fn dump_xml() {
        let p = std::env::var("SC_XML_DUMP").unwrap();
        let mk = |path: &str, r: &[(f64, f64)], a: bool| super::Clip {
            path: path.into(),
            info: crate::video::VideoInfo { duration: 12.012, fps: 29.97002997, width: 3840, height: 2160, has_audio: a, ..Default::default() },
            ranges: r.iter().map(|&(start, end)| crate::model::Range { start, end, order: None }).collect(),
            markers: vec![crate::model::Marker { t: 2.0, note: "좋은 표정".into() }],
            rating: 4,
            label: Some(crate::model::Label::Green),
            keywords: vec!["인터뷰".into()],
            tc: Some(crate::meta::Timecode { frame: 14 * 3600 * 30, fps: 30, drop: false }),
        };
        let mut clips = vec![mk("D:\\촬영\\P1000101.MP4", &[(1.0, 3.0), (5.0, 6.5)], true), mk("D:\\촬영\\P1000102.MP4", &[], true)];
        clips[1].keywords = vec!["B롤".into()];
        clips[1].label = None;
        clips[0].ranges[1].order = Some(0);
        std::fs::write(p, super::build("쎈스컬 셀렉", &clips, true)).unwrap();
    }
}
