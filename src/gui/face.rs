//! The Cathedral radio face: a jukebox-style cabinet that is the whole UI.
//!
//! Everything is painted in a fixed 680 x 1000 design space and scaled to
//! fit the window, so the cabinet keeps its proportions at any size. The
//! view only reads `AppState` and emits `UiCommand`s, the same one-way flow
//! the rest of the app expects.

use std::time::{Duration, Instant};

use egui::epaint::{Mesh, Vertex};
use egui::{
    pos2, vec2, Align2, Color32, ColorImage, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense,
    Shape, Stroke, StrokeKind, TextureOptions, Ui, Vec2,
};

use crate::config::{AnalogFallbackMode, GainMode, Preset};
use crate::dsp::{FFT_SIZE, WATERFALL_ROWS};
use crate::gui::commands::UiCommand;
use crate::gui::images::{fit_map_size, sync_image_texture, turbo_colormap};
use crate::gui::state::{AppState, NowPlayingImageMode};

const DESIGN_W: f32 = 680.0;
const DESIGN_H: f32 = 1000.0;
/// Dial hub, in design units.
const HUB: (f32, f32) = (340.0, 330.0);
const BAND_LO: f32 = 87.9;
const BAND_HI: f32 = 107.9;
/// Quiet time after the last Tune click / wheel notch before retuning.
const TUNE_DEBOUNCE: Duration = Duration::from_millis(350);
/// How long to wait for HD sync before calling a station analog-only.
const HD_WAIT: Duration = Duration::from_secs(8);
/// Seek: channels to look ahead in the live spectrum per hop.
const SEEK_LOOKAHEAD: u32 = 3;
/// Seek: carrier must stand this far above the noise floor.
const SEEK_THRESHOLD_DB: f32 = 20.0;

const SERIF: &str = "cathedral_serif";
const SERIF_ITALIC: &str = "cathedral_serif_italic";
/// Script face for the nameplate (Yellowtail).
const SCRIPT: &str = "cathedral_script";
/// Name on the nameplate.
const NAMEPLATE: &str = "Cathedral";

// Palette (matches the approved mockup).
const BLACK: Color32 = Color32::from_rgb(11, 11, 11);
const WALL: Color32 = Color32::from_rgb(24, 24, 26);
const CHROME_DARK: Color32 = Color32::from_rgb(0x88, 0x87, 0x80);
const CHROME: Color32 = Color32::from_rgb(0xD3, 0xD1, 0xC7);
const CHROME_HI: Color32 = Color32::from_rgb(0xF1, 0xEF, 0xE8);
const GREY_900: Color32 = Color32::from_rgb(0x2C, 0x2C, 0x2A);
const GREY_800: Color32 = Color32::from_rgb(0x44, 0x44, 0x41);
const GREY_600: Color32 = Color32::from_rgb(0x5F, 0x5E, 0x5A);
const GREY_400: Color32 = Color32::from_rgb(0xB4, 0xB2, 0xA9);
const IVORY: Color32 = Color32::from_rgb(0xFA, 0xEE, 0xDA);
const AMBER: Color32 = Color32::from_rgb(0xEF, 0x9F, 0x27);
const AMBER_LIGHT: Color32 = Color32::from_rgb(0xFA, 0xC7, 0x75);
const AMBER_DARK: Color32 = Color32::from_rgb(0x85, 0x4F, 0x0B);
const RED: Color32 = Color32::from_rgb(0xE2, 0x4B, 0x4A);
const NEEDLE: Color32 = Color32::from_rgb(0xD8, 0x5A, 0x30);
const NEEDLE_EDGE: Color32 = Color32::from_rgb(0x99, 0x3C, 0x1D);
const GREEN: Color32 = Color32::from_rgb(0x97, 0xC4, 0x59);
/// Unlit lamp labels on the wood panel: a muted cream that reads on
/// walnut where the plain panel's dark grey would disappear.
const WOOD_LABEL: Color32 = Color32::from_rgb(0xC9, 0xBC, 0xA4);

/// Walnut veneer for the control panel: Poly Haven "American Walnut
/// Veneer" (CC0), tinted with the varnish shine and edge shading baked in.
const WALNUT_PANEL_JPG: &[u8] = include_bytes!("../../res/wood/walnut-panel.jpg");
/// Walnut cabinet front: vertical grain with a darkened, rounded rim,
/// covering the cabinet arch's bounding box (design 50,40 580x950).
const WALNUT_CABINET_JPG: &[u8] = include_bytes!("../../res/wood/walnut-cabinet.jpg");

/// Register the bundled faces used for the dial print and nameplate.
/// Each named family falls back to the normal proportional chain for
/// glyphs the bundled font lacks.
pub fn register_fonts(fonts: &mut egui::FontDefinitions) {
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let faces: [(&str, &'static [u8]); 3] = [
        (SERIF, include_bytes!("../../res/fonts/Gelasio-Regular.ttf")),
        (
            SERIF_ITALIC,
            include_bytes!("../../res/fonts/Gelasio-Italic.ttf"),
        ),
        (
            SCRIPT,
            include_bytes!("../../res/fonts/Yellowtail-Regular.ttf"),
        ),
    ];
    for (family, bytes) in faces {
        fonts.font_data.insert(
            family.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
        let mut chain = vec![family.to_owned()];
        chain.extend(fallback.iter().cloned());
        fonts
            .families
            .insert(FontFamily::Name(family.into()), chain);
    }
}

#[derive(Debug, Clone, Copy)]
enum PendingTune {
    Freq(f32),
    Preset(usize),
}

#[derive(Debug, Clone, Copy)]
struct Seek {
    dir: f32,
    hops: u32,
    /// Spectrum generation at which the current position became valid.
    armed_gen: Option<u64>,
    /// When the last hop was issued (watchdog for a stalled source).
    last_hop: Instant,
}

/// View-local state that lives on `App` between frames.
#[derive(Default)]
pub struct FaceState {
    drag_freq: Option<f32>,
    pending: Option<(PendingTune, Instant)>,
    seek: Option<Seek>,
    menu_open: bool,
    map_tab: u8,
    scroll_accum: f32,
    /// Wheel travel over the volume knob not yet turned into a step.
    vol_scroll_accum: f32,
    knob_dragging: bool,
    /// Magic eye: smoothed carrier dB above noise (None = radio off).
    eye_db: Option<f32>,
    eye_at: Option<Instant>,
    /// Pointer angle (degrees) during a tune-knob drag.
    tune_drag_angle: Option<f32>,
    /// Drag rotation not yet turned into a channel step.
    tune_drag_accum: f32,
    /// Wheel travel over the tune knob not yet turned into a step.
    tune_scroll_accum: f32,
    /// Gain panel (right-click on the tune knob) is open.
    gain_open: bool,
    /// Why the last seek ended, shown briefly in the status line.
    seek_note: Option<(String, Instant)>,
    /// When the radio last settled on a frequency (retune finished).
    settled_at: Option<Instant>,
    was_busy: bool,
    /// Preset key whose lamp is lit (matches the tuned station) and
    /// when it lit, for the warm-up animation.
    lit_preset: Option<(usize, Instant)>,
    /// Walnut panel texture, decoded on first use.
    wood_tex: Option<egui::TextureHandle>,
    /// Walnut cabinet texture, decoded on first use.
    cabinet_tex: Option<egui::TextureHandle>,
}

impl FaceState {
    fn queue(&mut self, t: PendingTune) {
        self.pending = Some((t, Instant::now()));
        self.seek = None;
    }
}

/// Coordinate mapper from design units to screen points.
#[derive(Clone, Copy)]
struct Xf {
    origin: Pos2,
    s: f32,
}

impl Xf {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.s
    }
    fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.p(x, y), vec2(w, h) * self.s)
    }
    fn len(&self, v: f32) -> f32 {
        v * self.s
    }
    fn cr(&self, v: f32) -> CornerRadius {
        CornerRadius::same((v * self.s).round().clamp(0.0, 255.0) as u8)
    }
    fn stroke(&self, w: f32, c: Color32) -> Stroke {
        Stroke::new((w * self.s).max(0.5), c)
    }
    fn font(&self, size: f32) -> FontId {
        FontId::proportional((size * self.s).max(6.0))
    }
    fn mono(&self, size: f32) -> FontId {
        FontId::monospace((size * self.s).max(6.0))
    }
    fn named(&self, name: &str, size: f32) -> FontId {
        FontId::new((size * self.s).max(6.0), FontFamily::Name(name.into()))
    }
    /// Design-space point from a screen point.
    fn inv(&self, p: Pos2) -> (f32, f32) {
        let d = (p - self.origin) / self.s;
        (d.x, d.y)
    }
}

fn freq_angle(mhz: f32) -> f32 {
    std::f32::consts::PI * (1.0 - (mhz - 88.0) / 20.0)
}

fn on_arc(r: f32, a: f32) -> (f32, f32) {
    (HUB.0 + r * a.cos(), HUB.1 - r * a.sin())
}

fn snap(mhz: f32) -> f32 {
    let n = ((mhz - BAND_LO) / 0.2).round();
    let f = BAND_LO + n * 0.2;
    (f.clamp(BAND_LO, BAND_HI) * 10.0).round() / 10.0
}

fn step(mhz: f32, delta: f32) -> f32 {
    let mut f = snap(mhz + delta);
    if mhz + delta > BAND_HI + 0.05 {
        f = BAND_LO;
    } else if mhz + delta < BAND_LO - 0.05 {
        f = BAND_HI;
    }
    f
}

/// Polyline approximating an arc (angles in radians, design units).
fn arc_pts(xf: &Xf, r: f32, a0: f32, a1: f32, n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            let (x, y) = on_arc(r, a);
            xf.p(x, y)
        })
        .collect()
}

/// Arch-topped slab: a semicircle of radius `r` around the hub on top of a
/// rectangle reaching down to `bottom`. Convex, so it fills with one call.
fn arch(xf: &Xf, r: f32, bottom: f32) -> Vec<Pos2> {
    let mut pts = arc_pts(xf, r, std::f32::consts::PI, 0.0, 96);
    pts.push(xf.p(HUB.0 + r, bottom));
    pts.push(xf.p(HUB.0 - r, bottom));
    pts
}

/// Clip segment a-b to a convex polygon (Cyrus-Beck). Polygon winding
/// does not matter; the centroid decides which side is inside.
fn clip_to_convex(poly: &[Pos2], a: Pos2, b: Pos2) -> Option<(Pos2, Pos2)> {
    let n = poly.len();
    let c = poly.iter().fold(Vec2::ZERO, |acc, p| acc + p.to_vec2()) / n as f32;
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for i in 0..n {
        let p0 = poly[i];
        let p1 = poly[(i + 1) % n];
        let e = p1 - p0;
        let mut nrm = vec2(-e.y, e.x);
        if nrm.dot(c.to_pos2() - p0) < 0.0 {
            nrm = -nrm;
        }
        let num = nrm.dot(a - p0);
        let den = nrm.dot(d);
        if den.abs() < 1e-6 {
            if num < 0.0 {
                return None;
            }
            continue;
        }
        let t = -num / den;
        if den > 0.0 {
            t0 = t0.max(t);
        } else {
            t1 = t1.min(t);
        }
        if t0 > t1 {
            return None;
        }
    }
    Some((a + d * t0, a + d * t1))
}

