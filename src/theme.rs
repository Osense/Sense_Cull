//! WSNS 디자인 컨셉(다크·라이트): 보라→하늘 브랜드, 낮은 대비의 짙은 회색 면, 둥근 모서리, 옅은 그림자.

use eframe::egui::{self, Color32, CornerRadius, Shadow, Stroke};
use std::sync::atomic::{AtomicBool, Ordering};

pub const BRAND: Color32 = Color32::from_rgb(0x9A, 0x84, 0xFF);
pub const BRAND_DEEP: Color32 = Color32::from_rgb(0x7C, 0x5C, 0xF0);
pub const SKY: Color32 = Color32::from_rgb(0x7F, 0xD3, 0xEA);

/// 지금 라이트 모드인지(매 프레임 화면 테마에서 맞춘다)
static LIGHT: AtomicBool = AtomicBool::new(false);
pub fn set_light(on: bool) {
    LIGHT.store(on, Ordering::Relaxed);
}
pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}
const fn pick2(light: bool, l: Color32, d: Color32) -> Color32 {
    if light { l } else { d }
}

// 면·글씨 색. 라이트는 WSNS 사이트 톤(#F6F6FA 배경, #1D1C2A 본문), 보조 글씨도 대비 7:1 이상.
pub fn bg() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0xFF, 0xFF, 0xFF), Color32::from_rgb(0x13, 0x13, 0x18))
}
pub fn card() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0xF6, 0xF6, 0xFA), Color32::from_rgb(0x1B, 0x1B, 0x22))
}
pub fn raised() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0xE6, 0xE6, 0xEE), Color32::from_rgb(0x25, 0x25, 0x2E))
}
pub fn hover() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0xD9, 0xD9, 0xE5), Color32::from_rgb(0x2F, 0x2F, 0x3A))
}
/// 본문 글씨
pub fn text() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0x1D, 0x1C, 0x2A), Color32::from_rgb(0xF4, 0xF4, 0xF8))
}
/// 보조 글씨(설명). 연해 보이지 않게 대비 7:1 이상.
pub fn text2() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0x45, 0x45, 0x57), Color32::from_rgb(0xB4, 0xB5, 0xC2))
}
/// 꺼진 항목 글씨(탈락 등)
pub fn text3() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0x7A, 0x7A, 0x8A), Color32::from_rgb(0x80, 0x80, 0x8E))
}
pub fn line() -> Color32 {
    pick2(is_light(), Color32::from_rgba_unmultiplied(0, 0, 0, 40), Color32::from_rgba_unmultiplied(255, 255, 255, 26))
}
/// 글씨로 쓰는 브랜드 보라(라이트에서는 진하게)
pub fn brand() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0x5B, 0x3F, 0xD6), BRAND)
}
pub fn sky() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0x0B, 0x6E, 0x8C), SKY)
}
pub fn green() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0x12, 0x7A, 0x4E), Color32::from_rgb(60, 196, 140))
}
pub fn red() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0xC6, 0x28, 0x28), Color32::from_rgb(239, 68, 68))
}
pub fn orange() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0xB4, 0x5A, 0x0A), Color32::from_rgb(242, 166, 90))
}
pub fn star() -> Color32 {
    pick2(is_light(), Color32::from_rgb(0xD9, 0x8E, 0x00), Color32::from_rgb(255, 201, 77))
}

/// 보라 10% 배경(선택/활성 상태)
pub fn brand_soft() -> Color32 {
    if is_light() { Color32::from_rgba_unmultiplied(0x7C, 0x5C, 0xF0, 34) } else { Color32::from_rgba_unmultiplied(0x9A, 0x84, 0xFF, 30) }
}
/// 보라 40% 테두리
pub fn brand_line() -> Color32 {
    if is_light() { Color32::from_rgba_unmultiplied(0x7C, 0x5C, 0xF0, 140) } else { Color32::from_rgba_unmultiplied(0x9A, 0x84, 0xFF, 110) }
}

