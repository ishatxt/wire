//! Matte Carbon Obsidian & Signal Orange theme tokens and embedded geometric `W` icon.

use egui::{Color32, Context, CornerRadius, FontId, IconData, Margin, Stroke, TextStyle, Visuals};

// Strict ZERO-PURPLE Carbon Obsidian + Signal Orange palette
pub const BG_VOID: Color32 = Color32::from_rgb(0x07, 0x08, 0x0A);
pub const BG_CARD: Color32 = Color32::from_rgb(0x0E, 0x10, 0x14);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(0x15, 0x18, 0x1F);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x22);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x2A, 0x2E, 0x38);

pub const TEXT_BONE: Color32 = Color32::from_rgb(0xF4, 0xF4, 0xF0);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8E, 0x94, 0xA2);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x5E, 0x64, 0x72);

pub const ACCENT_ORANGE: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x00);
pub const ACCENT_ORANGE_HOVER: Color32 = Color32::from_rgb(0xFF, 0x65, 0x24);
pub const STATUS_EMERALD: Color32 = Color32::from_rgb(0x10, 0xB9, 0x81);
pub const STATUS_AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const STATUS_CRIMSON: Color32 = Color32::from_rgb(0xF4, 0x3F, 0x5E);

/// Apply the flagship Matte Carbon Obsidian & Signal Orange `egui` visual theme.
pub fn apply_theme(ctx: &Context) {
    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(TEXT_BONE);
    visuals.panel_fill = BG_VOID;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_ELEVATED;
    visuals.faint_bg_color = BG_CARD;
    visuals.code_bg_color = BG_ELEVATED;
    visuals.window_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.hyperlink_color = ACCENT_ORANGE;
    visuals.warn_fg_color = STATUS_AMBER;
    visuals.error_fg_color = STATUS_CRIMSON;
    visuals.selection.bg_fill = ACCENT_ORANGE;
    visuals.selection.stroke = Stroke::new(1.0, TEXT_BONE);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_BONE);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_BONE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x1C, 0x20, 0x2A);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x1C, 0x20, 0x2A);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_BONE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = ACCENT_ORANGE;
    visuals.widgets.active.weak_bg_fill = ACCENT_ORANGE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_ORANGE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_BONE);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.window_margin = Margin::same(16);
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(20.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(13.5, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.0, egui::FontFamily::Monospace),
    );
    ctx.set_style(style);
}

/// Standard matte-obsidian card container with `1px` border and `10px` corner radius.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
}

/// Highlighted card frame with a custom accent border (e.g. Amber approvals, Crimson panic).
pub fn accent_card_frame(fill: Color32, border: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

/// Render a compact uppercase status pill.
pub fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 32);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 95);
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(label).color(color).size(11.0).strong());
        });
}

/// Generate a crisp 64×64 RGBA embedded geometric `W` icon (zero external image files).
pub fn build_wire_icon() -> IconData {
    let size = 64_u32;
    let mut rgba = vec![0_u8; (size * size * 4) as usize];
    let s = size as f32;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Outer rounded square (radius 13)
            let inside_outer = rounded_rect_sdf(fx, fy, s * 0.5, s * 0.5, s * 0.5, s * 0.5, 13.0);
            if inside_outer > 0.0 {
                continue;
            }

            // Inner obsidian bevel frame
            let inside_inner =
                rounded_rect_sdf(fx, fy, s * 0.5, s * 0.5, s * 0.5 - 3.5, s * 0.5 - 3.5, 10.0);
            let mut color = if inside_inner <= 0.0 {
                BG_CARD
            } else {
                BORDER_STRONG
            };

            // Geometric "W" made from 4 thick rounded segments
            let stroke = 3.2_f32;
            let w_segs = [
                (14.0, 21.0, 21.5, 45.0),
                (21.5, 45.0, 32.0, 29.0),
                (32.0, 29.0, 42.5, 45.0),
                (42.5, 45.0, 50.0, 21.0),
            ];
            for (x1, y1, x2, y2) in w_segs {
                if seg_dist(fx, fy, x1, y1, x2, y2) <= stroke {
                    color = TEXT_BONE;
                }
            }

            // Signal Orange spark dot centered above the W vertex
            let dx = fx - 32.0;
            let dy = fy - 14.5;
            if dx * dx + dy * dy <= 3.6 * 3.6 {
                color = ACCENT_ORANGE;
            }

            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = color.r();
            rgba[idx + 1] = color.g();
            rgba[idx + 2] = color.b();
            rgba[idx + 3] = 255;
        }
    }

    IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let mx = qx.max(0.0);
    let my = qy.max(0.0);
    (mx * mx + my * my).sqrt() + qx.max(qy).min(0.0) - r
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let h = if denom > 0.0 {
        ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}
