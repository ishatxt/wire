//! Monochrome Obsidian Glass, Nothing OS Dot-Matrix & Blush Pearl theme tokens for `wire-gui`.

use egui::{
    pos2, vec2, Color32, Context, CornerRadius, FontId, IconData, Margin, Rect, Stroke, TextStyle,
    Vec2, Visuals,
};

// Monochrome Obsidian Noir Glass + Blush Pearl palette
pub const BG_VOID: Color32 = Color32::from_rgb(0x05, 0x05, 0x06);
pub const BG_OBSIDIAN: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x0D);
pub const BG_CARD: Color32 = Color32::from_rgb(0x10, 0x10, 0x13);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(0x18, 0x18, 0x1D);
pub const BG_HOVER: Color32 = Color32::from_rgb(0x21, 0x21, 0x28);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(23, 23, 26, 255);
pub const BORDER_SPECULAR: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);
pub const BORDER_STRONG: Color32 = Color32::from_rgba_premultiplied(48, 48, 48, 48);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF7);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8E, 0x8E, 0x98);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x52, 0x52, 0x5B);

// Stark monochrome primary action pill + subtle Blush Pearl ambient accent
pub const ACCENT_WHITE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const ACCENT_INK: Color32 = Color32::from_rgb(0x05, 0x05, 0x06);
pub const ACCENT_PEARL: Color32 = Color32::from_rgb(0xF2, 0xB5, 0xD4);
pub const ACCENT_PEARL_GLOW: Color32 = Color32::from_rgba_premultiplied(35, 24, 30, 38);
pub const ACCENT_PEARL_BORDER: Color32 = Color32::from_rgba_premultiplied(91, 68, 80, 96);

// Muted semantic telemetry colors
pub const STATUS_EMERALD: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
pub const STATUS_AMBER: Color32 = Color32::from_rgb(0xF5, 0xD0, 0xA9);
pub const STATUS_ROSE: Color32 = Color32::from_rgb(0xFB, 0x71, 0x85);

/// Apply the Monochrome Obsidian Glass × Blush Pearl `egui` visual theme.
pub fn apply_theme(ctx: &Context) {
    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_VOID;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_OBSIDIAN;
    visuals.faint_bg_color = BG_CARD;
    visuals.code_bg_color = BG_OBSIDIAN;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SPECULAR);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.hyperlink_color = ACCENT_PEARL;
    visuals.warn_fg_color = STATUS_AMBER;
    visuals.error_fg_color = STATUS_ROSE;
    visuals.selection.bg_fill = ACCENT_PEARL_GLOW;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_PEARL);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SPECULAR);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SPECULAR);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, ACCENT_WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);

    visuals.widgets.active.bg_fill = ACCENT_WHITE;
    visuals.widgets.active.weak_bg_fill = ACCENT_WHITE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_WHITE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, ACCENT_INK);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = vec2(10.0, 10.0);
    style.spacing.button_padding = vec2(14.0, 8.0);
    style.spacing.window_margin = Margin::same(18);
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(22.0, egui::FontFamily::Proportional),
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

/// Frosted obsidian card container with crisp `1px` specular border and `14px` radius.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SPECULAR))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(18))
}

/// Subtle tinted highlight card frame for alerts, onboarding highlights, or key reveals.
pub fn accent_card_frame(fill: Color32, border: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(16))
}

/// Stark white monochrome pill button with deep obsidian ink.
pub fn primary_button(label: &str, min_size: Vec2) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(label)
            .color(ACCENT_INK)
            .size(12.5)
            .strong(),
    )
    .fill(ACCENT_WHITE)
    .stroke(Stroke::new(1.0_f32, ACCENT_WHITE))
    .corner_radius(CornerRadius::same(99))
    .min_size(min_size)
}

/// Render a compact uppercase status pill.
pub fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 26);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 82);
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(99))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(label).color(color).size(10.5).strong());
        });
}

/// Paint the unified geometric `wire` mark (parallel `W` conduit + 3×3 dot-matrix cluster).
pub fn draw_brand_mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), BG_OBSIDIAN);
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(1.0_f32, BORDER_SPECULAR),
        egui::StrokeKind::Inside,
    );

    let s = size / 64.0;
    let p = |x: f32, y: f32| pos2(rect.min.x + x * s, rect.min.y + y * s);
    let w_stroke = Stroke::new((3.4 * s).max(1.4), TEXT_PRIMARY);
    painter.line_segment([p(13.0, 22.0), p(21.0, 44.0)], w_stroke);
    painter.line_segment([p(21.0, 44.0), p(30.0, 28.0)], w_stroke);
    painter.line_segment([p(30.0, 28.0), p(39.0, 44.0)], w_stroke);
    painter.line_segment([p(39.0, 44.0), p(46.0, 26.0)], w_stroke);

    // 3×3 Nothing OS dot-matrix cluster upper-right; center-top dot is Blush Pearl.
    let dot_r = (2.1 * s).max(1.0);
    for row in 0..3 {
        for col in 0..3 {
            let cx = 42.0 + col as f32 * 5.6;
            let cy = 11.0 + row as f32 * 5.6;
            let color = if row == 0 && col == 1 {
                ACCENT_PEARL
            } else if (row + col) % 2 == 0 {
                Color32::from_rgba_unmultiplied(245, 245, 247, 175)
            } else {
                Color32::from_rgba_unmultiplied(245, 245, 247, 65)
            };
            painter.circle_filled(p(cx, cy), dot_r, color);
        }
    }
}

