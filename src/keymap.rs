//! 단축키 배치표와 "타자 연습"식 단축키 창.
//!
//! 오른손은 마우스, 왼손은 키보드 왼쪽(Q W E R / A S D F / Z X C V, 숫자 1~5)에 둔 채로
//! 자주 쓰는 기능을 모두 누를 수 있게 배치했다. 라이트룸·프리미어식 키(P X U I O M J K L)도 그대로 동작한다.

use crate::i18n::tr;
use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Pick,
    Nav,
    Range,
    Play,
    View,
}

impl Group {
    /// 어두운 키보드 그림 위에서 쓰는 색
    pub fn color(self) -> Color32 {
        match self {
            Group::Pick => Color32::from_rgb(60, 196, 140),
            Group::Nav => crate::theme::SKY,
            Group::Range => crate::theme::BRAND,
            Group::Play => Color32::from_rgb(242, 166, 90),
            Group::View => Color32::from_rgb(166, 167, 181),
        }
    }
    /// 창 배경(다크·라이트) 위 글씨 색
    pub fn text_color(self) -> Color32 {
        match self {
            Group::Pick => crate::theme::green(),
            Group::Nav => crate::theme::sky(),
            Group::Range => crate::theme::brand(),
            Group::Play => crate::theme::orange(),
            Group::View => crate::theme::text2(),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Group::Pick => tr("고르기", "Pick"),
            Group::Nav => tr("이동", "Move around"),
            Group::Range => tr("구간", "Ranges"),
            Group::Play => tr("재생", "Playback"),
            Group::View => tr("화면", "View"),
        }
    }
}

/// 키 하나의 기능: (키 글자, 묶음, 짧은 이름, 설명)
pub struct Bind {
    pub cap: &'static str,
    pub group: Group,
    pub short: &'static str,
    pub long: &'static str,
}

pub fn binds() -> Vec<Bind> {
    let b = |cap, group, short, long| Bind { cap, group, short, long };
    vec![
        b("`", Group::Pick, tr("별점 0", "★ 0"), tr("별점 지우기 (0 도 같음)", "Clear rating (same as 0)")),
        b("1", Group::Pick, "★1", tr("별점 1", "1 star")),
        b("2", Group::Pick, "★2", tr("별점 2", "2 stars")),
        b("3", Group::Pick, "★3", tr("별점 3", "3 stars")),
        b("4", Group::Pick, "★4", tr("별점 4", "4 stars")),
        b("5", Group::Pick, "★5", tr("별점 5", "5 stars")),
        b("6", Group::Pick, tr("빨강", "Red"), tr("색 라벨 빨강", "Red label")),
        b("7", Group::Pick, tr("노랑", "Yellow"), tr("색 라벨 노랑", "Yellow label")),
        b("8", Group::Pick, tr("초록", "Green"), tr("색 라벨 초록", "Green label")),
        b("9", Group::Pick, tr("파랑", "Blue"), tr("색 라벨 파랑", "Blue label")),
        b("Q", Group::Range, tr("시작점", "In"), tr("구간 시작 (I 와 같음)", "Range in (same as I)")),
        b("W", Group::Pick, tr("채택", "Pick"), tr("채택 켜기/끄기 (P 와 같음)", "Pick on / off (same as P)")),
        b("E", Group::Range, tr("끝점", "Out"), tr("구간 끝, 여기서 구간 완성 (O 와 같음)", "Range out, finishes the range (same as O)")),
        b("R", Group::Range, tr("마커", "Marker"), tr("마커 찍기 (M 과 같음)", "Add a marker (same as M)")),
        b("T", Group::View, tr("테크LUT", "Tech LUT"), tr("테크니컬 LUT 켜기/끄기", "Technical LUT on / off")),
        b("Y", Group::View, tr("룩LUT", "Look LUT"), tr("룩 LUT 켜기/끄기", "Look LUT on / off")),
        b("A", Group::Nav, tr("◀ 이전", "◀ Prev"), tr("이전 파일 (Shift: 선택 넓히기)", "Previous file (Shift: extend selection)")),
        b("S", Group::Pick, tr("탈락", "Reject"), tr("탈락 켜기/끄기 (X 와 같음)", "Reject on / off (same as X)")),
        b("D", Group::Nav, tr("다음 ▶", "Next ▶"), tr("다음 파일 (Shift: 선택 넓히기)", "Next file (Shift: extend selection)")),
        b("F", Group::Play, tr("재생", "Play"), tr("재생 / 정지 (Space 와 같음)", "Play / stop (same as Space)")),
        b("G", Group::Pick, tr("라벨", "Label"), tr("색 라벨 차례로 바꾸기 (빨강, 노랑, 초록, 파랑, 보라, 없음 순)", "Cycle the color label (red, yellow, green, blue, purple, none)")),
        b("Z", Group::Play, tr("◀ 1프레임", "◀ 1 frame"), tr("한 프레임 뒤로 (Shift: 1초)", "One frame back (Shift: 1 second)")),
        b("X", Group::Pick, tr("탈락", "Reject"), tr("탈락 (라이트룸식, S 와 같음)", "Reject (Lightroom style, same as S)")),
        b("C", Group::Play, tr("1프레임 ▶", "1 frame ▶"), tr("한 프레임 앞으로 (Shift: 1초)", "One frame forward (Shift: 1 second)")),
        b("V", Group::Pick, tr("표시 지움", "Unflag"), tr("채택·탈락 지우기 (U 와 같음)", "Clear pick / reject (same as U)")),
        b("B", Group::View, tr("보정", "Adjust"), tr("보정 켜기/끄기", "Adjust on / off")),
        b("Space", Group::Play, tr("재생 / 정지", "Play / stop"), tr("1배속 재생, 소리 포함", "1x playback with sound")),
    ]
}

