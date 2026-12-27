//! Pure-Rust 64×64 RGBA rasterizer for the exact monochrome geometric `wire` logo
//! from `crates/wire-daemon/assets/dashboard.html`.

use tao::window::Icon;

pub const ICON_SIZE: u32 = 64;

/// Exact 14-vertex mitered polygon outline for:
/// `<path d="M12 10V40L20 48L32 36L44 48L52 40V28" stroke-width="8" stroke-miterlimit="8"/>`
/// inside `viewBox="0 0 64 64"`.
const W_POLYGON: [(f32, f32); 14] = [
    // Outer contour (left to right)
    (8.0_f32, 10.0_f32),
    (8.0_f32, 41.656_85_f32),
    (20.0_f32, 53.656_85_f32),
    (32.0_f32, 41.656_85_f32),
    (44.0_f32, 53.656_85_f32),
    (56.0_f32, 41.656_85_f32),
    (56.0_f32, 28.0_f32),
    // Inner contour (right to left)
    (48.0_f32, 28.0_f32),
    (48.0_f32, 38.343_15_f32),
    (44.0_f32, 42.343_15_f32),
    (32.0_f32, 30.343_15_f32),
    (20.0_f32, 42.343_15_f32),
    (16.0_f32, 38.343_15_f32),
    (16.0_f32, 10.0_f32),
];

/// Blush Pearl accent dot (`<circle cx="52" cy="15.5" r="5.5" fill="#F2B5D4"/>`).
const DOT_CX: f32 = 52.0_f32;
const DOT_CY: f32 = 15.5_f32;
const DOT_R: f32 = 5.5_f32;

const BG_RGB: [u8; 3] = [0x05, 0x05, 0x06];
const INK_RGB: [u8; 3] = [0xFF, 0xFF, 0xFF];
const PEARL_RGB: [u8; 3] = [0xF2, 0xB5, 0xD4];
const BORDER_RGB: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// Render the `wire` emblem as a 64×64 RGBA buffer with 4×4 supersampled anti-aliasing.
pub fn build_wire_icon_rgba() -> Vec<u8> {
    let size = ICON_SIZE as usize;
    let mut rgba = vec![0u8; size * size * 4];
    let samples = 4usize;
    let inv_samples = 1.0_f32 / (samples as f32);
    let inv_total = 1.0_f32 / ((samples * samples) as f32);

    for py in 0..size {
        for px in 0..size {
            let mut r_acc = 0.0_f32;
            let mut g_acc = 0.0_f32;
            let mut b_acc = 0.0_f32;
            let mut a_acc = 0.0_f32;

            for sy in 0..samples {
                let y = py as f32 + (sy as f32 + 0.5_f32) * inv_samples;
                for sx in 0..samples {
                    let x = px as f32 + (sx as f32 + 0.5_f32) * inv_samples;
                    let sdf =
                        rounded_rect_sdf(x - 32.0_f32, y - 32.0_f32, 31.0_f32, 31.0_f32, 14.0_f32);
                    if sdf > 0.0_f32 {
                        continue;
                    }

                    let mut r = BG_RGB[0] as f32;
                    let mut g = BG_RGB[1] as f32;
                    let mut b = BG_RGB[2] as f32;

                    // Subtle 1px obsidian glass rim.
                    if sdf > -1.0_f32 {
                        let rim_a = 0.12_f32;
                        r = r * (1.0_f32 - rim_a) + BORDER_RGB[0] as f32 * rim_a;
                        g = g * (1.0_f32 - rim_a) + BORDER_RGB[1] as f32 * rim_a;
                        b = b * (1.0_f32 - rim_a) + BORDER_RGB[2] as f32 * rim_a;
                    }

                    if point_in_polygon(x, y, &W_POLYGON) {
                        r = INK_RGB[0] as f32;
                        g = INK_RGB[1] as f32;
                        b = INK_RGB[2] as f32;
                    } else {
                        let dx = x - DOT_CX;
                        let dy = y - DOT_CY;
                        if dx * dx + dy * dy <= DOT_R * DOT_R {
                            r = PEARL_RGB[0] as f32;
                            g = PEARL_RGB[1] as f32;
                            b = PEARL_RGB[2] as f32;
                        }
                    }

                    r_acc += r;
                    g_acc += g;
                    b_acc += b;
                    a_acc += 255.0_f32;
                }
            }

            let idx = (py * size + px) * 4;
            if a_acc > 0.0_f32 {
                let sample_count = a_acc / 255.0_f32;
                rgba[idx] = (r_acc / sample_count).round().clamp(0.0_f32, 255.0_f32) as u8;
                rgba[idx + 1] = (g_acc / sample_count).round().clamp(0.0_f32, 255.0_f32) as u8;
                rgba[idx + 2] = (b_acc / sample_count).round().clamp(0.0_f32, 255.0_f32) as u8;
                rgba[idx + 3] = (a_acc * inv_total).round().clamp(0.0_f32, 255.0_f32) as u8;
            }
        }
    }

    rgba
}

/// Construct a native `tao::window::Icon` from the embedded `wire` emblem.
pub fn build_tao_icon() -> Option<Icon> {
    Icon::from_rgba(build_wire_icon_rgba(), ICON_SIZE, ICON_SIZE).ok()
}

pub const TRAY_ICON_SIZE: u32 = 32;

/// Status badge dot rendered in the bottom-right corner of the system tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayBadge {
    /// Engine online & idle — Mint Green (`#34D399`).
    Online,
    /// Pending guarded approval awaiting user action — Champagne Amber (`#F5D0A9`).
    PendingApproval,
    /// Panic Lock engaged — Coral Rose (`#FB7185`).
    PanicLocked,
}

