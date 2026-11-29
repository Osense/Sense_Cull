//! 프리미어 프로 · 다빈치 리졸브용 XML(Final Cut Pro 7 XML, "xmeml") 내보내기.
//!
//! XML 파일 하나만 프리미어에서 `파일 > 가져오기` 하면
//! - 고른 구간(인/아웃)을 순서대로 이어 붙인 **시퀀스**
//! - 클립 마커(메모 포함)
//!
//! 가 만들어진다. 원본 영상은 XML 안의 경로로 프리미어가 직접 찾아 연결한다(프록시 불필요).

use crate::model::{Marker, Range};
use crate::video::VideoInfo;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub struct Clip {
    pub path: PathBuf,
    pub info: VideoInfo,
    pub ranges: Vec<Range>,
    pub markers: Vec<Marker>,
    pub rating: u8,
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
        r.push(Range { start: 0.0, end: c.info.duration });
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

    for (ci, c) in clips.iter().enumerate() {
        let name = c.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let total = rate.frames(c.info.duration).max(1);
        let crate_rate = Rate::from_fps(c.info.fps);
        let file_id = format!("file-{}", ci + 1);
        let master = format!("masterclip-{}", ci + 1);
        for (ri, r) in clip_ranges(c, whole).iter().enumerate() {
            let fin = rate.frames(r.start).min(total - 1);
            let fout = rate.frames(r.end).clamp(fin + 1, total);
            let len = fout - fin;
            n += 1;
            let (vid, aid) = (format!("clipitem-{}", 2 * n - 1), format!("clipitem-{}", 2 * n));
            let file_xml = if defined[ci] {
                format!("<file id=\"{file_id}\"/>")
            } else {
                defined[ci] = true;
                let audio_media = if c.info.has_audio {
                    "<audio><samplecharacteristics><depth>16</depth><samplerate>48000</samplerate></samplecharacteristics><channelcount>2</channelcount></audio>"
                } else {
                    ""
                };
                format!(
                    "<file id=\"{file_id}\"><name>{}</name><pathurl>{}</pathurl>{}<duration>{}</duration><media><video><samplecharacteristics>{}<width>{}</width><height>{}</height><anamorphic>FALSE</anamorphic><pixelaspectratio>square</pixelaspectratio><fielddominance>none</fielddominance></samplecharacteristics></video>{audio_media}</media></file>",
                    esc(&name),
                    esc(&path_url(&c.path)),
                    crate_rate.xml(),
                    crate_rate.frames(c.info.duration).max(1),
                    crate_rate.xml(),
                    c.info.width,
                    c.info.height
                )
            };
            // 이 구간 안의 마커(원본 기준 프레임)
            let mut markers = String::new();
            for m in &c.markers {
                if m.t >= r.start && m.t <= r.end {
                    let label = if m.note.trim().is_empty() { "마커".to_string() } else { m.note.trim().to_string() };
                    let _ = write!(markers, "<marker><name>{}</name><comment>{}</comment><in>{}</in><out>-1</out></marker>", esc(&label), esc(m.note.trim()), rate.frames(m.t));
                }
            }
            let mut comment = String::new();
            if c.rating > 0 {
                comment = format!("<comments><mastercomment1>{}</mastercomment1></comments>", "★".repeat(c.rating as usize));
            }
            let label = if clip_ranges(c, whole).len() > 1 { format!("{name} ({})", ri + 1) } else { name.clone() };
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
            let _ = write!(video, "<clipitem id=\"{vid}\">{common}{file_xml}{markers}{comment}{links}</clipitem>");
            if c.info.has_audio {
                let _ = write!(
                    audio,
                    "<clipitem id=\"{aid}\">{common}<file id=\"{file_id}\"/><sourcetrack><mediatype>audio</mediatype><trackindex>1</trackindex></sourcetrack>{links}</clipitem>"
                );
            }
            t += len;
        }
    }

    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE xmeml>\n<xmeml version=\"4\">\n");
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
            ranges: ranges.iter().map(|&(start, end)| Range { start, end }).collect(),
            markers: vec![Marker { t: 2.0, note: "웃음 <좋음>".into() }],
            rating: 4,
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
        assert_eq!(x.matches("웃음 &lt;좋음&gt;</name>").count(), 2); // a 1구간 + b 전체
        assert!(x.contains("premiereTrackType=\"Stereo\""));
        assert_eq!(count(&clips, false), 2);
        assert!(x.starts_with("<?xml"));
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
            ranges: r.iter().map(|&(start, end)| crate::model::Range { start, end }).collect(),
            markers: vec![crate::model::Marker { t: 2.0, note: "좋은 표정".into() }],
            rating: 4,
        };
        let clips = vec![mk("D:\\촬영\\P1000101.MP4", &[(1.0, 3.0), (5.0, 6.5)], true), mk("D:\\촬영\\P1000102.MP4", &[], true)];
        std::fs::write(p, super::build("쎈스컬 셀렉", &clips, true)).unwrap();
    }
}