/// Strongest bin within ±40 kHz of `offset_hz`, plus the spectrum's median
/// (used as the noise floor). `None` when the offset is outside the span.
fn carrier_db(state: &AppState, offset_hz: f64) -> Option<(f32, f32)> {
    let snap = &state.spectrum_snapshot;
    let fs = snap.sample_rate_sps as f64;
    let spec = &snap.spectrum_db;
    if fs < 1.0 || spec.len() != FFT_SIZE {
        return None;
    }
    let to_bin = |hz: f64| ((hz + fs / 2.0) / fs * FFT_SIZE as f64).round() as i64;
    let lo = to_bin(offset_hz - 40_000.0);
    let hi = to_bin(offset_hz + 40_000.0);
    // Stay away from the anti-alias roll-off at the span edges.
    let margin = (FFT_SIZE / 20) as i64;
    if lo < margin || hi >= FFT_SIZE as i64 - margin {
        return None;
    }
    let peak = spec[lo as usize..=hi as usize]
        .iter()
        .cloned()
        .fold(f32::NEG_INFINITY, f32::max);
    let mut sorted = spec.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some((peak, sorted[sorted.len() / 2]))
}

fn call_sign(state: &AppState) -> String {
    state
        .station_info
        .call_sign
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| state.call_sign.clone())
}

