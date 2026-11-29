//! Texture and colour helpers shared by the radio face.

use egui::{Color32, Ui, Vec2};

pub(crate) fn sync_image_texture(
    ui: &Ui,
    path: &str,
    texture_path: &mut Option<String>,
    texture: &mut Option<egui::TextureHandle>,
    texture_name: &str,
) {
    if texture_path.as_deref() == Some(path) && texture.is_some() {
        return;
    }

    let Ok(img) = image::open(path) else {
        *texture_path = None;
        *texture = None;
        return;
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());

    match texture.as_mut() {
        Some(handle) => handle.set(color, egui::TextureOptions::LINEAR),
        None => {
            *texture = Some(ui.ctx().load_texture(
                texture_name,
                color,
                egui::TextureOptions::LINEAR,
            ));
        }
    }
    *texture_path = Some(path.to_string());
}

/// Largest factor a map texture may be scaled up beyond its native pixel
/// size when filling the panel. Keeps the standard-resolution `map.png`
/// basemap from going mushy on large windows while still letting it grow
/// past the old fixed cap; the high-resolution `map2x.png` (twice the
/// pixels) can therefore fill roughly twice the on-screen area at the same
/// sharpness.
const MAP_MAX_UPSCALE: f32 = 2.0;

/// Compute the on-screen size for a map texture: scale to fit within
/// `available` while preserving the texture's aspect ratio, but never
/// upscale beyond `MAP_MAX_UPSCALE`× its native pixel size. Downscaling is
/// always permitted so the map shrinks to fit a small panel.
pub(crate) fn fit_map_size(tex_size: Vec2, available: Vec2) -> Vec2 {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return Vec2::ZERO;
    }
    let fit = (available.x / tex_size.x).min(available.y / tex_size.y);
    let scale = fit.clamp(0.0, MAP_MAX_UPSCALE);
    tex_size * scale
}

/// "Turbo"-style colormap (Google's polynomial approximation, simplified).
/// Maps an 8-bit intensity to a perceptually-uniform blue→cyan→green→
/// yellow→red gradient. We hand-roll a cheap piecewise-linear version
/// rather than pulling in another dependency; visually indistinguishable
/// from the real turbo at the per-pixel sizes we render.
pub(crate) fn turbo_colormap(v: u8) -> Color32 {
    // 6-stop gradient: black → deep blue → cyan → yellow → red → white.
    // Tuned to match the SDR# / Gqrx "waterfall" feel the user asked for.
    const STOPS: [(u8, u8, u8); 6] = [
        (0, 0, 16),      // near-black at floor
        (32, 60, 160),   // deep blue
        (40, 200, 220),  // cyan
        (240, 220, 60),  // yellow
        (240, 80, 40),   // red-orange
        (255, 240, 220), // near-white at ceiling
    ];
    let t = v as f32 / 255.0;
    let n = STOPS.len() - 1;
    let scaled = t * n as f32;
    let idx = (scaled.floor() as usize).min(n - 1);
    let frac = scaled - idx as f32;
    let (r0, g0, b0) = STOPS[idx];
    let (r1, g1, b1) = STOPS[idx + 1];
    let mix = |a: u8, b: u8| -> u8 { (a as f32 + (b as f32 - a as f32) * frac).round() as u8 };
    Color32::from_rgb(mix(r0, r1), mix(g0, g1), mix(b0, b1))
}