/// 조합 키·오른손 키(표로만 보여 줌)
pub fn combos() -> Vec<(&'static str, &'static str)> {
    vec![
        ("Shift + A / D", tr("여러 개 선택 넓히기 (단축키가 모두에 적용)", "Extend the selection (shortcuts apply to all)")),
        ("Alt + 1~9", tr("즐겨찾기 폴더로 이동 예약 (다시 누르면 취소)", "Mark to move to a favorite folder (again to cancel)")),
        ("Ctrl + Alt + 1~9", tr("즐겨찾기 폴더로 복사 예약", "Mark to copy to a favorite folder")),
        ("Alt + 0 / Ctrl + Alt + 0", tr("이동 / 복사 예약 지우기", "Clear move / copy marks")),
        ("Ctrl + Z", tr("되돌리기", "Undo")),
        ("Ctrl + A / Esc", tr("전체 선택 / 선택 해제", "Select all / clear selection")),
        ("Ctrl + E", tr("내보내기 (XML·복사·이동)", "Export (XML, copy, move)")),
        ("Ctrl + Enter", tr("적용하기 화면", "Apply screen")),
        ("Ctrl + Shift + X", tr("이 클립의 구간 모두 지우기", "Clear all ranges of this clip")),
        ("Shift + M", tr("음소거", "Mute")),
        ("F1 / F2", tr("이 단축키 창 / 이름 바꾸기", "This shortcut window / rename")),
        (tr("오른손으로도", "Right hand too"), tr("방향키로 파일, J K L 셔틀, I O M 구간·마커, P 채택, U 지우기, , . 프레임", "Arrow keys for files, J K L shuttle, I O M ranges, P pick, U unflag, , . frames")),
    ]
}

/// 손가락 (0 왼새끼 · 1 왼약지 · 2 왼중지 · 3 왼검지 · 4 엄지 · 5 오른손)
fn finger_of(cap: &str) -> usize {
    match cap {
        "`" | "1" | "Q" | "A" | "Z" | "Tab" | "Caps" | "Shift" | "Ctrl" => 0,
        "2" | "W" | "S" | "X" => 1,
        "3" | "E" | "D" | "C" => 2,
        "4" | "5" | "R" | "T" | "F" | "G" | "V" | "B" => 3,
        "Space" | "Alt" => 4,
        _ => 5,
    }
}

fn finger_color(f: usize) -> Color32 {
    match f {
        0 => Color32::from_rgb(0x5B, 0x3F, 0x8C),
        1 => Color32::from_rgb(0x2F, 0x5D, 0x8A),
        2 => Color32::from_rgb(0x2C, 0x6E, 0x5A),
        3 => Color32::from_rgb(0x7A, 0x5A, 0x2A),
        4 => Color32::from_rgb(0x55, 0x55, 0x66),
        _ => Color32::from_rgb(0x2A, 0x2A, 0x33),
    }
}

fn finger_name(f: usize) -> &'static str {
    match f {
        0 => tr("새끼", "Pinky"),
        1 => tr("약지", "Ring"),
        2 => tr("중지", "Middle"),
        3 => tr("검지", "Index"),
        4 => tr("엄지", "Thumb"),
        _ => tr("오른손", "Right hand"),
    }
}