/// Render the whole Cathedral face into `ui`.
pub fn show(
    ui: &mut Ui,
    state: &mut AppState,
    presets: &[Preset],
    rs: &mut FaceState,
    retune_busy: bool,
    gain_table: &[i32],
    commands: &mut Vec<UiCommand>,
) {
    if let Some(tap) = state.spectrum_tap.clone() {
        tap.snapshot_into(&mut state.spectrum_snapshot);
    }

    // Track the moment a retune finishes so "listening for HD" has a clock.
    if rs.was_busy && !retune_busy {
        rs.settled_at = Some(Instant::now());
    }
    if rs.settled_at.is_none() && state.is_streaming {
        rs.settled_at = Some(Instant::now());
    }
    rs.was_busy = retune_busy;

    // Flush a debounced tune once the user has paused and no retune runs.
    if let Some((t, at)) = rs.pending {
        let delay = match t {
            PendingTune::Freq(_) => TUNE_DEBOUNCE,
            PendingTune::Preset(_) => Duration::ZERO,
        };
        if !retune_busy && at.elapsed() >= delay {
            commands.push(match t {
                PendingTune::Freq(f) => UiCommand::TuneMhz(f),
                PendingTune::Preset(slot) => UiCommand::RecallPreset(slot),
            });
            rs.pending = None;
            rs.settled_at = None;
        }
    }

    run_seek(state, rs, retune_busy, commands);

    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let s = (full.width() / DESIGN_W).min(full.height() / DESIGN_H);
    let origin = full.center() - vec2(DESIGN_W, DESIGN_H) * s * 0.5;
    let xf = Xf { origin, s };
    let painter = ui.painter_at(full);
    painter.rect_filled(full, CornerRadius::ZERO, WALL);

    let shown_freq = rs
        .drag_freq
        .or(match rs.pending {
            Some((PendingTune::Freq(f), _)) => Some(f),
            Some((PendingTune::Preset(slot), _)) => {
                presets.get(slot).map(|p| snap(p.frequency_mhz))
            }
            None => None,
        })
        .unwrap_or(state.frequency_mhz);

    // Powered: playing, or on the way up. While off, the last station's
    // signal state is stale, so nothing reads as lit.
    let powered = state.is_streaming || retune_busy;
    let available = if powered {
        state.available_programs()
    } else {
        [false; 8]
    };
    let synced = available[0];
    // Analog Only keeps the speakers on FM even while HD locks, so the
    // face treats the station as analog (no HD lamps, spectrum stays up).
    let analog_only = state.analog_fallback_mode == AnalogFallbackMode::AnalogOnly;
    let hd = synced && !analog_only;
    // What the speakers are actually playing: analog FM when it's forced,
    // or when Automatic has fallen back because there's no HD lock.
    let on_fm = powered
        && (analog_only
            || (state.is_streaming
                && !synced
                && state.analog_fallback_mode == AnalogFallbackMode::Automatic));
    let tuning_activity =
        rs.drag_freq.is_some() || rs.pending.is_some() || rs.seek.is_some() || retune_busy;
    let carrier = powered
        && carrier_db(state, 0.0)
            .map(|(p, floor)| p - floor > SEEK_THRESHOLD_DB)
            .unwrap_or(false);

    draw_cabinet(ui, &painter, &xf, state, rs);
    update_eye(ui, state, rs);
    draw_dial(ui, &painter, &xf, state, rs, shown_freq, hd, on_fm, carrier);
    draw_nameplate(ui, &painter, &xf, rs, commands);

    // Lower control panel (design y offset +65 relative to the mockup group).
    draw_panel_bg(ui, &painter, &xf, state, rs);
    painter.rect_stroke(
        xf.r(95.0, 425.0, 490.0, 265.0),
        xf.cr(10.0),
        xf.stroke(4.0, CHROME),
        StrokeKind::Middle,
    );
    draw_power(ui, &painter, &xf, state, retune_busy, commands);
    draw_hd_lamps(
        ui,
        &painter,
        &xf,
        state,
        available,
        analog_only,
        on_fm,
        commands,
    );
    draw_presets(ui, &painter, &xf, state, presets, rs, retune_busy, commands);
    draw_tune_knob(ui, &painter, &xf, state, rs, shown_freq);
    draw_seek_knob(ui, &painter, &xf, state, rs);
    draw_knob(ui, &painter, &xf, state, rs, commands);

    let locked_view = hd && !tuning_activity;
    if locked_view {
        draw_now_playing(ui, &painter, &xf, state);
        draw_maps(ui, &painter, &xf, state, rs);
    } else {
        let status = status_line(state, rs, retune_busy, hd, carrier, shown_freq);
        draw_spectrum(ui, &painter, &xf, state, &status);
    }

    draw_menu(ui, &xf, rs, commands);
    draw_gain_panel(ui, &xf, state, rs, gain_table, commands);

    if state.is_streaming || tuning_activity {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

/// Control panel background: walnut veneer when the setting is on,
/// else the plain dark panel. Falls back to the plain panel if the
/// image can't be decoded.
fn draw_panel_bg(ui: &Ui, painter: &egui::Painter, xf: &Xf, state: &AppState, rs: &mut FaceState) {
    let rect = xf.r(95.0, 425.0, 490.0, 265.0);
    if state.wood_panel {
        if rs.wood_tex.is_none() {
            rs.wood_tex = load_jpg_texture(ui, WALNUT_PANEL_JPG, "cathedral_walnut_panel");
        }
        if let Some(tex) = &rs.wood_tex {
            painter.add(
                egui::epaint::RectShape::filled(rect, xf.cr(10.0), Color32::WHITE).with_texture(
                    tex.id(),
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                ),
            );
            return;
        }
    }
    painter.rect_filled(rect, xf.cr(10.0), GREY_900);
}

/// Decode an embedded JPEG into a texture. None if it can't be decoded.
fn load_jpg_texture(ui: &Ui, bytes: &[u8], name: &str) -> Option<egui::TextureHandle> {
    image::load_from_memory(bytes).ok().map(|img| {
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        ui.ctx().load_texture(
            name,
            egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
            egui::TextureOptions::LINEAR,
        )
    })
}

fn status_line(
    state: &AppState,
    rs: &FaceState,
    busy: bool,
    synced: bool,
    carrier: bool,
    shown: f32,
) -> String {
    if let Some((note, at)) = &rs.seek_note {
        if at.elapsed() < Duration::from_secs(4) && rs.seek.is_none() {
            return note.clone();
        }
    }
    if let Some(seek) = rs.seek {
        return format!(
            "Seeking {}  {:.1}",
            if seek.dir > 0.0 { "up" } else { "down" },
            state.frequency_mhz
        );
    }
    if rs.drag_freq.is_some() || rs.pending.is_some() {
        return format!("Tuning {shown:.1}");
    }
    if busy {
        return format!("Retuning to {:.1}", state.frequency_mhz);
    }
    if !state.is_streaming {
        return "Radio off. Press the power button.".to_string();
    }
    let rds = state
        .show_rds_on_spectrum
        .then(|| state.station_info.rds_ticker_text())
        .flatten()
        .map(|t| format!("FM \u{00B7} {t}"));
    if state.analog_fallback_mode == AnalogFallbackMode::AnalogOnly {
        return if carrier {
            rds.unwrap_or_else(|| "Analog FM (HD off)".to_string())
        } else {
            "Analog FM (HD off) \u{00B7} no station here".to_string()
        };
    }
    if synced {
        return "HD locked".to_string();
    }
    let waited = rs.settled_at.map(|t| t.elapsed()).unwrap_or_default();
    match (carrier, waited < HD_WAIT) {
        (true, true) => "Listening for HD".to_string(),
        (true, false) => rds.unwrap_or_else(|| "Analog only".to_string()),
        (false, true) => "Listening".to_string(),
        (false, false) => "No station here".to_string(),
    }
}

/// Seek: after each hop, look ahead in the live spectrum for the next
/// channel with a carrier well above the floor; if none, hop further.
fn run_seek(state: &AppState, rs: &mut FaceState, busy: bool, commands: &mut Vec<UiCommand>) {
    let Some(mut seek) = rs.seek else { return };
    if !state.is_streaming && !busy {
        rs.seek = None;
        rs.seek_note = Some(("Seek stopped: radio is off".to_string(), Instant::now()));
        return;
    }
    if seek.last_hop.elapsed() > SEEK_STALL {
        rs.seek = None;
        rs.seek_note = Some((
            "Seek stopped: no signal from the radio".to_string(),
            Instant::now(),
        ));
        return;
    }
    if busy || rs.pending.is_some() {
        return;
    }
    let snap = &state.spectrum_snapshot;
    let center_mhz = (snap.center_freq_hz / 1_000_000.0) as f32;
    if (center_mhz - state.frequency_mhz).abs() > 0.02 {
        return; // spectrum not yet from the new position
    }
    let generation = snap.generation;
    let Some(armed) = seek.armed_gen else {
        seek.armed_gen = Some(generation);
        rs.seek = Some(seek);
        return;
    };
    if generation < armed + 10 {
        return; // let a few fresh FFT rows arrive
    }
    for k in 1..=SEEK_LOOKAHEAD {
        let off_mhz = seek.dir * 0.2 * k as f32;
        let target = state.frequency_mhz + off_mhz;
        if !(BAND_LO - 0.05..=BAND_HI + 0.05).contains(&target) {
            break;
        }
        let offset_hz = (target as f64 * 1e6) - snap.center_freq_hz;
        if let Some((peak, floor)) = carrier_db(state, offset_hz) {
            if peak - floor > SEEK_THRESHOLD_DB {
                commands.push(UiCommand::TuneMhz(snap_f(target)));
                rs.seek = None;
                rs.settled_at = None;
                return;
            }
        }
    }
    seek.hops += 1;
    if seek.hops > SEEK_MAX_HOPS {
        rs.seek = None;
        rs.seek_note = Some(("Seek: no stations found".to_string(), Instant::now()));
        return;
    }
    seek.last_hop = Instant::now();
    let next = step(state.frequency_mhz, seek.dir * 0.2 * SEEK_LOOKAHEAD as f32);
    seek.armed_gen = None;
    rs.seek = Some(seek);
    commands.push(UiCommand::TuneMhz(next));
}

fn snap_f(f: f32) -> f32 {
    snap(f)
}

fn draw_cabinet(ui: &Ui, painter: &egui::Painter, xf: &Xf, state: &AppState, rs: &mut FaceState) {
    let outer = arch(xf, 290.0, 990.0);
    if state.wood_cabinet && rs.cabinet_tex.is_none() {
        rs.cabinet_tex = load_jpg_texture(ui, WALNUT_CABINET_JPG, "cathedral_walnut_cabinet");
    }
    match (&rs.cabinet_tex, state.wood_cabinet) {
        (Some(tex), true) => {
            // Texture spans the arch's bounding box; fan from the centroid
            // (the arch is convex).
            let bounds = xf.r(50.0, 40.0, 580.0, 950.0);
            let uv = |p: Pos2| {
                pos2(
                    (p.x - bounds.left()) / bounds.width(),
                    (p.y - bounds.top()) / bounds.height(),
                )
            };
            let n = outer.len();
            let c = (outer.iter().fold(Vec2::ZERO, |acc, p| acc + p.to_vec2()) / n as f32).to_pos2();
            let mut mesh = Mesh::with_texture(tex.id());
            mesh.vertices.push(Vertex {
                pos: c,
                uv: uv(c),
                color: Color32::WHITE,
            });
            for p in &outer {
                mesh.vertices.push(Vertex {
                    pos: *p,
                    uv: uv(*p),
                    color: Color32::WHITE,
                });
            }
            for i in 0..n as u32 {
                mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n as u32);
            }
            painter.add(Shape::mesh(mesh));
            let mut rim = outer.clone();
            rim.push(rim[0]);
            painter.add(Shape::line(rim, xf.stroke(1.5, Color32::from_rgb(0x1E, 0x12, 0x0A))));
            // All-wood front like a vintage cathedral set: no speaker
            // cloth, just the chrome trim line where the cloth would end.
            let mut trim = arch(xf, 265.0, 975.0);
            trim.push(trim[0]);
            painter.add(Shape::line(trim, xf.stroke(2.0, CHROME_DARK)));
            return;
        }
        _ => {
            painter.add(Shape::convex_polygon(outer, BLACK, xf.stroke(1.5, GREY_600)));
        }
    }
    let inner = arch(xf, 265.0, 975.0);
    painter.add(Shape::convex_polygon(inner.clone(), GREY_800, Stroke::NONE));

    // Speaker-cloth weave: two diagonal passes plus a faint horizontal
    // thread, each line clipped to the arch.
    let bounds = Rect::from_points(&inner);
    let spacing = xf.len(5.0).max(2.5);
    let weave = Stroke::new(xf.len(1.0).max(0.6), GREY_900);
    let thread = Stroke::new(
        xf.len(0.4).max(0.4),
        Color32::from_rgba_unmultiplied(0x5F, 0x5E, 0x5A, 140),
    );
    let span = bounds.width() + bounds.height();
    let mut k = 0.0;
    while k <= span {
        for (a, b) in [
            (
                pos2(bounds.left() + k, bounds.top()),
                pos2(bounds.left() + k - span, bounds.top() + span),
            ),
            (
                pos2(bounds.right() - k, bounds.top()),
                pos2(bounds.right() - k + span, bounds.top() + span),
            ),
        ] {
            if let Some((p, q)) = clip_to_convex(&inner, a, b) {
                painter.line_segment([p, q], weave);
            }
        }
        k += spacing;
    }
    let mut y = bounds.top() + spacing * 0.5;
    while y < bounds.bottom() {
        if let Some((p, q)) = clip_to_convex(
            &inner,
            pos2(bounds.left() - 1.0, y),
            pos2(bounds.right() + 1.0, y),
        ) {
            painter.line_segment([p, q], thread);
        }
        y += spacing;
    }
    let mut outline = inner;
    outline.push(outline[0]);
    painter.add(Shape::line(outline, xf.stroke(2.0, CHROME_DARK)));
}

#[allow(clippy::too_many_arguments)]
fn draw_dial(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    rs: &mut FaceState,
    freq: f32,
    synced: bool,
    on_fm: bool,
    carrier: bool,
) {
    let pi = std::f32::consts::PI;
    // Bezel rings and ivory face.
    for (r, bottom, color) in [
        (252.0, 352.0, CHROME_DARK),
        (246.0, 348.0, CHROME),
        (238.0, 344.0, IVORY),
    ] {
        painter.add(Shape::convex_polygon(
            arch(xf, r, bottom),
            color,
            Stroke::NONE,
        ));
    }
    // Warm backlight band and inner shadow.
    painter.add(Shape::line(
        arc_pts(xf, 216.0, pi, 0.0, 96),
        xf.stroke(40.0, Color32::from_rgba_unmultiplied(0xFA, 0xC7, 0x75, 90)),
    ));
    painter.add(Shape::line(
        arc_pts(xf, 234.0, pi, 0.0, 96),
        xf.stroke(6.0, Color32::from_rgba_unmultiplied(0x85, 0x4F, 0x0B, 64)),
    ));
    // Printed scale.
    painter.add(Shape::line(
        arc_pts(xf, 212.0, pi, 0.0, 96),
        xf.stroke(1.5, GREY_900),
    ));
    for i in 0..=100 {
        let f = 88.0 + i as f32 * 0.2;
        let major = i % 5 == 0;
        let len = if major {
            if (f.round() as i32) % 2 == 0 {
                16.0
            } else {
                11.0
            }
        } else {
            6.0
        };
        let a = freq_angle(f);
        let (x1, y1) = on_arc(212.0, a);
        let (x2, y2) = on_arc(212.0 - len, a);
        painter.line_segment(
            [xf.p(x1, y1), xf.p(x2, y2)],
            xf.stroke(if major { 1.6 } else { 0.8 }, GREY_900),
        );
    }
    for m in (88..=108).step_by(2) {
        let (x, y) = on_arc(180.0, freq_angle(m as f32));
        painter.text(
            xf.p(x, y),
            Align2::CENTER_CENTER,
            m.to_string(),
            xf.named(SERIF, 15.0),
            GREY_900,
        );
    }
    painter.add(Shape::line(
        arc_pts(xf, 160.0, pi, 0.0, 64),
        xf.stroke(0.8, GREY_600),
    ));
    painter.text(
        xf.p(340.0, 247.0),
        Align2::CENTER_CENTER,
        "MHz",
        xf.named(SERIF, 11.0),
        GREY_600,
    );

    // Readout window.
    let win = xf.r(282.0, 256.0, 116.0, 54.0);
    painter.rect_filled(win, xf.cr(6.0), GREY_900);
    painter.rect_stroke(
        win,
        xf.cr(6.0),
        xf.stroke(2.0, CHROME_DARK),
        StrokeKind::Middle,
    );
    painter.text(
        xf.p(340.0, 277.0),
        Align2::CENTER_CENTER,
        format!("{freq:.1}"),
        xf.mono(22.0),
        AMBER_LIGHT,
    );
    let cs = call_sign(state);
    let sub = if synced {
        format!("HD{}", state.active_idx() + 1)
    } else if rs.drag_freq.is_some() || rs.pending.is_some() || rs.seek.is_some() {
        "tuning".to_string()
    } else if !state.is_streaming {
        "off".to_string()
    } else if carrier {
        "analog".to_string()
    } else {
        String::new()
    };
    // On a settled analog station with "Show RDS data" on, the line is
    // just the RDS station name, changing as the station sends it.
    let rds_name = (state.show_rds_on_spectrum && sub == "analog")
        .then(|| state.station_info.rds_program_service.clone())
        .flatten();
    let line = match rds_name {
        Some(ps) => ps,
        None => match (cs.is_empty(), sub.is_empty()) {
            (false, false) => format!("{cs} \u{00B7} {sub}"),
            (false, true) => cs,
            (true, _) => sub,
        },
    };
    let galley = painter.layout_no_wrap(line, xf.font(11.0), CHROME);
    let room = xf.len(104.0);
    let y = xf.p(340.0, 299.0).y - galley.size().y / 2.0;
    if galley.size().x <= room {
        let x = xf.p(340.0, 299.0).x - galley.size().x / 2.0;
        painter.galley(egui::pos2(x, y), galley, CHROME);
    } else {
        // Marquee inside the readout window for text wider than it.
        let left = xf.p(288.0, 299.0).x;
        let clip = Rect::from_min_size(egui::pos2(left, y), vec2(room, galley.size().y));
        let cp = painter.with_clip_rect(clip.intersect(painter.clip_rect()));
        let span = galley.size().x + xf.len(30.0);
        let t = ui.input(|i| i.time) as f32;
        let x = left - ((t * xf.len(25.0)) % span);
        cp.galley(egui::pos2(x, y), galley.clone(), CHROME);
        cp.galley(egui::pos2(x + span, y), galley, CHROME);
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }

    // Pilot lamps.
    let lamp = |x: f32, lit: bool, color: Color32, label: &str| {
        painter.circle(
            xf.p(x, 292.0),
            xf.len(6.0),
            if lit { color } else { GREY_400 },
            xf.stroke(1.0, GREY_600),
        );
        painter.text(
            xf.p(x, 310.0),
            Align2::CENTER_CENTER,
            label,
            xf.named(SERIF, 11.0),
            GREY_800,
        );
    };
    // HD pilot lamp; reads FM whenever analog is what's playing.
    if on_fm {
        lamp(228.0, true, AMBER_LIGHT, "FM");
    } else if state.analog_fallback_mode == AnalogFallbackMode::AnalogOnly {
        // Radio off in Analog Only: still labelled FM, just dark.
        lamp(228.0, false, AMBER_LIGHT, "FM");
    } else {
        lamp(228.0, synced, AMBER, "HD");
    }
    lamp(
        452.0,
        state.is_streaming && (synced || carrier),
        RED,
        "Stereo",
    );

    let eye_tip = draw_magic_eye(painter, xf, state, rs, synced);

    // Needle with drop shadow, then the hub.
    let a = freq_angle(freq);
    let (c, s) = (a.cos(), a.sin());
    let pt = |r: f32, w: f32, d: f32| {
        let x = HUB.0 + r * c - w * s + d;
        let y = HUB.1 - r * s - w * c + d;
        xf.p(x, y)
    };
    for (d, fill, edge) in [
        (
            3.0,
            Color32::from_rgba_unmultiplied(0x2C, 0x2C, 0x2A, 56),
            Stroke::NONE,
        ),
        (0.0, NEEDLE, xf.stroke(0.8, NEEDLE_EDGE)),
    ] {
        let tip = vec![pt(222.0, 0.0, d), pt(0.0, 3.0, d), pt(0.0, -3.0, d)];
        let tail = vec![
            pt(0.0, 3.0, d),
            pt(-24.0, 4.5, d),
            pt(-24.0, -4.5, d),
            pt(0.0, -3.0, d),
        ];
        painter.add(Shape::convex_polygon(tip, fill, edge));
        painter.add(Shape::convex_polygon(tail, fill, edge));
    }
    painter.circle_filled(xf.p(HUB.0, HUB.1), xf.len(16.0), CHROME_DARK);
    for i in 0..24 {
        let t = i as f32 * pi / 12.0;
        painter.line_segment(
            [
                xf.p(HUB.0 + 12.0 * t.cos(), HUB.1 + 12.0 * t.sin()),
                xf.p(HUB.0 + 16.0 * t.cos(), HUB.1 + 16.0 * t.sin()),
            ],
            xf.stroke(1.0, GREY_600),
        );
    }
    painter.circle(
        xf.p(HUB.0, HUB.1),
        xf.len(10.0),
        CHROME,
        xf.stroke(1.0, GREY_600),
    );
    painter.line_segment(
        [xf.p(334.0, 327.0), xf.p(346.0, 333.0)],
        xf.stroke(1.5, GREY_600),
    );

    // Interaction: click or drag anywhere on the face; wheel steps 0.2 MHz.
    let face = Rect::from_min_max(xf.p(102.0, 92.0), xf.p(578.0, 344.0));
    let resp = ui
        .interact(
            face,
            ui.id().with("cathedral_dial"),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::Crosshair);
    // The dial's drag area sits over the magic eye and takes the hover,
    // so the eye's reading is shown through the dial's response.
    let over_eye = resp
        .hover_pos()
        .map(|p| p.distance(xf.p(EYE.0, EYE.1)) <= xf.len(30.0))
        .unwrap_or(false);
    let resp = if over_eye && !resp.dragged() {
        resp.on_hover_text_at_pointer(eye_tip)
    } else {
        resp
    };
    let pointer_freq = |p: Pos2| {
        let (x, y) = xf.inv(p);
        let mut ang = (HUB.1 - y).atan2(x - HUB.0);
        if ang < 0.0 {
            ang = if x < HUB.0 { pi } else { 0.0 };
        }
        snap(88.0 + 20.0 * (1.0 - ang / pi))
    };
    if resp.dragged() || resp.drag_started() {
        if let Some(p) = resp.interact_pointer_pos() {
            rs.drag_freq = Some(pointer_freq(p));
            rs.seek = None;
        }
    }
    if resp.drag_stopped() || resp.clicked() {
        let target = resp
            .interact_pointer_pos()
            .map(pointer_freq)
            .or(rs.drag_freq);
        rs.drag_freq = None;
        if let Some(f) = target {
            rs.pending = Some((PendingTune::Freq(f), Instant::now() - TUNE_DEBOUNCE));
            rs.seek = None;
        }
    }
    if resp.hovered() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        rs.scroll_accum += dy;
        let notch = 40.0;
        while rs.scroll_accum.abs() >= notch {
            let dir = rs.scroll_accum.signum();
            rs.scroll_accum -= dir * notch;
            let base = match rs.pending {
                Some((PendingTune::Freq(f), _)) => f,
                _ => state.frequency_mhz,
            };
            rs.queue(PendingTune::Freq(step(base, 0.2 * dir)));
        }
    }
}

