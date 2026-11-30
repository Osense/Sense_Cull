//! 내보내기: 고른 파일을 (1) 무엇을 (2) 어떻게 (3) 어디로 (4) 어떤 이름으로 보낼지 한 창에서 정한다.
//!
//! - 대상: 선택한 것 / 채택 / 별점 N 이상 / I·O 구간 있는 영상 / 색 라벨 / 지금 보이는 목록
//! - 방법: XML 만(원본을 가리킴) / 복사(+XML, 사본을 가리킴) / 이동(+XML)
//! - 폴더: 내보낼 폴더 + 하위 폴더 규칙(태그)
//! - 이름: 원래 이름 또는 태그 규칙

use crate::apply::{self, Op, OpKind, Plan};
use crate::model::{Flag, Label, MediaItem};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    /// Ctrl·Shift 로 여러 개 고른 것(하나도 안 골랐으면 지금 보는 파일)
    Selected,
    #[default]
    Picks,
    Rating,
    Ranges,
    Label,
    Visible,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    #[default]
    XmlOnly,
    Copy,
    Move,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Opts {
    /// 고른 대상들(여러 개). `all` 이면 모두 맞아야, 아니면 하나라도 맞으면 들어간다.
    pub targets: Vec<Target>,
    pub all: bool,
    pub min_rating: u8,
    pub label: Label,
    /// 탈락(X)은 항상 빼기
    pub skip_rejects: bool,
    pub action: Action,
    /// 복사·이동할 때 XML 도 같이
    pub make_xml: bool,
    pub out_dir: Option<PathBuf>,
    pub use_sub: bool,
    pub sub_rule: String,
    pub use_name: bool,
    pub name_rule: String,
    /// XML: 구간(I/O)이 없는 영상은 통째로 넣기(끄면 빠짐)
    pub whole: bool,
    /// 사본 옆에 별점·라벨·키워드 XMP 기록
    pub write_xmp: bool,
    /// 복사본 검증
    pub verify: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            targets: vec![Target::Picks],
            all: false,
            min_rating: 3,
            label: Label::Red,
            skip_rejects: true,
            action: Action::XmlOnly,
            make_xml: true,
            out_dir: None,
            use_sub: false,
            sub_rule: "{년}-{월}-{일}".into(),
            use_name: false,
            name_rule: "{촬영일}_{카메라}_{번호}".into(),
            whole: true,
            write_xmp: true,
            verify: true,
        }
    }
}

impl Opts {
    pub fn xml(&self) -> bool {
        self.action == Action::XmlOnly || self.make_xml
    }
}

/// 이 대상에 들어가는지(탈락 빼기는 따로)
pub fn matches(t: Target, o: &Opts, it: &MediaItem) -> bool {
    let m = &it.marks;
    match t {
        Target::Picks => m.flag == Flag::Pick,
        Target::Rating => m.rating >= o.min_rating.max(1),
        Target::Ranges => it.kind.is_video() && !m.ranges.is_empty(),
        Target::Label => m.label == Some(o.label),
        Target::Selected | Target::Visible => true,
    }
}

fn in_target(items: &[MediaItem], o: &Opts, t: Target, i: usize, selected: &[usize], visible: &[usize]) -> bool {
    match t {
        Target::Selected => selected.contains(&i),
        Target::Visible => visible.contains(&i),
        _ => matches(t, o, &items[i]),
    }
}

fn finish(items: &[MediaItem], o: &Opts, mut v: Vec<usize>) -> Vec<usize> {
    v.retain(|&i| !(o.skip_rejects && items[i].marks.flag == Flag::Reject));
    v.sort_by_key(|&i| (items[i].captured, i));
    v.dedup();
    v
}

/// 대상 하나만 볼 때의 파일 번호(개수 안내용)
pub fn pick(items: &[MediaItem], o: &Opts, t: Target, selected: &[usize], visible: &[usize]) -> Vec<usize> {
    finish(items, o, (0..items.len()).filter(|&i| in_target(items, o, t, i, selected, visible)).collect())
}

/// 고른 대상들을 합친 파일 번호(촬영 순). 하나라도 맞으면(또는) / 모두 맞으면(그리고).
pub fn pick_all(items: &[MediaItem], o: &Opts, selected: &[usize], visible: &[usize]) -> Vec<usize> {
    if o.targets.is_empty() {
        return vec![];
    }
    let v = (0..items.len())
        .filter(|&i| {
            let mut hits = o.targets.iter().map(|&t| in_target(items, o, t, i, selected, visible));
            if o.all { hits.all(|h| h) } else { hits.any(|h| h) }
        })
        .collect();
    finish(items, o, v)
}

/// 파일 하나의 대상 폴더(내보낼 폴더 + 하위 폴더 규칙)
pub fn dest_dir(o: &Opts, out: &Path, it: &MediaItem) -> PathBuf {
    if o.use_sub && !o.sub_rule.trim().is_empty() {
        out.join(crate::import::folder_for(&o.sub_rule, it))
    } else {
        out.to_path_buf()
    }
}

