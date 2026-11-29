//! WSNS 디자인 컨셉(다크): 보라→하늘 브랜드, 낮은 대비의 짙은 회색 면, 둥근 모서리, 옅은 그림자.

use eframe::egui::{self, Color32, CornerRadius, Shadow, Stroke};

pub const BRAND: Color32 = Color32::from_rgb(0x9A, 0x84, 0xFF);
pub const BRAND_DEEP: Color32 = Color32::from_rgb(0x7C, 0x5C, 0xF0);
pub const SKY: Color32 = Color32::from_rgb(0x7F, 0xD3, 0xEA);
pub const BG: Color32 = Color32::from_rgb(0x13, 0x13, 0x18);
pub const CARD: Color32 = Color32::from_rgb(0x1B, 0x1B, 0x22);
pub const RAISED: Color32 = Color32::from_rgb(0x25, 0x25, 0x2E);
pub const HOVER: Color32 = Color32::from_rgb(0x2F, 0x2F, 0x3A);
pub const TEXT: Color32 = Color32::from_rgb(0xF4, 0xF4, 0xF8);
pub const TEXT2: Color32 = Color32::from_rgb(0xA6, 0xA7, 0xB5);
pub const LINE: Color32 = Color32::from_rgba_premultiplied(26, 26, 26, 26); // 흰색 10%

/// 보라 10% 배경(선택/활성 상태)
pub fn brand_soft() -> Color32 {
    Color32::from_rgba_unmultiplied(0x9A, 0x84, 0xFF, 30)
}
/// 보라 40% 테두리
pub fn brand_line() -> Color32 {
    Color32::from_rgba_unmultiplied(0x9A, 0x84, 0xFF, 110)
}

pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.override_text_color = None;
    v.panel_fill = CARD;
    v.window_fill = CARD;
    v.extreme_bg_color = BG;
    v.faint_bg_color = Color32::from_rgb(0x20, 0x20, 0x28);
    v.code_bg_color = RAISED;
    v.text_edit_bg_color = Some(BG);
    v.hyperlink_color = SKY;
    v.warn_fg_color = Color32::from_rgb(255, 201, 77);
    v.error_fg_color = Color32::from_rgb(239, 68, 68);
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(90) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(80) };
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x9A, 0x84, 0xFF, 70);
    v.selection.stroke = Stroke::new(1.0, BRAND);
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
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = HOVER;
    w.hovered.weak_bg_fill = HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, brand_line());
    w.hovered.fg_stroke = Stroke::new(1.5, TEXT);
    w.hovered.corner_radius = r;
    w.active.bg_fill = brand_soft();
    w.active.weak_bg_fill = brand_soft();
    w.active.bg_stroke = Stroke::new(1.0, BRAND);
    w.active.fg_stroke = Stroke::new(1.5, TEXT);
    w.active.corner_radius = r;
    w.open.bg_fill = RAISED;
    w.open.weak_bg_fill = RAISED;
    w.open.bg_stroke = Stroke::new(1.0, brand_line());
    w.open.fg_stroke = Stroke::new(1.0, TEXT);
    w.open.corner_radius = r;
    ctx.set_visuals(v);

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
    let (fill, stroke, color) = if on { (brand_soft(), Stroke::new(1.0, brand_line()), TEXT) } else { (Color32::TRANSPARENT, Stroke::new(1.0, LINE), TEXT2) };
    ui.add(egui::Button::new(egui::RichText::new(label).color(color)).fill(fill).stroke(stroke).corner_radius(CornerRadius::same(127)))
}

/// 주요 버튼(브랜드 색)
pub fn primary(label: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.to_string()).color(Color32::WHITE).strong()).fill(BRAND_DEEP).corner_radius(CornerRadius::same(10))
}

/// 작은 번호 라벨 01·02
pub fn step_no(ui: &mut egui::Ui, n: usize) {
    ui.label(egui::RichText::new(format!("{n:02}")).size(11.0).color(BRAND).strong());
}