/// Jukebox-style nameplate: black oval (cabinet color) in a chrome ring with a gold
/// pinstripe, red script outlined in gold, and a tapered gold swash.
/// Clicking it opens the menu.
fn draw_nameplate(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    rs: &mut FaceState,
    _commands: &mut [UiCommand],
) {
    let (cx, cy) = (340.0, 387.0);
    let plate = xf.r(cx - 150.0, cy - 32.0, 300.0, 64.0);
    let resp = ui
        .interact(plate, ui.id().with("cathedral_plate"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Menu");
    if resp.clicked() {
        rs.menu_open = !rs.menu_open;
    }
    let lit = rs.menu_open || resp.hovered();

    // Script name, shrunk to fit the badge width.
    let font = |size: f32| FontId::new(size, FontFamily::Name(SCRIPT.into()));
    let mut size = xf.len(52.0).max(8.0);
    let max_w = xf.len(250.0);
    let mut galley = painter.layout_no_wrap(NAMEPLATE.to_owned(), font(size), CHROME);
    if galley.size().x > max_w {
        size *= max_w / galley.size().x;
        galley = painter.layout_no_wrap(NAMEPLATE.to_owned(), font(size), CHROME);
    }
    let pos = xf.p(cx, cy - 6.0) - galley.size() / 2.0;
    let rect = egui::Rect::from_min_size(pos, galley.size());

    // Swash under the name, tapering to points at both ends.
    let (p0, p1, p2) = ((226.0, 404.0), (330.0, 416.0), (458.0, 394.0));
    let n = 48;
    let swash: Vec<(Pos2, f32)> = (0..=n)
        .map(|k| {
            let t = k as f32 / n as f32;
            let u = 1.0 - t;
            let x = u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0;
            let y = u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1;
            let w = 2.4 * (std::f32::consts::PI * t).sin().powf(0.7);
            (xf.p(x, y), xf.len(w))
        })
        .collect();
    let draw_swash = |offset: Vec2, color: Color32| {
        for pair in swash.windows(2) {
            let (a, wa) = pair[0];
            let (b, wb) = pair[1];
            painter.line_segment(
                [a + offset, b + offset],
                Stroke::new((wa + wb).max(0.3), color),
            );
            painter.circle_filled(b + offset, wb, color);
        }
    };

    // Raised chrome: soft drop shadow, dark edge, then a banded
    // "sky / horizon / ground" chrome gradient clipped into the letters.
    let shadow = Color32::from_rgba_unmultiplied(0, 0, 0, 170);
    let edge = Color32::from_rgb(0x3A, 0x39, 0x36);
    let drop = vec2(xf.len(1.6), xf.len(2.4));
    draw_swash(drop, shadow);
    painter.galley_with_override_text_color(pos + drop, galley.clone(), shadow);
    let o = xf.len(1.0).max(0.7);
    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
        painter.galley_with_override_text_color(pos + vec2(dx * o, dy * o), galley.clone(), edge);
    }
    draw_swash(Vec2::ZERO, if lit { CHROME_HI } else { CHROME });

    let stops: [(f32, Color32); 6] = [
        (0.00, Color32::from_rgb(0xFB, 0xFA, 0xF6)),
        (0.40, Color32::from_rgb(0xD6, 0xD4, 0xCC)),
        (0.52, Color32::from_rgb(0x6A, 0x69, 0x64)),
        (0.60, Color32::from_rgb(0x8E, 0x8C, 0x85)),
        (0.85, Color32::from_rgb(0xE4, 0xE2, 0xDA)),
        (1.00, Color32::from_rgb(0xB8, 0xB6, 0xAE)),
    ];
    let chrome_at = |t: f32| {
        let i = stops
            .iter()
            .rposition(|(s, _)| *s <= t)
            .unwrap_or(0)
            .min(stops.len() - 2);
        let (s0, c0) = stops[i];
        let (s1, c1) = stops[i + 1];
        let c = c0.lerp_to_gamma(c1, ((t - s0) / (s1 - s0)).clamp(0.0, 1.0));
        if lit {
            c.lerp_to_gamma(Color32::WHITE, 0.25)
        } else {
            c
        }
    };
    // The script's ink sits roughly in the middle 60% of the line box.
    let (ink_top, ink_bot) = (
        rect.top() + rect.height() * 0.18,
        rect.top() + rect.height() * 0.82,
    );
    let band = 1.0_f32.max(xf.len(1.0));
    let mut y = rect.top();
    while y < rect.bottom() {
        let t = ((y + band * 0.5 - ink_top) / (ink_bot - ink_top)).clamp(0.0, 1.0);
        let clip = egui::Rect::from_x_y_ranges(
            (rect.left() - size * 0.3)..=(rect.right() + size * 0.3),
            y..=(y + band).min(rect.bottom()),
        );
        painter
            .with_clip_rect(clip.intersect(painter.clip_rect()))
            .galley_with_override_text_color(pos, galley.clone(), chrome_at(t));
        y += band;
    }
}

fn draw_menu(ui: &mut Ui, xf: &Xf, rs: &mut FaceState, commands: &mut Vec<UiCommand>) {
    if !rs.menu_open {
        return;
    }
    let ctx = ui.ctx().clone();
    let pos = xf.p(220.0, 420.0);
    let area = egui::Area::new(egui::Id::new("cathedral_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(&ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(xf.len(240.0).max(200.0));
                let mut item = |ui: &mut Ui, label: &str, cmd: Option<UiCommand>| {
                    let b = ui.add(
                        egui::Button::new(egui::RichText::new(label).size(15.0))
                            .frame(false)
                            .min_size(vec2(ui.available_width(), 28.0)),
                    );
                    if b.clicked() {
                        if let Some(c) = cmd {
                            commands.push(c);
                        }
                        rs.menu_open = false;
                    }
                };
                item(
                    ui,
                    "\u{2699}  Settings\u{2026}",
                    Some(UiCommand::ShowSdrSettings),
                );
                ui.separator();
                item(
                    ui,
                    "\u{2139}  About Cathedral\u{2026}",
                    Some(UiCommand::ShowAbout),
                );
            });
        });
    // Close when clicking anywhere outside the menu (the plate toggles itself).
    let plate = xf.r(196.0, 358.0, 288.0, 58.0);
    let clicked_outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .map(|p| !area.response.rect.contains(p) && !plate.contains(p))
                .unwrap_or(false)
    });
    if clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        rs.menu_open = false;
    }
}