impl TrayBadge {
    pub fn rgb(self) -> [u8; 3] {
        match self {
            TrayBadge::Online => [0x34, 0xD3, 0x99],
            TrayBadge::PendingApproval => [0xF5, 0xD0, 0xA9],
            TrayBadge::PanicLocked => [0xFB, 0x71, 0x85],
        }
    }
}

/// Render a crisp 32×32 RGBA system tray icon from the `wire` emblem with a corner status dot.
pub fn build_tray_icon_rgba(badge: TrayBadge) -> Vec<u8> {
    let size = TRAY_ICON_SIZE as usize;
    let mut rgba = vec![0u8; size * size * 4];
    let scale = 64.0_f32 / (size as f32);
    let badge_rgb = badge.rgb();
    let badge_cx = 50.5_f32;
    let badge_cy = 50.5_f32;
    let badge_ring_r = 12.5_f32;
    let badge_r = 9.0_f32;
    let samples = 4usize;
    let inv_samples = 1.0_f32 / (samples as f32);
    let inv_total = 1.0_f32 / ((samples * samples) as f32);

    for py in 0..size {
        for px in 0..size {
            let mut r_acc = 0.0_f32;
            let mut g_acc = 0.0_f32;
            let mut b_acc = 0.0_f32;
            let mut a_acc = 0.0_f32;

            for sy in 0..samples {
                let y = (py as f32 + (sy as f32 + 0.5_f32) * inv_samples) * scale;
                for sx in 0..samples {
                    let x = (px as f32 + (sx as f32 + 0.5_f32) * inv_samples) * scale;

                    let bdx = x - badge_cx;
                    let bdy = y - badge_cy;
                    let bd2 = bdx * bdx + bdy * bdy;

                    // Crisp corner status indicator dot with dark halo ring for contrast on any taskbar.
                    if bd2 <= badge_r * badge_r {
                        r_acc += badge_rgb[0] as f32;
                        g_acc += badge_rgb[1] as f32;
                        b_acc += badge_rgb[2] as f32;
                        a_acc += 255.0_f32;
                        continue;
                    }
                    if bd2 <= badge_ring_r * badge_ring_r {
                        r_acc += BG_RGB[0] as f32;
                        g_acc += BG_RGB[1] as f32;
                        b_acc += BG_RGB[2] as f32;
                        a_acc += 255.0_f32;
                        continue;
                    }

                    let sdf =
                        rounded_rect_sdf(x - 32.0_f32, y - 32.0_f32, 31.0_f32, 31.0_f32, 14.0_f32);
                    if sdf > 0.0_f32 {
                        continue;
                    }

                    let mut r = BG_RGB[0] as f32;
                    let mut g = BG_RGB[1] as f32;
                    let mut b = BG_RGB[2] as f32;

                    if sdf > -1.5_f32 {
                        let rim_a = 0.16_f32;
                        r = r * (1.0_f32 - rim_a) + BORDER_RGB[0] as f32 * rim_a;
                        g = g * (1.0_f32 - rim_a) + BORDER_RGB[1] as f32 * rim_a;
                        b = b * (1.0_f32 - rim_a) + BORDER_RGB[2] as f32 * rim_a;
                    }

                    if point_in_polygon(x, y, &W_POLYGON) {
                        r = INK_RGB[0] as f32;
                        g = INK_RGB[1] as f32;
                        b = INK_RGB[2] as f32;
                    } else {
                        let dx = x - DOT_CX;
                        let dy = y - DOT_CY;
                        if dx * dx + dy * dy <= DOT_R * DOT_R {
                            r = PEARL_RGB[0] as f32;
                            g = PEARL_RGB[1] as f32;
                            b = PEARL_RGB[2] as f32;
                        }
                    }

                    r_acc += r;
                    g_acc += g;
                    b_acc += b;
                    a_acc += 255.0_f32;
                }
            }

            let idx = (py * size + px) * 4;
            if a_acc > 0.0_f32 {
                let sample_count = a_acc / 255.0_f32;
                rgba[idx] = (r_acc / sample_count).round().clamp(0.0_f32, 255.0_f32) as u8;
                rgba[idx + 1] = (g_acc / sample_count).round().clamp(0.0_f32, 255.0_f32) as u8;
                rgba[idx + 2] = (b_acc / sample_count).round().clamp(0.0_f32, 255.0_f32) as u8;
                rgba[idx + 3] = (a_acc * inv_total).round().clamp(0.0_f32, 255.0_f32) as u8;
            }
        }
    }

    rgba
}

/// Construct a native `tray_icon::Icon` for the given runtime status badge.
pub fn build_tray_icon(badge: TrayBadge) -> Option<tray_icon::Icon> {
    tray_icon::Icon::from_rgba(build_tray_icon_rgba(badge), TRAY_ICON_SIZE, TRAY_ICON_SIZE).ok()
}

fn rounded_rect_sdf(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    let outside = (qx.max(0.0_f32) * qx.max(0.0_f32) + qy.max(0.0_f32) * qy.max(0.0_f32)).sqrt();
    let inside = qx.max(qy).min(0.0_f32);
    outside + inside - r
}

fn point_in_polygon(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let Some(&(mut xj, mut yj)) = poly.last() else {
        return false;
    };
    for &(xi, yi) in poly {
        let intersects = ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi);
        if intersects {
            inside = !inside;
        }
        xj = xi;
        yj = yi;
    }
    inside
}