/// 키보드 그림 + 왼손 모양 + 오른손 마우스
pub fn keyboard(ui: &mut egui::Ui) {
    let u = 54.0; // 키 1칸
    let gap = 4.0;
    let rows: [&[(&str, f32)]; 5] = [
        &[("`", 1.0), ("1", 1.0), ("2", 1.0), ("3", 1.0), ("4", 1.0), ("5", 1.0), ("6", 1.0), ("7", 1.0), ("8", 1.0), ("9", 1.0), ("0", 1.0)],
        &[("Tab", 1.5), ("Q", 1.0), ("W", 1.0), ("E", 1.0), ("R", 1.0), ("T", 1.0), ("Y", 1.0), ("U", 1.0), ("I", 1.0), ("O", 1.0), ("P", 1.0)],
        &[("Caps", 1.75), ("A", 1.0), ("S", 1.0), ("D", 1.0), ("F", 1.0), ("G", 1.0), ("H", 1.0), ("J", 1.0), ("K", 1.0), ("L", 1.0)],
        &[("Shift", 2.25), ("Z", 1.0), ("X", 1.0), ("C", 1.0), ("V", 1.0), ("B", 1.0), ("N", 1.0), ("M", 1.0), (",", 1.0), (".", 1.0)],
        &[("Ctrl", 1.5), ("Alt", 1.5), ("Space", 6.0)],
    ];
    let binds = binds();
    let kb_w = 11.0 * (u + gap) + 0.5 * u;
    let mouse_w = 170.0;
    let hand_h = 124.0;
    let size = Vec2::new(kb_w + mouse_w, 5.0 * (u + gap) + hand_h);
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect.expand(6.0));
    // 키보드 그림은 다크·라이트 모두 어두운 판 위에 그린다(키 색 대비 유지)
    p.rect_filled(rect.expand(6.0), CornerRadius::same(14), Color32::from_rgb(0x16, 0x16, 0x1C));
    let pointer = ui.ctx().pointer_hover_pos();
    let mut hover: Option<String> = None;
    let mut centers: std::collections::HashMap<&str, Pos2> = Default::default();

    for (r, row) in rows.iter().enumerate() {
        let mut x = rect.left() + r as f32 * 0.0;
        let y = rect.top() + r as f32 * (u + gap);
        for &(cap, w) in row.iter() {
            let kr = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w * u + (w - 1.0) * gap, u));
            x += w * u + w * gap;
            let f = finger_of(cap);
            let bind = binds.iter().find(|b| b.cap == cap);
            let fill = if bind.is_some() { finger_color(f) } else { finger_color(f).gamma_multiply(0.35) };
            p.rect_filled(kr, CornerRadius::same(8), fill);
            if let Some(b) = bind {
                p.rect_stroke(kr, CornerRadius::same(8), Stroke::new(1.5, b.group.color()), StrokeKind::Inside);
                p.text(kr.left_top() + Vec2::new(6.0, 4.0), egui::Align2::LEFT_TOP, cap, FontId::proportional(15.0), Color32::WHITE);
                p.text(kr.center_bottom() - Vec2::new(0.0, 6.0), egui::Align2::CENTER_BOTTOM, b.short, FontId::proportional(11.0), b.group.color());
                if pointer.is_some_and(|q| kr.contains(q)) {
                    hover = Some(format!("{cap}: {}  ({} · {})", b.long, finger_name(f), b.group.name()));
                }
            } else {
                p.text(kr.left_top() + Vec2::new(6.0, 4.0), egui::Align2::LEFT_TOP, cap, FontId::proportional(13.0), Color32::from_gray(120));
            }
            centers.insert(cap, kr.center());
        }
    }

    // 왼손: 키보드 아래에, 손가락마다 같은 색으로. 집게(검지)는 F, 중지 D, 약지 S, 새끼 A, 엄지 Space.
    let kb_bottom = rect.top() + 5.0 * (u + gap);
    let palm = Rect::from_min_size(Pos2::new(centers["A"].x - 26.0, kb_bottom + 62.0), Vec2::new(centers["F"].x - centers["A"].x + 52.0, 52.0));
    let tips = [("A", 0usize), ("S", 1), ("D", 2), ("F", 3)];
    for (cap, f) in tips {
        let x = centers[cap].x;
        let top = kb_bottom + 10.0 + if f == 2 { 0.0 } else if f == 0 { 14.0 } else { 5.0 };
        let r = Rect::from_min_max(Pos2::new(x - 12.0, top), Pos2::new(x + 12.0, palm.top() + 10.0));
        p.rect_filled(r, CornerRadius::same(12), finger_color(f));
        p.rect_stroke(r, CornerRadius::same(12), Stroke::new(1.2, Color32::from_gray(200)), StrokeKind::Inside);
        p.text(Pos2::new(x, top + 6.0), egui::Align2::CENTER_TOP, cap, FontId::proportional(12.0), Color32::WHITE);
        // 키보드의 홈 키 표시
        p.circle_stroke(centers[cap], u * 0.42, Stroke::new(2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 160)));
    }
    // 엄지: 손바닥 오른쪽에서 Space 쪽으로
    let th = Rect::from_min_size(Pos2::new(palm.right() - 6.0, palm.top() + 6.0), Vec2::new(70.0, 22.0));
    p.rect_filled(th, CornerRadius::same(11), finger_color(4));
    p.rect_stroke(th, CornerRadius::same(11), Stroke::new(1.2, Color32::from_gray(200)), StrokeKind::Inside);
    p.text(th.right_center() - Vec2::new(8.0, 0.0), egui::Align2::RIGHT_CENTER, "Space", FontId::proportional(11.0), Color32::WHITE);
    p.rect_filled(palm, CornerRadius::same(22), Color32::from_rgb(0x3A, 0x3A, 0x48));
    p.rect_stroke(palm, CornerRadius::same(22), Stroke::new(1.2, Color32::from_gray(200)), StrokeKind::Inside);
    p.text(palm.center(), egui::Align2::CENTER_CENTER, tr("왼손 (A S D F 위에)", "Left hand (on A S D F)"), FontId::proportional(13.0), Color32::WHITE);

    // 오른손: 마우스
    let mx = rect.left() + kb_w + mouse_w / 2.0;
    let m = Rect::from_center_size(Pos2::new(mx, rect.top() + 1.6 * u), Vec2::new(74.0, 112.0));
    p.rect_filled(m, CornerRadius::same(36), Color32::from_rgb(0x2F, 0x2F, 0x3A));
    p.rect_stroke(m, CornerRadius::same(36), Stroke::new(1.5, crate::theme::SKY), StrokeKind::Inside);
    p.line_segment([Pos2::new(m.center().x, m.top() + 4.0), Pos2::new(m.center().x, m.top() + 44.0)], Stroke::new(1.5, crate::theme::SKY));
    p.line_segment([Pos2::new(m.left() + 4.0, m.top() + 44.0), Pos2::new(m.right() - 4.0, m.top() + 44.0)], Stroke::new(1.5, crate::theme::SKY));
    p.rect_filled(Rect::from_center_size(Pos2::new(m.center().x, m.top() + 24.0), Vec2::new(8.0, 18.0)), CornerRadius::same(4), crate::theme::SKY);
    let lines = [tr("오른손: 마우스", "Right hand: mouse"), tr("클릭: 파일 고르기", "Click: choose a file"), tr("Ctrl·Shift+클릭: 여러 개", "Ctrl / Shift-click: several"), tr("타임라인 끌기: 탐색", "Drag timeline: seek"), tr("버튼·별 클릭", "Click buttons and stars")];
    for (k, l) in lines.iter().enumerate() {
        p.text(Pos2::new(mx, m.bottom() + 12.0 + k as f32 * 17.0), egui::Align2::CENTER_TOP, *l, FontId::proportional(if k == 0 { 13.0 } else { 11.5 }), if k == 0 { Color32::WHITE } else { Color32::from_gray(190) });
    }

    if let Some(h) = hover {
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), ui.scope_id().with("kbtip"), egui::PopupAnchor::Pointer).show(|ui| {
            ui.label(h);
        });
    }
}

/// 둥근 손가락 하나(뿌리 → 끝)
#[allow(dead_code)]
fn finger(p: &egui::Painter, root: Pos2, tip: Pos2, w: f32, fill: Color32, edge: Color32) {
    let steps = 12;
    for k in 0..=steps {
        let t = k as f32 / steps as f32;
        p.circle_filled(root + (tip - root) * t, w / 2.0, fill);
    }
    p.circle_stroke(tip, w / 2.0, Stroke::new(1.5, edge));
}

/// 손가락 색 범례
pub fn legend(ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        for f in 0..5 {
            let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(3), finger_color(f));
            ui.label(egui::RichText::new(finger_name(f)).size(12.0));
            ui.add_space(6.0);
        }
        ui.separator();
        for g in [Group::Pick, Group::Nav, Group::Range, Group::Play, Group::View] {
            ui.label(egui::RichText::new(format!("■ {}", g.name())).size(12.0).color(g.text_color()));
        }
    });
}