fn draw_power(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    busy: bool,
    commands: &mut Vec<UiCommand>,
) {
    let on = state.is_streaming || busy;
    let c = xf.p(128.0, SRC_ROW_Y);
    let rect = Rect::from_center_size(c, Vec2::splat(xf.len(30.0)));
    let resp = ui
        .interact(rect, ui.id().with("cathedral_power"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if on {
            "Turn the radio off"
        } else {
            "Turn the radio on"
        });
    painter.circle(c, xf.len(13.0), CHROME, xf.stroke(2.0, CHROME_DARK));
    let ring = if on { GREEN } else { GREY_600 };
    // Power glyph: a ring open at the top plus a vertical bar.
    let top = -std::f32::consts::FRAC_PI_2;
    let pts: Vec<Pos2> = (0..=28)
        .map(|i| {
            let a = top + 0.6 + (std::f32::consts::TAU - 1.2) * i as f32 / 28.0;
            c + vec2(a.cos(), a.sin()) * xf.len(6.5)
        })
        .collect();
    painter.add(Shape::line(pts, xf.stroke(2.0, ring)));
    painter.line_segment(
        [c - vec2(0.0, xf.len(8.5)), c - vec2(0.0, xf.len(2.0))],
        xf.stroke(2.0, ring),
    );
    if resp.clicked() {
        commands.push(if on {
            UiCommand::Stop
        } else {
            UiCommand::Start
        });
    }
}

/// Source selector row: FM, HD1..HD4. Works like radio buttons.
/// FM switches to analog-only; a lit HD lamp turns HD back on (if needed)
/// and moves the speakers to that subchannel.
#[allow(clippy::too_many_arguments)]
fn draw_hd_lamps(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    available: [bool; 8],
    analog_only: bool,
    on_fm: bool,
    commands: &mut Vec<UiCommand>,
) {
    let active = state.active_idx();
    let lamp = |slot: usize,
                x: f32,
                label: &str,
                lit: bool,
                current: bool,
                clickable: bool,
                hover: &str| {
        let fill = if current {
            AMBER
        } else if lit {
            AMBER_DARK
        } else {
            GREY_800
        };
        painter.circle(
            xf.p(x, SRC_ROW_Y),
            xf.len(11.0),
            fill,
            xf.stroke(2.0, CHROME_DARK),
        );
        let text = if current {
            AMBER_LIGHT
        } else if lit {
            CHROME
        } else if state.wood_panel {
            WOOD_LABEL
        } else {
            GREY_600
        };
        painter.text(
            xf.p(x + 16.0, SRC_ROW_Y),
            Align2::LEFT_CENTER,
            label,
            xf.font(13.0),
            text,
        );
        let rect = Rect::from_min_max(
            xf.p(x - 12.0, SRC_ROW_Y - 13.0),
            xf.p(x + 52.0, SRC_ROW_Y + 13.0),
        );
        let resp = ui.interact(rect, ui.id().with(("cathedral_src", slot)), Sense::click());
        clickable && {
            let resp = resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(hover);
            resp.clicked()
        }
    };

    // In a fallback (no HD lock) FM is lit but still clickable, to stay on
    // FM even if HD locks later.
    let fm_hover = if analog_only {
        ""
    } else if on_fm {
        "No HD signal, playing analog FM. Click to stay on FM."
    } else {
        "Listen to analog FM only (HD off)"
    };
    if lamp(99, 180.0, "FM", state.is_streaming, on_fm, !analog_only, fm_hover) {
        commands.push(UiCommand::SetAnalogFallbackMode(
            AnalogFallbackMode::AnalogOnly,
        ));
    }
    for (i, &lit) in available.iter().enumerate().take(4) {
        let x = 255.0 + 75.0 * i as f32;
        let current = lit && !analog_only && i == active;
        let label = format!("HD{}", i + 1);
        if lamp(
            i,
            x,
            &label,
            lit,
            current,
            lit && !current,
            "Listen to this HD channel",
        ) {
            if i != active {
                commands.push(UiCommand::SelectProgram(i as u32));
            }
            if analog_only {
                commands.push(UiCommand::SetAnalogFallbackMode(
                    AnalogFallbackMode::Automatic,
                ));
            }
        }
    }
}

/// Magic eye: carrier strength (dB above the noise floor) at which the
/// shadow wedge starts to close, and at which it is nearly shut.
const EYE_OPEN_DB: f32 = 10.0;
const EYE_SHUT_DB: f32 = 42.0;
/// Magic eye centre in design units (where the "F M" print used to be).
const EYE: (f32, f32) = (340.0, 208.0);

/// Update the eye's smoothed carrier reading. A real eye follows the
/// set's AGC with a short lag; an exponential follow (about 300 ms)
/// keeps it from flickering with every spectrum frame.
fn update_eye(ui: &Ui, state: &AppState, rs: &mut FaceState) {
    let now = Instant::now();
    let dt = rs
        .eye_at
        .map(|t| now.duration_since(t).as_secs_f32())
        .unwrap_or(0.0)
        .min(0.5);
    rs.eye_at = Some(now);
    if !state.is_streaming {
        rs.eye_db = None;
        return;
    }
    let target = carrier_db(state, 0.0)
        .map(|(peak, floor)| (peak - floor).max(0.0))
        .unwrap_or(0.0);
    rs.eye_db = Some(match rs.eye_db {
        Some(prev) => prev + (target - prev) * (1.0 - (-dt / 0.3).exp()),
        None => target,
    });
    ui.ctx().request_repaint_after(Duration::from_millis(33));
}

/// Round tuning eye of the 6E5 / EM34 kind set into the dial. Green
/// fluorescent fan with a dark shadow wedge at the top that narrows as
/// the carrier gets stronger; the glass goes dark when the radio is off.
fn draw_magic_eye(
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    rs: &FaceState,
    synced: bool,
) -> String {
    let c = xf.p(EYE.0, EYE.1);
    painter.circle_filled(c, xf.len(30.0), CHROME_DARK);
    painter.circle_filled(c, xf.len(27.0), CHROME);
    let glass_r = xf.len(24.0);

    match rs.eye_db {
        None => {
            painter.circle_filled(c, glass_r, Color32::from_rgb(0x1F, 0x24, 0x21));
        }
        Some(db) => {
            painter.circle_filled(c, glass_r, Color32::from_rgb(0x0B, 0x1A, 0x12));
            let s = ((db - EYE_OPEN_DB) / (EYE_SHUT_DB - EYE_OPEN_DB)).clamp(0.0, 1.0);
            // Half-angle of the shadow wedge: 48 degrees wide open,
            // 4 degrees when shut, centred straight up.
            let half = (4.0 + 44.0 * (1.0 - s)).to_radians();
            let up = -std::f32::consts::FRAC_PI_2;
            let (a0, a1) = (up + half, up + std::f32::consts::TAU - half);
            let r = xf.len(22.0);
            let n = 64;
            let mut fan = Vec::with_capacity(n + 2);
            fan.push(c);
            for i in 0..=n {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                fan.push(c + vec2(a.cos(), a.sin()) * r);
            }
            // Triangle fan from the centre (the shape is not convex).
            let phosphor = Color32::from_rgb(0x5D, 0xCA, 0xA5);
            let mut mesh = Mesh::default();
            for p in &fan {
                mesh.vertices.push(Vertex {
                    pos: *p,
                    uv: egui::epaint::WHITE_UV,
                    color: phosphor,
                });
            }
            for i in 1..fan.len() as u32 - 1 {
                mesh.indices.extend_from_slice(&[0, i, i + 1]);
            }
            painter.add(Shape::mesh(mesh));
        }
    }
    painter.circle_filled(c, xf.len(8.0), Color32::from_rgb(0x0B, 0x0B, 0x0B));

    match rs.eye_db {
        None => "Radio off".to_string(),
        Some(db) if synced => format!(
            "Signal {:.0} dB above noise \u{00B7} MER {:.1} (HD)",
            db,
            state.mer.max(0.0)
        ),
        Some(db) => format!("Signal {db:.0} dB above noise \u{00B7} no HD"),
    }
}

/// Straight-alpha blend between two opaque colors.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Index of the preset that matches the tuned station: same frequency and
/// subchannel if possible, otherwise the first one on that frequency.
fn tuned_preset(state: &AppState, presets: &[Preset]) -> Option<usize> {
    let on_freq = |p: &Preset| {
        p.frequency_mhz > 1.0 && (snap(p.frequency_mhz) - state.frequency_mhz).abs() < 0.05
    };
    let analog = state.analog_fallback_mode == AnalogFallbackMode::AnalogOnly;
    let six = presets.iter().take(6).enumerate();
    six.clone()
        .find(|(_, p)| {
            on_freq(p) && p.analog == analog && (analog || p.program == state.selected_program)
        })
        .or_else(|| six.clone().find(|(_, p)| on_freq(p)))
        .map(|(i, _)| i)
}

/// Bakelite push-button presets set in chrome bezels. The key for the
/// tuned station sinks in and warms up like a small incandescent bulb.
#[allow(clippy::too_many_arguments)]
fn draw_presets(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    presets: &[Preset],
    rs: &mut FaceState,
    busy: bool,
    commands: &mut Vec<UiCommand>,
) {
    let active = if state.is_streaming || busy {
        tuned_preset(state, presets)
    } else {
        None
    };
    if rs.lit_preset.map(|(i, _)| i) != active {
        rs.lit_preset = active.map(|i| (i, Instant::now()));
    }
    // Ease-out over ~450 ms: a filament coming up to brightness.
    let glow = rs
        .lit_preset
        .map(|(_, t)| {
            let k = (t.elapsed().as_secs_f32() / 0.45).min(1.0);
            1.0 - (1.0 - k).powi(3)
        })
        .unwrap_or(0.0);
    if glow < 1.0 && rs.lit_preset.is_some() {
        ui.ctx().request_repaint();
    }

    for i in 0..6usize {
        let x = 130.0 + 72.0 * i as f32;
        let (y, w, h) = (517.0, 60.0, 62.0);
        let rect = xf.r(x, y, w, h);
        let preset = presets.get(i).filter(|p| p.frequency_mhz > 1.0);
        let resp = ui
            .interact(rect, ui.id().with(("cathedral_preset", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Click to tune. Right-click to save the current station here.");
        let on = active == Some(i);
        let sunk = on || resp.is_pointer_button_down_on();
        let d = if sunk { 3.0 } else { 0.0 };
        let gl = if on { glow } else { 0.0 };

        // Warm halo spilling out around the bezel.
        if gl > 0.0 {
            for r in (1..=5).rev() {
                let a = (0.05 * gl * 255.0).round() as u8;
                painter.rect_filled(
                    rect.expand(xf.len(2.0 + r as f32 * 2.2)),
                    xf.cr(6.0 + r as f32 * 2.2),
                    Color32::from_rgba_unmultiplied(0xFA, 0xC7, 0x75, a),
                );
            }
        }
        // Chrome bezel and the dark well the key sits in.
        painter.rect_filled(rect.expand(xf.len(3.5)), xf.cr(8.0), CHROME_DARK);
        painter.rect_filled(rect.expand(xf.len(2.0)), xf.cr(7.0), CHROME);
        painter.rect_filled(rect, xf.cr(5.0), BLACK);
        if !sunk {
            // Shadow lip under a raised key.
            painter.rect_filled(
                xf.r(x + 1.5, y + h - 9.0, w - 3.0, 7.0),
                xf.cr(3.5),
                GREY_600,
            );
        }
        let face_h = if sunk { 55.0 } else { 50.0 };
        let face_col = mix(CHROME_HI, AMBER_LIGHT, 0.55 * gl);
        painter.rect_filled(
            xf.r(x + 1.5, y + 1.5 + d, w - 3.0, face_h),
            xf.cr(4.5),
            face_col,
        );
        // Glossy top edge and a tinted bottom edge.
        painter.rect_filled(
            xf.r(x + 3.0, y + 3.0 + d, w - 6.0, 3.5),
            xf.cr(1.75),
            Color32::from_rgba_unmultiplied(255, 255, 255, if on { 64 } else { 180 }),
        );
        let edge = if on {
            Color32::from_rgba_unmultiplied(0xBA, 0x75, 0x17, (90.0 * gl + 25.0) as u8)
        } else {
            GREY_400
        };
        painter.rect_filled(
            xf.r(x + 1.5, y + 1.5 + d + face_h - 3.0, w - 3.0, 3.0),
            xf.cr(1.5),
            edge,
        );

        let letter = char::from(b'A' + i as u8).to_string();
        painter.text(
            xf.p(x + w / 2.0, y + 16.0 + d),
            Align2::CENTER_CENTER,
            letter,
            xf.named(SERIF, 12.0),
            if on { AMBER_DARK } else { GREY_600 },
        );
        match preset {
            Some(p) => {
                painter.text(
                    xf.p(x + w / 2.0, y + 32.0 + d),
                    Align2::CENTER_CENTER,
                    format!("{:.1}", snap(p.frequency_mhz)),
                    FontId::new(xf.len(14.0).max(6.0), FontFamily::Proportional),
                    mix(GREY_900, Color32::from_rgb(0x71, 0x2B, 0x13), gl),
                );
                painter.text(
                    xf.p(x + w / 2.0, y + 45.0 + d),
                    Align2::CENTER_CENTER,
                    if p.analog {
                        "FM".to_string()
                    } else {
                        format!("HD{}", p.program + 1)
                    },
                    xf.font(10.0),
                    if on { AMBER_DARK } else { CHROME_DARK },
                );
                if resp.clicked() && !on {
                    if busy {
                        rs.queue(PendingTune::Preset(i));
                    } else {
                        rs.pending = None;
                        rs.seek = None;
                        rs.settled_at = None;
                        commands.push(UiCommand::RecallPreset(i));
                    }
                }
            }
            None => {
                painter.text(
                    xf.p(x + w / 2.0, y + 38.0 + d),
                    Align2::CENTER_CENTER,
                    "empty",
                    xf.font(10.0),
                    GREY_400,
                );
            }
        }
        if resp.secondary_clicked() {
            commands.push(UiCommand::SavePreset(i));
        }
    }
}

/// Channel steps per drag of this many degrees on the tune knob.
const TUNE_DEG_PER_STEP: f32 = 12.0;
/// Seek gives up when no hop has happened for this long (radio stopped,
/// source stalled, retune never finished).
const SEEK_STALL: Duration = Duration::from_secs(8);
/// Seek gives up after covering the whole band once.
const SEEK_MAX_HOPS: u32 = 101_u32.div_ceil(SEEK_LOOKAHEAD);

/// Power button and FM/HD source lamps, centred between the panel top
/// (425) and the preset keys (517).
const SRC_ROW_Y: f32 = 471.0;

const TUNE_KNOB: (f32, f32) = (190.0, 633.0);
const SEEK_KNOB: (f32, f32) = (490.0, 633.0);

/// Queue a one-channel move from wherever the dial is headed.
fn nudge(state: &AppState, rs: &mut FaceState, dir: f32) {
    let base = match rs.pending {
        Some((PendingTune::Freq(f), _)) => f,
        _ => state.frequency_mhz,
    };
    rs.queue(PendingTune::Freq(step(base, 0.2 * dir)));
}

/// Chrome knob body with a pointer line at `angle` (radians, 0 = up).
fn knob_body(painter: &egui::Painter, xf: &Xf, c: Pos2, angle: f32, lit: bool) {
    painter.circle_filled(c, xf.len(34.0), CHROME_DARK);
    let face = if lit { CHROME_HI } else { CHROME };
    painter.circle(c, xf.len(28.0), face, xf.stroke(2.0, GREY_600));
    let dir = vec2(angle.sin(), -angle.cos());
    painter.line_segment(
        [c + dir * xf.len(8.0), c + dir * xf.len(24.0)],
        Stroke::new(xf.len(4.0), BLACK),
    );
}

/// Small arrow marks either side of a knob: clicking that side moves
/// that way.
fn side_marks(painter: &egui::Painter, xf: &Xf, c: Pos2, left_on: bool, right_on: bool) {
    for (dx, glyph, on) in [(-46.0, "\u{25C0}", left_on), (46.0, "\u{25B6}", right_on)] {
        painter.text(
            c + vec2(xf.len(dx), 0.0),
            Align2::CENTER_CENTER,
            glyph,
            xf.font(11.0),
            if on { AMBER } else { GREY_400 },
        );
    }
}

/// Hit area for a side knob: the knob plus its arrow marks.
fn side_knob_rect(xf: &Xf, at: (f32, f32)) -> Rect {
    Rect::from_center_size(xf.p(at.0, at.1), vec2(xf.len(110.0), xf.len(70.0)))
}

/// Tuning knob: turn it (drag around) or scroll for one channel per
/// notch, click the left or right side for one channel down or up.
/// Right-click opens the gain panel.
fn draw_tune_knob(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    rs: &mut FaceState,
    shown: f32,
) {
    let c = xf.p(TUNE_KNOB.0, TUNE_KNOB.1);
    let resp = ui
        .interact(
            side_knob_rect(xf, TUNE_KNOB),
            ui.id().with("cathedral_tune_knob"),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text(
            "Turn or scroll to tune. Click a side to step one channel. \
             Right-click for gain.",
        );

    if resp.drag_started() {
        rs.tune_drag_angle = None;
        rs.tune_drag_accum = 0.0;
    }
    if resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            let d = p - c;
            let ang = d.x.atan2(-d.y).to_degrees();
            if let Some(prev) = rs.tune_drag_angle {
                let mut delta = ang - prev;
                if delta > 180.0 {
                    delta -= 360.0;
                } else if delta < -180.0 {
                    delta += 360.0;
                }
                rs.tune_drag_accum += delta;
                while rs.tune_drag_accum.abs() >= TUNE_DEG_PER_STEP {
                    let dir = rs.tune_drag_accum.signum();
                    rs.tune_drag_accum -= dir * TUNE_DEG_PER_STEP;
                    nudge(state, rs, dir);
                }
            }
            rs.tune_drag_angle = Some(ang);
        }
    }
    if resp.drag_stopped() {
        rs.tune_drag_angle = None;
    }
    if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            nudge(state, rs, if p.x < c.x { -1.0 } else { 1.0 });
        }
    }
    if resp.hovered() {
        rs.tune_scroll_accum += ui.input(|i| i.smooth_scroll_delta.y);
        let notch = 40.0;
        while rs.tune_scroll_accum.abs() >= notch {
            let dir = rs.tune_scroll_accum.signum();
            rs.tune_scroll_accum -= dir * notch;
            nudge(state, rs, dir);
        }
    } else {
        rs.tune_scroll_accum = 0.0;
    }
    if resp.secondary_clicked() {
        rs.gain_open = !rs.gain_open;
        rs.menu_open = false;
    }

    // The pointer turns with the dial: one notch of rotation per channel.
    let channel = ((shown - BAND_LO) / 0.2).round();
    let angle = (channel * TUNE_DEG_PER_STEP).to_radians();
    knob_body(painter, xf, c, angle, rs.gain_open);
    side_marks(painter, xf, c, false, false);
    painter.text(
        xf.p(TUNE_KNOB.0, 681.0),
        Align2::CENTER_CENTER,
        "Tune",
        xf.font(11.0),
        GREY_400,
    );
}

/// Seek knob: click the right side to seek up the dial, the left side
/// to seek down. Click again while seeking to stop.
fn draw_seek_knob(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    rs: &mut FaceState,
) {
    let c = xf.p(SEEK_KNOB.0, SEEK_KNOB.1);
    let resp = ui
        .interact(
            side_knob_rect(xf, SEEK_KNOB),
            ui.id().with("cathedral_seek_knob"),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if rs.seek.is_some() {
            "Click to stop seeking."
        } else {
            "Click the right side to seek up, the left side to seek down."
        });
    if resp.clicked() {
        if rs.seek.is_some() {
            rs.seek = None;
        } else if state.is_streaming {
            if let Some(p) = resp.interact_pointer_pos() {
                rs.pending = None;
                rs.seek_note = None;
                rs.seek = Some(Seek {
                    dir: if p.x < c.x { -1.0 } else { 1.0 },
                    hops: 0,
                    armed_gen: None,
                    last_hop: Instant::now(),
                });
            }
        } else {
            rs.seek_note = Some(("Radio is off".to_string(), Instant::now()));
        }
    }
    let dir = rs.seek.map(|s| s.dir).unwrap_or(0.0);
    let seeking = rs.seek.is_some();
    knob_body(painter, xf, c, (60.0 * dir).to_radians(), seeking);
    side_marks(painter, xf, c, dir < 0.0, dir > 0.0);
    painter.text(
        xf.p(SEEK_KNOB.0, 681.0),
        Align2::CENTER_CENTER,
        if seeking { "Seeking" } else { "Seek" },
        xf.font(11.0),
        if seeking { AMBER } else { GREY_400 },
    );
}

/// Gain panel opened by right-clicking the tune knob.
fn draw_gain_panel(
    ui: &mut Ui,
    xf: &Xf,
    state: &mut AppState,
    rs: &mut FaceState,
    gain_table: &[i32],
    commands: &mut Vec<UiCommand>,
) {
    if !rs.gain_open {
        return;
    }
    let ctx = ui.ctx().clone();
    let pos = xf.p(TUNE_KNOB.0 - 55.0, 430.0);
    let area = egui::Area::new(egui::Id::new("cathedral_gain"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(&ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(xf.len(250.0).max(230.0));
                ui.label(egui::RichText::new("Gain").size(16.0).strong());
                let now = match (&state.agc_snapshot, state.gain_mode) {
                    (Some(s), _) => format!(
                        "Auto: {} at {:.1} dB",
                        match s.status {
                            crate::dsp::AgcStatus::Probing => "searching",
                            crate::dsp::AgcStatus::Settled => "settled",
                            crate::dsp::AgcStatus::Bailed => "best found",
                        },
                        s.current_tenths as f32 / 10.0
                    ),
                    (None, GainMode::Manual) if state.is_streaming => {
                        format!("Manual at {:.1} dB", state.manual_gain_tenths as f32 / 10.0)
                    }
                    (None, _) if state.is_streaming => format!("{:.1} dB", state.agc_db),
                    _ => "Radio is off".to_string(),
                };
                ui.label(egui::RichText::new(now).color(GREY_400));
                ui.add_space(6.0);

                let mut mode = state.gain_mode;
                ui.horizontal(|ui| {
                    ui.radio_value(&mut mode, GainMode::Auto, "Auto");
                    ui.radio_value(&mut mode, GainMode::Manual, "Manual");
                });
                if mode != state.gain_mode {
                    commands.push(UiCommand::SetGainMode(mode));
                }
                ui.label(
                    egui::RichText::new("Changing the mode restarts the radio.")
                        .small()
                        .color(GREY_400),
                );
                ui.add_space(6.0);

                if state.gain_mode == GainMode::Manual {
                    if gain_table.is_empty() {
                        let mut db = state.manual_gain_tenths as f32 / 10.0;
                        let r = ui.add(egui::Slider::new(&mut db, 0.0..=50.0).suffix(" dB"));
                        if r.changed() {
                            commands
                                .push(UiCommand::SetManualGainTenths((db * 10.0).round() as i32));
                        }
                    } else {
                        let last = gain_table.len() - 1;
                        let mut idx = gain_table
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, t)| (**t - state.manual_gain_tenths).abs())
                            .map(|(i, _)| i)
                            .unwrap_or(0);
                        let r = ui.add(egui::Slider::new(&mut idx, 0..=last).custom_formatter(
                            |v, _| {
                                let i = (v.round().max(0.0) as usize).min(last);
                                format!("{:.1} dB", gain_table[i] as f32 / 10.0)
                            },
                        ));
                        if r.changed() {
                            commands.push(UiCommand::SetManualGainTenths(gain_table[idx]));
                        }
                    }
                } else if state.gain_mode == GainMode::Auto {
                    let r = ui
                        .add_enabled(state.is_streaming, egui::Button::new("Re-run auto gain"))
                        .on_hover_text("Forget the saved gain for this station and search again.");
                    if r.clicked() {
                        commands.push(UiCommand::RerunAutoGain);
                    }
                }
                ui.add_space(4.0);
                ui.separator();
                if ui.button("More gain settings\u{2026}").clicked() {
                    state.settings_tab = crate::gui::state::SettingsTab::Gain;
                    commands.push(UiCommand::ShowSdrSettings);
                    rs.gain_open = false;
                }
            });
        });
    let knob = side_knob_rect(xf, TUNE_KNOB);
    let clicked_outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .map(|p| !area.response.rect.contains(p) && !knob.contains(p))
                .unwrap_or(false)
    });
    if clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        rs.gain_open = false;
    }
}