/// 옵션의 화면 모드: "dark" / "light" / "system"
pub fn apply(ctx: &egui::Context, mode: &str) {
    for light in [false, true] {
        set_light(light);
        let v = visuals(light);
        ctx.set_visuals_of(if light { egui::Theme::Light } else { egui::Theme::Dark }, v);
    }
    ctx.set_theme(match mode {
        "light" => egui::ThemePreference::Light,
        "system" => egui::ThemePreference::System,
        _ => egui::ThemePreference::Dark,
    });
    set_light(ctx.theme() == egui::Theme::Light);
    style(ctx);
}

fn visuals(light: bool) -> egui::Visuals {
    #[allow(non_snake_case)]
    let (CARD, RAISED, HOVER, TEXT, TEXT2, LINE, BG) = (card(), raised(), hover(), text(), text2(), line(), bg());
    let mut v = if light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.override_text_color = None;
    v.panel_fill = CARD;
    v.window_fill = CARD;
    v.extreme_bg_color = BG;
    v.faint_bg_color = if light { Color32::from_rgb(0xEE, 0xEE, 0xF4) } else { Color32::from_rgb(0x20, 0x20, 0x28) };
    v.code_bg_color = RAISED;
    v.text_edit_bg_color = Some(BG);
    v.hyperlink_color = sky();
    v.warn_fg_color = star();
    v.error_fg_color = red();
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(12);
    let sh = if light { 40 } else { 90 };
    v.window_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(sh) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(sh) };
    v.selection.bg_fill = if light { Color32::from_rgba_unmultiplied(0x7C, 0x5C, 0xF0, 60) } else { Color32::from_rgba_unmultiplied(0x9A, 0x84, 0xFF, 70) };
    v.selection.stroke = Stroke::new(1.0, brand());
    v.slider_trailing_fill = true;
    v.striped = true;

    let r = CornerRadius::same(10);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT2);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = RAISED;
    w.inactive.weak_bg_fill = RAISED;
    w.inactive.bg_stroke = if light { Stroke::new(1.0, LINE) } else { Stroke::NONE };
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = HOVER;
    w.hovered.weak_bg_fill = HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, brand_line());
    w.hovered.fg_stroke = Stroke::new(1.5, TEXT);
    w.hovered.corner_radius = r;
    w.active.bg_fill = brand_soft();
    w.active.weak_bg_fill = brand_soft();
    w.active.bg_stroke = Stroke::new(1.0, brand());
    w.active.fg_stroke = Stroke::new(1.5, TEXT);
    w.active.corner_radius = r;
    w.open.bg_fill = RAISED;
    w.open.weak_bg_fill = RAISED;
    w.open.bg_stroke = Stroke::new(1.0, brand_line());
    w.open.fg_stroke = Stroke::new(1.0, TEXT);
    w.open.corner_radius = r;
    v
}

fn style(ctx: &egui::Context) {
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
        s.spacing.window_margin = egui::Margin::same(14);
        s.spacing.interact_size.y = 24.0;
        // 작은 안내 글씨가 너무 작아 읽기 힘들어서 키운다(기본 9 → 12)
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    });
}

/// 알약형 칩(필터 등). 켜지면 보라 10% 배경 + 보라 40% 테두리.
pub fn chip(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    let (fill, stroke, color) = if on { (brand_soft(), Stroke::new(1.0, brand_line()), text()) } else { (Color32::TRANSPARENT, Stroke::new(1.0, line()), text2()) };
    ui.add(egui::Button::new(egui::RichText::new(label).color(color)).fill(fill).stroke(stroke).corner_radius(CornerRadius::same(127)))
}

/// 주요 버튼(브랜드 색)
pub fn primary(label: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.to_string()).color(Color32::WHITE).strong()).fill(BRAND_DEEP).corner_radius(CornerRadius::same(10))
}

/// 작은 번호 라벨 01·02
pub fn step_no(ui: &mut egui::Ui, n: usize) {
    ui.label(egui::RichText::new(format!("{n:02}")).size(11.0).color(brand()).strong());
}