/// 복사·이동 계획. 이름: 직접 지은 이름 > 규칙 > 원래 이름. 겹치면 번호를 붙인다.
pub fn plan(items: &[MediaItem], idxs: &[usize], o: &Opts) -> Plan {
    let mut plan = Plan::default();
    let kind = match o.action {
        Action::XmlOnly => return plan,
        Action::Copy => OpKind::Copy,
        Action::Move => OpKind::Move,
    };
    let Some(out) = &o.out_dir else { return plan };
    let mut taken: HashSet<String> = HashSet::new();
    for (n, &i) in idxs.iter().enumerate() {
        let it = &items[i];
        let stem = match &it.marks.new_stem {
            Some(s) => apply::sanitize(s),
            None if o.use_name && !o.name_rule.trim().is_empty() => apply::render_rule(&o.name_rule, it, n + 1),
            None => it.stem(),
        };
        let dir = dest_dir(o, out, it);
        let (dest, warning) = apply::unique_dest(&dir, &stem, &it.ext(), &it.path, &mut taken);
        if dest == it.path {
            continue; // 이미 그 자리
        }
        plan.ops.push(Op { item: i, kind, src: it.path.clone(), dest, size: it.size, warning });
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Kind, Marks, Range};

    fn item(name: &str, kind: Kind, marks: Marks, min: u32) -> MediaItem {
        MediaItem {
            path: Path::new("/src").join(name),
            kind,
            size: 10,
            captured: chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap().and_hms_opt(14, min, 0).unwrap(),
            captured_from_exif: true,
            meta: Default::default(),
            marks,
            saved_marks: Marks::default(),
        }
    }

    #[test]
    fn targets_and_plan() {
        let pk = Marks { flag: Flag::Pick, rating: 4, ..Default::default() };
        let io = Marks { ranges: vec![Range { start: 1.0, end: 2.0, order: None }], ..Default::default() };
        let rej = Marks { flag: Flag::Reject, rating: 5, ..Default::default() };
        let items = vec![
            item("A.MP4", Kind::Video, io.clone(), 3),
            item("B.JPG", Kind::Photo, pk.clone(), 1),
            item("C.MP4", Kind::Video, rej.clone(), 2),
            item("D.MP4", Kind::Video, Marks { label: Some(Label::Green), ..Default::default() }, 4),
        ];
        let o = Opts::default();
        assert_eq!(pick(&items, &o, Target::Picks, &[], &[]), vec![1]);
        assert_eq!(pick(&items, &o, Target::Ranges, &[], &[]), vec![0]);
        // 별점 3 이상: C 는 5점이지만 탈락이라 빠짐
        assert_eq!(pick(&items, &o, Target::Rating, &[], &[]), vec![1]);
        let o2 = Opts { skip_rejects: false, ..o.clone() };
        assert_eq!(pick(&items, &o2, Target::Rating, &[], &[]), vec![1, 2]);
        assert_eq!(pick(&items, &Opts { label: Label::Green, ..o.clone() }, Target::Label, &[], &[]), vec![3]);
        // 선택한 것: 촬영 순으로 정렬
        assert_eq!(pick(&items, &o, Target::Selected, &[3, 0, 1], &[]), vec![1, 0, 3]);
        // 여러 개: 채택 또는 구간 → B, A / 채택 그리고 별점 3+ → B / 아무것도 안 고르면 없음
        let multi = Opts { targets: vec![Target::Picks, Target::Ranges], ..o.clone() };
        assert_eq!(pick_all(&items, &multi, &[], &[]), vec![1, 0]);
        let and = Opts { targets: vec![Target::Picks, Target::Rating], all: true, ..o.clone() };
        assert_eq!(pick_all(&items, &and, &[], &[]), vec![1]);
        let and2 = Opts { targets: vec![Target::Picks, Target::Ranges], all: true, ..o.clone() };
        assert!(pick_all(&items, &and2, &[], &[]).is_empty());
        assert!(pick_all(&items, &Opts { targets: vec![], ..o.clone() }, &[], &[]).is_empty());

        let o = Opts {
            action: Action::Copy,
            out_dir: Some("/out".into()),
            use_sub: true,
            sub_rule: "{년}-{월}-{일}/{종류}".into(),
            use_name: true,
            name_rule: "{촬영시간}_{번호}".into(),
            ..Default::default()
        };
        let p = plan(&items, &[1, 0], &o);
        assert_eq!(p.ops.len(), 2);
        assert!(p.ops.iter().all(|op| op.kind == OpKind::Copy));
        let d0 = p.ops[0].dest.to_string_lossy().replace('\\', "/");
        assert!(d0.starts_with("/out/2026-11-28/"), "{d0}");
        assert!(d0.ends_with("/140100_001.JPG"), "{d0}");
        assert!(p.ops[1].dest.to_string_lossy().ends_with("140300_002.MP4"));
        // XML 만이면 파일 작업 없음
        assert!(plan(&items, &[1, 0], &Opts { action: Action::XmlOnly, ..o }).ops.is_empty());
    }
}