fn draw_knob(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &AppState,
    rs: &mut FaceState,
    commands: &mut Vec<UiCommand>,
) {
    let c = xf.p(340.0, 633.0);
    let rect = Rect::from_center_size(c, Vec2::splat(xf.len(70.0)));
    let resp = ui
        .interact(
            rect,
            ui.id().with("cathedral_knob"),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text("Drag or scroll for volume. Double-click to mute.");
    let mut vol = state.volume;
    if resp.dragged() || resp.drag_started() {
        rs.knob_dragging = true;
        if let Some(p) = resp.interact_pointer_pos() {
            let d = p - c;
            let deg = d.x.atan2(-d.y).to_degrees().clamp(-135.0, 135.0);
            vol = (deg + 135.0) / 270.0;
        }
    }
    if resp.drag_stopped() {
        rs.knob_dragging = false;
    }
    if resp.hovered() {
        // One wheel notch (40 points) = one volume step (1 of 100).
        rs.vol_scroll_accum += ui.input(|i| i.smooth_scroll_delta.y);
        let notch = 40.0;
        let mut steps = 0.0;
        while rs.vol_scroll_accum.abs() >= notch {
            let dir = rs.vol_scroll_accum.signum();
            rs.vol_scroll_accum -= dir * notch;
            steps += dir;
        }
        if steps != 0.0 {
            vol = (((vol * 100.0).round() + steps) / 100.0).clamp(0.0, 1.0);
        }
    } else {
        rs.vol_scroll_accum = 0.0;
    }
    if (vol - state.volume).abs() > 0.001 {
        commands.push(UiCommand::SetVolume(vol));
    }
    if resp.double_clicked() {
        commands.push(UiCommand::SetMute(!state.muted));
    }

    painter.circle_filled(c, xf.len(34.0), CHROME_DARK);
    painter.circle(c, xf.len(28.0), CHROME, xf.stroke(2.0, GREY_600));
    let a = (-135.0 + vol * 270.0).to_radians();
    painter.line_segment(
        [c, c + vec2(a.sin(), -a.cos()) * xf.len(24.0)],
        Stroke::new(xf.len(4.0), BLACK),
    );
    let label = if state.muted {
        "Muted".to_string()
    } else {
        format!("Volume {}", (vol * 100.0).round() as i32)
    };
    painter.text(
        xf.p(340.0, 681.0),
        Align2::CENTER_CENTER,
        label,
        xf.font(11.0),
        GREY_400,
    );
}

fn pane(painter: &egui::Painter, xf: &Xf, rect: Rect) {
    painter.rect_filled(rect, xf.cr(10.0), GREY_900);
    painter.rect_stroke(
        rect,
        xf.cr(10.0),
        xf.stroke(4.0, CHROME),
        StrokeKind::Middle,
    );
}

fn draw_now_playing(ui: &mut Ui, painter: &egui::Painter, xf: &Xf, state: &AppState) {
    pane(painter, xf, xf.r(95.0, 705.0, 240.0, 265.0));
    painter.text(
        xf.p(215.0, 723.0),
        Align2::CENTER_CENTER,
        "Now playing",
        xf.font(12.0),
        GREY_400,
    );
    let slot = state.active_program();
    let image = match state.now_playing_image_mode {
        NowPlayingImageMode::StationLogo => state
            .station_logo_paths
            .get(state.active_idx())
            .and_then(|p| p.clone()),
        NowPlayingImageMode::CoverArt => slot.cover_art_path.clone(),
    }
    .or_else(|| {
        state
            .station_logo_paths
            .get(state.active_idx())
            .and_then(|p| p.clone())
    })
    .filter(|p| std::path::Path::new(p).exists());
    let art_rect = xf.r(127.0, 737.0, 176.0, 176.0);
    match image {
        Some(path) => {
            let uri = format!("file:///{}", path.replace('\\', "/"));
            ui.put(
                art_rect,
                egui::Image::new(uri)
                    .maintain_aspect_ratio(true)
                    .fit_to_exact_size(art_rect.size())
                    .corner_radius(xf.cr(4.0)),
            );
        }
        None => {
            painter.rect_filled(art_rect, xf.cr(4.0), GREY_800);
            painter.text(
                art_rect.center(),
                Align2::CENTER_CENTER,
                "Waiting for album art",
                xf.font(12.0),
                GREY_400,
            );
        }
    }
    let rds = state.station_info.rds_ticker_text();
    let (title, artist) = if !slot.title.is_empty() || !slot.artist.is_empty() {
        (slot.title.clone(), slot.artist.clone())
    } else {
        (rds.unwrap_or_default(), String::new())
    };
    let clip = painter.with_clip_rect(xf.r(100.0, 915.0, 230.0, 50.0));
    clip.text(
        xf.p(215.0, 928.0),
        Align2::CENTER_CENTER,
        title,
        xf.font(13.0),
        CHROME_HI,
    );
    clip.text(
        xf.p(215.0, 948.0),
        Align2::CENTER_CENTER,
        artist,
        xf.font(12.0),
        GREY_400,
    );
}

fn draw_maps(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &mut AppState,
    rs: &mut FaceState,
) {
    pane(painter, xf, xf.r(345.0, 705.0, 240.0, 265.0));
    for (i, name) in ["Weather", "Traffic", "Spectrum"].iter().enumerate() {
        let rect = xf.r(357.0 + 73.0 * i as f32, 717.0, 69.0, 26.0);
        let selected = rs.map_tab == i as u8;
        painter.rect_filled(rect, xf.cr(13.0), if selected { CHROME } else { GREY_800 });
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            *name,
            xf.font(10.5),
            if selected { GREY_900 } else { GREY_400 },
        );
        let resp = ui
            .interact(rect, ui.id().with(("cathedral_tab", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            rs.map_tab = i as u8;
        }
    }
    if rs.map_tab == 2 {
        // Live spectrum over the waterfall. No RDS / status line here:
        // the pane is too narrow and Now Playing already shows the song.
        draw_spectrum_waterfall(
            ui,
            painter,
            xf,
            state,
            xf.r(355.0, 751.0, 220.0, 74.0),
            xf.r(355.0, 829.0, 220.0, 132.0),
            Some(HD_TAB_HALF_SPAN_MHZ),
        );
        return;
    }
    let area = xf.r(355.0, 751.0, 220.0, 210.0);
    let (texture, stamp) = if rs.map_tab == 0 {
        if let Some(frame) = state.weather_frames.last() {
            let path = frame.path.clone();
            let when = frame.captured_at.format("%H:%M").to_string();
            sync_image_texture(
                ui,
                &path,
                &mut state.weather_texture_path,
                &mut state.weather_texture,
                "weather_map",
            );
            (state.weather_texture.clone(), Some(when))
        } else {
            (None, None)
        }
    } else if let Some(path) = state.traffic_map_path.clone() {
        sync_image_texture(
            ui,
            &path,
            &mut state.traffic_texture_path,
            &mut state.traffic_texture,
            "traffic_map",
        );
        (
            state.traffic_texture.clone(),
            state.traffic_map_last_updated_hhmmss.clone(),
        )
    } else {
        (None, None)
    };
    match texture {
        Some(tex) => {
            let size = fit_map_size(tex.size_vec2(), area.size());
            let rect = Rect::from_center_size(area.center(), size);
            ui.put(
                rect,
                egui::Image::new(&tex)
                    .fit_to_exact_size(size)
                    .corner_radius(xf.cr(4.0)),
            );
            if let Some(t) = stamp {
                painter.text(
                    rect.right_bottom() - vec2(xf.len(6.0), xf.len(6.0)),
                    Align2::RIGHT_BOTTOM,
                    t,
                    xf.font(11.0),
                    CHROME_HI,
                );
            }
        }
        None => {
            let what = if rs.map_tab == 0 {
                "weather"
            } else {
                "traffic"
            };
            painter.text(
                xf.p(465.0, 840.0),
                Align2::CENTER_CENTER,
                format!("No {what} map"),
                xf.font(14.0),
                CHROME,
            );
            painter.text(
                xf.p(465.0, 862.0),
                Align2::CENTER_CENTER,
                "from this station yet",
                xf.font(12.0),
                CHROME_DARK,
            );
        }
    }
}

fn draw_spectrum(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &mut AppState,
    status: &str,
) {
    pane(painter, xf, xf.r(95.0, 705.0, 490.0, 265.0));
    let spec_rect = xf.r(105.0, 715.0, 470.0, 105.0);
    let wf_rect = xf.r(105.0, 825.0, 470.0, 137.0);
    draw_spectrum_waterfall(ui, painter, xf, state, spec_rect, wf_rect, None);
    let p = painter.with_clip_rect(spec_rect);
    let galley = p.layout_no_wrap(status.to_owned(), xf.font(13.0), AMBER_LIGHT);
    let origin = spec_rect.left_top() + vec2(xf.len(8.0), xf.len(6.0));
    let room = spec_rect.width() - xf.len(16.0);
    if galley.size().x <= room {
        p.galley(origin, galley, AMBER_LIGHT);
    } else {
        // Marquee: scroll left at 30 points a second with a gap, so long
        // RDS RadioText stays readable inside the pane.
        let clip = Rect::from_min_size(origin, vec2(room, galley.size().y));
        let cp = p.with_clip_rect(clip.intersect(p.clip_rect()));
        let gap = xf.len(40.0);
        let span = galley.size().x + gap;
        let t = ui.input(|i| i.time) as f32;
        let x = -((t * xf.len(30.0)) % span);
        cp.galley(origin + vec2(x, 0.0), galley.clone(), AMBER_LIGHT);
        cp.galley(origin + vec2(x + span, 0.0), galley, AMBER_LIGHT);
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
}

/// Half the span shown in the HD view's Spectrum tab: +/-300 kHz, so the
/// station and its HD sidebands (about +/-200 kHz) fill most of the pane.
const HD_TAB_HALF_SPAN_MHZ: f64 = 0.3;

/// Spectrum trace over a scrolling waterfall, with the channel raster and
/// the tuned-frequency marker. Used full width on analog stations and in
/// the Spectrum tab of the HD view. `half_span_mhz` zooms in around the
/// tuned frequency (the capture centre); None shows the whole capture.
#[allow(clippy::too_many_arguments)]
fn draw_spectrum_waterfall(
    ui: &mut Ui,
    painter: &egui::Painter,
    xf: &Xf,
    state: &mut AppState,
    spec_rect: Rect,
    wf_rect: Rect,
    half_span_mhz: Option<f64>,
) {
    painter.rect_filled(spec_rect, xf.cr(3.0), GREY_900);
    painter.rect_filled(wf_rect, xf.cr(3.0), Color32::from_rgb(4, 5, 10));
    if !state.is_streaming {
        // Radio off: blank panes, no stale trace, waterfall or marker.
        return;
    }
    let p = painter.with_clip_rect(spec_rect);

    const DB_TOP: f32 = -10.0;
    const DB_BOT: f32 = -100.0;
    let db_to_y = |db: f32| {
        let t = ((db - DB_BOT) / (DB_TOP - DB_BOT)).clamp(0.0, 1.0);
        spec_rect.bottom() - t * spec_rect.height()
    };
    for g in 1..4 {
        let y = spec_rect.top() + spec_rect.height() * g as f32 / 4.0;
        p.line_segment(
            [pos2(spec_rect.left(), y), pos2(spec_rect.right(), y)],
            xf.stroke(1.0, GREY_800),
        );
    }

    let snap = &state.spectrum_snapshot;
    let fs = snap.sample_rate_sps;
    let has_data = fs > 1.0 && snap.spectrum_db.len() == FFT_SIZE && state.spectrum_tap.is_some();
    if has_data {
        // Channel raster with labels.
        let center = snap.center_freq_hz / 1e6;
        let full_half = fs as f64 / 2.0 / 1e6;
        // Visible half-span, and the matching slice of the FFT bins and
        // waterfall texture (centred on the capture centre).
        let half = half_span_mhz.map_or(full_half, |h| h.min(full_half));
        let frac = (half / full_half) as f32;
        let u0 = 0.5 - frac / 2.0;
        let bin0 = ((u0 * FFT_SIZE as f32) as usize).min(FFT_SIZE - 1);
        let bins = ((frac * FFT_SIZE as f32).round() as usize).clamp(1, FFT_SIZE - bin0);
        // Label every 0.2 MHz line when there is room, else every other.
        let step_px = (0.2 / (2.0 * half)) as f32 * spec_rect.width();
        let label_every = if step_px >= xf.len(40.0) { 1 } else { 2 };
        let first = ((center - half - 87.9) / 0.2).ceil() as i32;
        let last = ((center + half - 87.9) / 0.2).floor() as i32;
        for k in first..=last {
            let mhz = 87.9 + k as f64 * 0.2;
            let t = ((mhz - (center - half)) / (2.0 * half)) as f32;
            let x = spec_rect.left() + t * spec_rect.width();
            p.line_segment(
                [pos2(x, spec_rect.top()), pos2(x, spec_rect.bottom())],
                xf.stroke(0.6, GREY_800),
            );
            if k % label_every == 0 {
                p.text(
                    pos2(x, spec_rect.bottom() - xf.len(2.0)),
                    Align2::CENTER_BOTTOM,
                    format!("{mhz:.1}"),
                    xf.mono(9.0),
                    GREY_400,
                );
            }
        }
        // Trace + fill.
        let spec = &snap.spectrum_db;
        let cols = (spec_rect.width().round() as usize).clamp(64, bins.max(64)).min(bins);
        let fill = Color32::from_rgba_unmultiplied(55, 138, 221, 90);
        let mut mesh = Mesh::default();
        let mut line = Vec::with_capacity(cols);
        for i in 0..cols {
            let x = spec_rect.left() + i as f32 / (cols as f32 - 1.0) * spec_rect.width();
            let b0 = bin0 + i * bins / cols;
            let b1 = (bin0 + (i + 1) * bins / cols)
                .max(b0 + 1)
                .min(FFT_SIZE);
            let peak = spec[b0..b1]
                .iter()
                .cloned()
                .fold(f32::NEG_INFINITY, f32::max);
            let y = db_to_y(peak);
            let idx = mesh.vertices.len() as u32;
            mesh.vertices.push(Vertex {
                pos: pos2(x, y),
                uv: egui::epaint::WHITE_UV,
                color: fill,
            });
            mesh.vertices.push(Vertex {
                pos: pos2(x, spec_rect.bottom()),
                uv: egui::epaint::WHITE_UV,
                color: fill,
            });
            if i > 0 {
                mesh.indices
                    .extend_from_slice(&[idx - 2, idx - 1, idx + 1, idx - 2, idx + 1, idx]);
            }
            line.push(pos2(x, y));
        }
        p.add(Shape::mesh(mesh));
        p.add(Shape::line(
            line,
            xf.stroke(1.4, Color32::from_rgb(0x85, 0xB7, 0xEB)),
        ));

        // Waterfall texture, rebuilt only when the tap advanced.
        let generation = snap.generation;
        if state.spectrum_texture.is_none() || state.spectrum_last_drawn_generation != generation {
            let wf = &snap.waterfall;
            let head = snap.waterfall_head;
            let mut pixels = Vec::with_capacity(WATERFALL_ROWS * FFT_SIZE);
            for r in 0..WATERFALL_ROWS {
                let ring = (head + WATERFALL_ROWS - 1 - r) % WATERFALL_ROWS;
                let start = ring * FFT_SIZE;
                for k in 0..FFT_SIZE {
                    pixels.push(turbo_colormap(wf[start + k]));
                }
            }
            let img = ColorImage {
                size: [FFT_SIZE, WATERFALL_ROWS],
                pixels,
                source_size: vec2(FFT_SIZE as f32, WATERFALL_ROWS as f32),
            };
            match state.spectrum_texture.as_mut() {
                Some(h) => h.set(img, TextureOptions::LINEAR),
                None => {
                    state.spectrum_texture = Some(ui.ctx().load_texture(
                        "spectrum_waterfall",
                        img,
                        TextureOptions::LINEAR,
                    ));
                }
            }
            state.spectrum_last_drawn_generation = generation;
        }
        if let Some(tex) = state.spectrum_texture.as_ref() {
            let mut mesh = Mesh::with_texture(tex.id());
            mesh.add_rect_with_uv(
                wf_rect,
                Rect::from_min_max(pos2(u0, 0.0), pos2(u0 + frac, 1.0)),
                Color32::WHITE,
            );
            painter.add(Shape::mesh(mesh));
        }
        // Tuned-frequency marker across both halves (dashed).
        let x = spec_rect.center().x;
        for r in [spec_rect, wf_rect] {
            let dash = xf.len(8.0);
            let gap = xf.len(6.0);
            let mut y = r.top();
            while y < r.bottom() {
                painter.line_segment(
                    [pos2(x, y), pos2(x, (y + dash).min(r.bottom()))],
                    xf.stroke(1.2, RED),
                );
                y += dash + gap;
            }
        }
    } else {
        painter.text(
            wf_rect.center(),
            Align2::CENTER_CENTER,
            "No spectrum yet",
            xf.font(13.0),
            GREY_400,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_lands_on_fm_raster() {
        assert_eq!(snap(88.0), 87.9);
        assert_eq!(snap(102.55), 102.5);
        assert_eq!(snap(120.0), 107.9);
        assert_eq!(snap(80.0), 87.9);
    }

    #[test]
    fn step_wraps_at_band_edges() {
        assert_eq!(step(107.9, 0.2), 87.9);
        assert_eq!(step(87.9, -0.2), 107.9);
        assert_eq!(step(102.5, 0.2), 102.7);
    }

    #[test]
    fn clip_keeps_inside_part_of_segment() {
        let sq = vec![
            pos2(0.0, 0.0),
            pos2(10.0, 0.0),
            pos2(10.0, 10.0),
            pos2(0.0, 10.0),
        ];
        let (a, b) = clip_to_convex(&sq, pos2(-5.0, 5.0), pos2(15.0, 5.0)).unwrap();
        assert!((a.x - 0.0).abs() < 1e-4 && (b.x - 10.0).abs() < 1e-4);
        assert!(clip_to_convex(&sq, pos2(-5.0, -5.0), pos2(-1.0, -1.0)).is_none());
    }
}