/// Draw a Nothing OS hardware-inspired telemetry card with a custom `egui::Painter`
/// 5×7 dot-matrix display and segmented horizontal level meter.
pub fn draw_dot_matrix_card(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    unit: &str,
    ratio: f32,
    pearl_highlight: bool,
) {
    let accent = if pearl_highlight {
        ACCENT_PEARL
    } else {
        TEXT_PRIMARY
    };
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(label)
                    .color(TEXT_DIM)
                    .size(10.5)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(unit)
                        .color(TEXT_MUTED)
                        .size(11.0)
                        .monospace(),
                );
            });
        });

        ui.add_space(6.0);
        let desired = vec2(ui.available_width().max(110.0), 34.0);
        let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
        let painter = ui.painter();

        // Render compact 5×7 dot-matrix glyphs
        let pitch = 3.6_f32;
        let dot_r = 1.25_f32;
        let glyph_w = 5.0 * pitch + 4.0;
        let mut cursor_x = rect.min.x;
        let start_y = rect.min.y + 3.0;
        let dim_dot = Color32::from_rgba_unmultiplied(255, 255, 255, 18);

        for ch in value.chars().take(8) {
            let rows = glyph_5x7(ch);
            for (ry, bits) in rows.iter().enumerate() {
                for cx in 0..5 {
                    let on = (bits >> (4 - cx)) & 1 == 1;
                    let pt = pos2(
                        cursor_x + cx as f32 * pitch + dot_r,
                        start_y + ry as f32 * pitch + dot_r,
                    );
                    painter.circle_filled(pt, dot_r, if on { accent } else { dim_dot });
                }
            }
            cursor_x += if ch == '.' || ch == ':' {
                pitch * 3.0 + 2.0
            } else {
                glyph_w
            };
        }

        ui.add_space(6.0);
        let (bar_rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width().max(80.0), 10.0),
            egui::Sense::hover(),
        );
        let bar_painter = ui.painter();
        let cols = 18_usize;
        let step_x = bar_rect.width() / cols as f32;
        let clamped = ratio.clamp(0.0, 1.0);
        let lit = (clamped * cols as f32).round() as usize;
        for i in 0..cols {
            let cx = bar_rect.min.x + i as f32 * step_x + step_x * 0.5;
            let active = i < lit;
            let color = if active {
                if pearl_highlight && i + 2 >= lit {
                    ACCENT_PEARL
                } else {
                    TEXT_PRIMARY
                }
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 22)
            };
            bar_painter.circle_filled(pos2(cx, bar_rect.center().y), 2.1, color);
        }
    });
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        'k' | 'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'm' | 'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        _ => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    }
}

/// Draw a sleek subtle hairline divider rect.
pub fn hairline_rect(rect: Rect) -> Rect {
    Rect::from_min_size(rect.min, vec2(rect.width(), 1.0))
}

/// Generate a crisp 64×64 RGBA embedded geometric `W` + 3×3 dot-matrix icon (zero external assets).
pub fn build_wire_icon() -> IconData {
    let size = 64_u32;
    let mut rgba = vec![0_u8; (size * size * 4) as usize];
    let s = size as f32;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            let inside_outer = rounded_rect_sdf(fx, fy, s * 0.5, s * 0.5, s * 0.5, s * 0.5, 14.0);
            if inside_outer > 0.0 {
                continue;
            }

            let inside_inner =
                rounded_rect_sdf(fx, fy, s * 0.5, s * 0.5, s * 0.5 - 2.0, s * 0.5 - 2.0, 12.0);
            let mut color = if inside_inner <= 0.0 {
                BG_OBSIDIAN
            } else {
                Color32::from_rgb(0x2F, 0x2F, 0x36)
            };

            // Geometric parallel monochrome conduit "W"
            let stroke = 2.9_f32;
            let w_segs = [
                (12.0, 22.0, 20.5, 45.0),
                (20.5, 45.0, 30.0, 28.5),
                (30.0, 28.5, 39.5, 45.0),
                (39.5, 45.0, 46.5, 25.0),
            ];
            for (x1, y1, x2, y2) in w_segs {
                if seg_dist(fx, fy, x1, y1, x2, y2) <= stroke {
                    color = TEXT_PRIMARY;
                }
            }

            // 3×3 Nothing OS dot-matrix cluster upper-right; top-center dot is Blush Pearl
            for row in 0..3 {
                for col in 0..3 {
                    let cx = 42.0 + col as f32 * 5.6;
                    let cy = 11.5 + row as f32 * 5.6;
                    let dx = fx - cx;
                    let dy = fy - cy;
                    if dx * dx + dy * dy <= 2.1 * 2.1 {
                        color = if row == 0 && col == 1 {
                            ACCENT_PEARL
                        } else if (row + col) % 2 == 0 {
                            TEXT_PRIMARY
                        } else {
                            Color32::from_rgb(0x63, 0x63, 0x6E)
                        };
                    }
                }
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
