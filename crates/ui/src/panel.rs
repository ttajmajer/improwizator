//! egui-free view model of the hardware-style front panel: geometry, encoder math, display text.
//!
//! All coordinates are in "panel units" on a fixed `BASE_W x BASE_H` canvas; [`Fit`] maps them to
//! the actual window while keeping the aspect ratio.

use impro_core::{ChordType, Hint, Scale};

use impro_model::accept::AcceptMode;
use impro_model::i18n::Msg;
use impro_model::logic::{
    chord_type_label, scale_label, style_label, BridgeView, ChordLabel, MAX_BARS,
};
use impro_model::logic_parts::{arp_line, bass_line, pad_line, PartsView, Setup};

/// Canvas of the horizontal device layout: part columns left and right of the main screen, the
/// MIDI clock strip along the bottom.
pub const BASE_W: f32 = 2.0 * MAIN_X + MAIN_W;
pub const BASE_H: f32 = 660.0;
pub const MIN_WINDOW: [f32; 2] = [1020.0, 440.0];
/// Left edge of the main screen section (the original 24 unit panel margin plus the left column).
pub const MAIN_X: f32 =
    crate::panel_parts::LEFT_X + crate::panel_parts::PLATE_W + crate::panel_parts::COLUMN_GAP;
/// Width of the main screen section, as drawn between its outermost plates.
pub const MAIN_W: f32 = 738.0;
/// Where the main screen section sat before it moved to the middle of the canvas.
const MAIN_ORIGIN_X: f32 = 24.0;

/// Bars per chord offered in the harmony section, in the order of [`Layout::chord_bars`].
pub const CHORD_BARS: [impro_engine::ChordBars; 3] = [
    impro_engine::ChordBars::One,
    impro_engine::ChordBars::Two,
    impro_engine::ChordBars::Four,
];

/// Axis-aligned rectangle in panel units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }

    pub fn shifted(&self, dx: f32) -> Self {
        Self::new(self.x + dx, self.y, self.w, self.h)
    }

    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }

    #[cfg(test)]
    pub fn overlaps(&self, o: &R) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    #[cfg(test)]
    pub fn contains(&self, o: &R) -> bool {
        const EPS: f32 = 1e-3;
        o.x >= self.x - EPS
            && o.y >= self.y - EPS
            && o.right() <= self.right() + EPS
            && o.bottom() <= self.bottom() + EPS
    }
}

/// Uniform scale plus offset that letterboxes the panel in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub scale: f32,
    pub ox: f32,
    pub oy: f32,
}

pub fn fit(avail_w: f32, avail_h: f32) -> Fit {
    let scale = if avail_w.is_finite() && avail_h.is_finite() {
        (avail_w / BASE_W).min(avail_h / BASE_H).max(0.1)
    } else {
        1.0
    };
    let off = |avail: f32, base: f32| {
        let o = (avail - base * scale) / 2.0;
        if o.is_finite() {
            o
        } else {
            0.0
        }
    };
    Fit {
        scale,
        ox: off(avail_w, BASE_W),
        oy: off(avail_h, BASE_H),
    }
}

impl Fit {
    pub fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (self.ox + x * self.scale, self.oy + y * self.scale)
    }

    pub fn len(&self, l: f32) -> f32 {
        l * self.scale
    }

    pub fn rect(&self, r: R) -> R {
        let (x, y) = self.point(r.x, r.y);
        R::new(x, y, r.w * self.scale, r.h * self.scale)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnobSpot {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
}

/// Fixed positions of every control on the panel.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub header: R,
    pub display_bezel: R,
    pub display: R,
    /// Tempo, bars, seed.
    pub knobs: [KnobSpot; 3],
    pub pads_area: R,
    pub scales: [R; 7],
    /// Bars per chord: 1, 2, 4 (see [`CHORD_BARS`]).
    pub chord_bars: [R; 3],
    pub keys: [R; 12],
    /// Key change switch: JUMP and BRIDGE keys, right of the key row.
    pub key_change: [R; 2],
    pub random: R,
    pub start: R,
    pub apply: R,
    pub panic: R,
    /// Manual chord change key and NEXT key, under the progression pads.
    pub manual: R,
    pub next: R,
    /// Change acceptance mode keys (see [`AcceptMode::ALL`]).
    pub accept: [R; 3],
    pub accept_caption: (f32, f32),
    pub scales_caption: (f32, f32),
    pub chord_caption: (f32, f32),
    pub keys_caption: (f32, f32),
    pub key_change_caption: (f32, f32),
    pub pads_caption: (f32, f32),
    pub plates: [R; 3],
}

impl Layout {
    /// The main screen section in the middle of the canvas under the full-width header.
    pub fn new() -> Self {
        let dx = MAIN_X - MAIN_ORIGIN_X;
        let at = Self::at_origin();
        let mv = |p: (f32, f32)| (p.0 + dx, p.1);
        let display_bezel = at.display_bezel.shifted(dx);
        Self {
            header: at.header,
            display_bezel,
            display: display_bezel.inset(8.0),
            knobs: at.knobs.map(|k| KnobSpot { cx: k.cx + dx, ..k }),
            pads_area: at.pads_area.shifted(dx),
            scales: at.scales.map(|r| r.shifted(dx)),
            chord_bars: at.chord_bars.map(|r| r.shifted(dx)),
            keys: at.keys.map(|r| r.shifted(dx)),
            key_change: at.key_change.map(|r| r.shifted(dx)),
            random: at.random.shifted(dx),
            start: at.start.shifted(dx),
            apply: at.apply.shifted(dx),
            panic: at.panic.shifted(dx),
            manual: at.manual.shifted(dx),
            next: at.next.shifted(dx),
            accept: at.accept.map(|r| r.shifted(dx)),
            accept_caption: mv(at.accept_caption),
            scales_caption: mv(at.scales_caption),
            chord_caption: mv(at.chord_caption),
            keys_caption: mv(at.keys_caption),
            key_change_caption: mv(at.key_change_caption),
            pads_caption: mv(at.pads_caption),
            plates: at.plates.map(|r| r.shifted(dx)),
        }
    }

    /// The section laid out against the left canvas edge, as it was in the vertical layout.
    fn at_origin() -> Self {
        let knobs = [112.0, 210.0, 308.0].map(|cy| KnobSpot {
            cx: 92.0,
            cy,
            r: 25.0,
        });
        let scales = std::array::from_fn(|i| R::new(640.0, 76.0 + 30.0 * i as f32, 110.0, 25.0));
        let chord_bars = [
            R::new(640.0, 314.0, 34.0, 28.0),
            R::new(678.0, 314.0, 34.0, 28.0),
            R::new(716.0, 314.0, 34.0, 28.0),
        ];
        let keys = std::array::from_fn(|i| R::new(34.0 + 52.8 * i as f32, 438.0, 46.0, 40.0));
        let display_bezel = R::new(168.0, 54.0, 444.0, 156.0);
        Self {
            header: R::new(0.0, 0.0, BASE_W, 44.0),
            display_bezel,
            display: display_bezel.inset(8.0),
            knobs,
            pads_area: R::new(168.0, 238.0, 444.0, 104.0),
            scales,
            chord_bars,
            keys,
            key_change: [
                R::new(672.0, 438.0, 38.0, 40.0),
                R::new(714.0, 438.0, 38.0, 40.0),
            ],
            random: R::new(34.0, 514.0, 112.0, 54.0),
            start: R::new(298.0, 498.0, 184.0, 84.0),
            apply: R::new(500.0, 514.0, 128.0, 54.0),
            panic: R::new(640.0, 514.0, 110.0, 54.0),
            manual: R::new(168.0, 360.0, 150.0, 30.0),
            next: R::new(462.0, 360.0, 150.0, 30.0),
            accept: std::array::from_fn(|i| R::new(154.0 + 46.0 * i as f32, 514.0, 42.0, 54.0)),
            accept_caption: (221.0, 503.0),
            scales_caption: (695.0, 62.0),
            chord_caption: (695.0, 300.0),
            keys_caption: (347.0, 424.0),
            key_change_caption: (712.0, 424.0),
            pads_caption: (390.0, 226.0),
            plates: [
                R::new(28.0, 56.0, 128.0, 304.0),
                R::new(628.0, 56.0, 134.0, 304.0),
                R::new(24.0, 412.0, 738.0, 76.0),
            ],
        }
    }

    /// Cells of the progression pads: one row up to 8 chords, two rows above that.
    pub fn pads(&self, n: usize) -> Vec<R> {
        let (cols, rows) = pad_grid(n);
        if n == 0 {
            return Vec::new();
        }
        let gap = 8.0;
        let a = self.pads_area;
        let w = (a.w - gap * (cols as f32 - 1.0)) / cols as f32;
        let h = (a.h - gap * (rows as f32 - 1.0)) / rows as f32;
        (0..n)
            .map(|i| {
                let (c, r) = (i % cols, i / cols);
                R::new(a.x + c as f32 * (w + gap), a.y + r as f32 * (h + gap), w, h)
            })
            .collect()
    }
}

impl Default for Layout {
    fn default() -> Self {
        Self::new()
    }
}

/// (columns, rows) for `n` pads.
pub fn pad_grid(n: usize) -> (usize, usize) {
    match n {
        0 => (0, 0),
        1..=8 => (n, 1),
        _ => (n.div_ceil(2), 2),
    }
}

/// Knob indicator angle for a value in 0..=1: radians, 0 = straight up, clockwise, 270 deg sweep.
pub fn knob_angle(norm: f32) -> f32 {
    let sweep = 270f32.to_radians();
    (norm.clamp(0.0, 1.0) - 0.5) * sweep
}

pub fn norm(value: f64, min: f64, max: f64) -> f32 {
    if max <= min || !value.is_finite() {
        return 0.0;
    }
    ((value - min) / (max - min)).clamp(0.0, 1.0) as f32
}

/// Turns pixel movement into whole encoder steps, keeping the remainder between frames.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StepAccumulator(f32);

impl StepAccumulator {
    /// `amount` > 0 turns up. Returns the whole steps that became due.
    pub fn feed(&mut self, amount: f32, per_step: f32) -> i32 {
        if !amount.is_finite() || per_step <= 0.0 {
            return 0;
        }
        self.0 += amount / per_step;
        let steps = self.0.trunc();
        self.0 -= steps;
        steps as i32
    }
}

pub fn apply_steps_i64(value: i64, steps: i32, min: i64, max: i64) -> i64 {
    value.saturating_add(i64::from(steps)).clamp(min, max)
}

pub fn apply_steps_bars(bars: usize, steps: i32) -> usize {
    let v = apply_steps_i64(bars as i64, steps, 1, MAX_BARS as i64);
    v as usize
}

/// Endless encoder: the seed wraps around instead of stopping.
pub fn apply_steps_seed(seed: u64, steps: i32) -> u64 {
    seed.wrapping_add_signed(i64::from(steps))
}

pub fn seed_text(seed: u64) -> String {
    format!("{seed:016X}")
}

/// Position of the seed indicator, 0..1 over one turn (16 detents).
pub fn seed_phase(seed: u64) -> f32 {
    (seed % 16) as f32 / 16.0
}

/// Square-ish pulse 0..1 used for blinking LEDs.
pub fn blink(time: f64, period: f64) -> bool {
    period > 0.0 && (time / period).fract() < 0.5
}

pub fn short_scale_label(scale: Scale) -> &'static str {
    match scale {
        Scale::Major => Msg::ScaleMajorShort.t(),
        Scale::NaturalMinor => Msg::ScaleMinorShort.t(),
        Scale::Dorian => Msg::ScaleDorianShort.t(),
        Scale::Phrygian => Msg::ScalePhrygianShort.t(),
        Scale::Lydian => Msg::ScaleLydianShort.t(),
        Scale::Mixolydian => Msg::ScaleMixolydianShort.t(),
        Scale::Locrian => Msg::ScaleLocrianShort.t(),
    }
}

pub fn short_chord_type_label(ty: ChordType) -> &'static str {
    match ty {
        ChordType::Triad => Msg::TriadShort.t(),
        ChordType::Seventh => Msg::SeventhShort.t(),
        ChordType::Sus2 => "SUS2",
        ChordType::Sus4 => "SUS4",
        ChordType::Sixth => Msg::SixthShort.t(),
        ChordType::Ninth => Msg::NinthShort.t(),
    }
}

/// Room on the screen for the chord name and numeral side by side, in panel units; the part
/// lines start right of it.
pub const CHORD_ROOM: f32 = 175.0;

/// Factor (0.4..=1) for the chord name and numeral fonts (32 and 18 units, monospace, 0.6 em per
/// glyph, a 10 unit gap) so that long names such as `Bm7b5b9` do not run into the part lines.
pub fn chord_font_factor(name: &str, numeral: &str) -> f32 {
    let width = |s: &str, size: f32| s.chars().count() as f32 * size * 0.6;
    let need = width(name, 32.0) + width(numeral, 18.0);
    ((CHORD_ROOM - 10.0) / need).clamp(0.4, 1.0)
}

/// Everything the panel's screen shows, as plain strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayText {
    pub key: String,
    pub scale: String,
    /// Chord type of the Pad, or `FOLLOW` while the generator picks the types.
    pub chord_type: String,
    /// Progression style of the generator, short.
    pub style: String,
    pub bpm: String,
    pub chord_name: String,
    pub chord_numeral: String,
    pub bar: String,
    pub position: String,
    pub status: String,
    pub pad_line: String,
    pub bass_line: String,
    pub arp_line: String,
}

pub struct DisplayInput<'a> {
    pub setup: &'a Setup,
    /// What the engine reports about the parts (empty while stopped).
    pub parts: &'a PartsView,
    pub playing: bool,
    /// Bars counted from Start.
    pub bar: u64,
    pub current: Option<&'a ChordLabel>,
    pub chord_index: usize,
    pub progression_len: usize,
    pub mode: AcceptMode,
    /// A replacement is queued in the engine and waits for its bar start.
    pub queued: bool,
    /// Edits wait for APPLY.
    pub waiting_for_apply: bool,
    pub message: Option<&'a str>,
    /// A key bridge that waits or plays: its status is appended and its chord is shown.
    pub bridge: Option<&'a BridgeView>,
}

/// LED of a key button for its [`Hint`]: brightness and whether the lamp is green; `None` for
/// the selected key (lit as usual) and for unrelated keys.
pub fn key_hint_led(hint: Hint) -> Option<(f32, bool)> {
    match hint {
        Hint::Near(1) => Some((0.55, false)),
        Hint::Near(2) => Some((0.35, false)),
        Hint::Near(3) => Some((0.20, false)),
        Hint::Relative => Some((0.45, true)),
        _ => None,
    }
}

pub fn display_text(i: &DisplayInput) -> DisplayText {
    let p = &i.setup.params;
    let shown = match i.bridge {
        Some(BridgeView {
            playing: true,
            chord: Some(c),
            ..
        }) => Some(c),
        _ => i.current,
    };
    let (chord_name, chord_numeral) = shown.map_or(("--".to_string(), String::new()), |c| {
        (c.name.clone(), c.numeral.clone())
    });
    let (bar, position) = if i.playing {
        (
            format!("{:03}", i.bar + 1),
            format!("{}/{}", i.chord_index + 1, i.progression_len),
        )
    } else {
        ("---".to_string(), format!("-/{}", p.clamped_bars()))
    };
    let mode = i.mode.display();
    let play = Msg::Play.t();
    let status = match (i.message, i.playing) {
        (Some(m), _) => format!("! {m}"),
        (None, false) => format!("STOP | {mode}"),
        (None, true) if i.queued => format!("{play} | {mode} | {}", Msg::PendingStatus.t()),
        (None, true) if i.waiting_for_apply => {
            format!("{play} | {mode} | {}", Msg::WaitingForApply.t())
        }
        (None, true) => format!("{play} | {mode}"),
    };
    let status = match (i.message, i.bridge) {
        (None, Some(b)) => format!("{status} | {}", b.status),
        _ => status,
    };
    DisplayText {
        key: impro_core::label::tonic_name(p.key()),
        scale: scale_label(p.scale).to_uppercase(),
        chord_type: if i.setup.pad.follow {
            "FOLLOW".to_string()
        } else {
            chord_type_label(i.setup.pad.chord_type).to_uppercase()
        },
        style: style_label(p.style).to_uppercase(),
        bpm: format!("{:.0}", p.clamped_bpm()),
        chord_name,
        chord_numeral,
        bar,
        position,
        status,
        pad_line: pad_line(i.parts.pad.as_ref(), &i.setup.pad),
        bass_line: bass_line(i.parts.bass.as_ref(), &i.setup.bass),
        arp_line: arp_line(i.parts.arp.as_ref(), &i.setup.arp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_controls(l: &Layout) -> Vec<(&'static str, R)> {
        let mut v = vec![
            ("random", l.random),
            ("start", l.start),
            ("apply", l.apply),
            ("panic", l.panic),
            ("manual", l.manual),
            ("next", l.next),
            ("display", l.display_bezel),
            ("pads", l.pads_area),
        ];
        v.extend(l.scales.iter().map(|r| ("scale", *r)));
        v.extend(l.chord_bars.iter().map(|r| ("chord_bars", *r)));
        v.extend(l.accept.iter().map(|r| ("accept", *r)));
        v.extend(l.keys.iter().map(|r| ("key", *r)));
        v.extend(l.key_change.iter().map(|r| ("key_change", *r)));
        v.extend(
            l.knobs
                .iter()
                .map(|k| ("knob", R::new(k.cx - k.r, k.cy - k.r, 2.0 * k.r, 2.0 * k.r))),
        );
        v
    }

    #[test]
    fn controls_fit_the_panel_and_do_not_overlap() {
        let l = Layout::new();
        let canvas = R::new(0.0, 0.0, BASE_W, BASE_H);
        let all = all_controls(&l);
        for (name, r) in &all {
            assert!(canvas.contains(r), "{name} leaves the panel: {r:?}");
        }
        for (i, (na, a)) in all.iter().enumerate() {
            for (nb, b) in &all[i + 1..] {
                assert!(!a.overlaps(b), "{na} overlaps {nb}: {a:?} {b:?}");
            }
        }
        assert!(l.display_bezel.contains(&l.display));
    }

    #[test]
    fn key_change_keys_are_a_finger_wide_and_fit_their_labels() {
        use crate::panel_parts::{shrink_to_fit, GLYPH_EM};
        let l = Layout::new();
        let scale = fit(MIN_WINDOW[0], MIN_WINDOW[1]).scale;
        for r in l.keys.iter().chain(&l.key_change) {
            assert!(r.w * scale >= 22.0 && r.h * scale >= 15.0, "{r:?}");
        }
        for label in ["SKOK", "MOST", "JUMP", "BRIDGE"] {
            for r in &l.key_change {
                let size = shrink_to_fit(label, 8.5, r.w - 4.0);
                assert!(
                    label.chars().count() as f32 * size * GLYPH_EM <= r.w - 4.0,
                    "{label}"
                );
            }
        }
        assert!(l.key_change[1].right() <= l.plates[2].right());
    }

    #[test]
    fn pads_stay_in_their_area_for_every_length() {
        let l = Layout::new();
        for n in 0..=MAX_BARS {
            let pads = l.pads(n);
            assert_eq!(pads.len(), n);
            for (i, a) in pads.iter().enumerate() {
                assert!(l.pads_area.contains(a), "pad {i} of {n} outside");
                assert!(pads[i + 1..].iter().all(|b| !a.overlaps(b)));
            }
        }
    }

    #[test]
    fn pad_grid_shapes() {
        assert_eq!(pad_grid(0), (0, 0));
        assert_eq!(pad_grid(4), (4, 1));
        assert_eq!(pad_grid(8), (8, 1));
        assert_eq!(pad_grid(9), (5, 2));
        assert_eq!(pad_grid(16), (8, 2));
    }

    #[test]
    fn fit_letterboxes_and_keeps_aspect() {
        let f = fit(BASE_W * 2.0, BASE_H * 2.0);
        assert_eq!((f.scale, f.ox, f.oy), (2.0, 0.0, 0.0));
        let f = fit(BASE_W * 2.0, BASE_H);
        assert_eq!(f.scale, 1.0);
        assert_eq!(f.ox, BASE_W / 2.0);
        assert_eq!(f.oy, 0.0);
        let f = fit(0.0, 0.0);
        assert!(f.scale > 0.0 && f.scale.is_finite());
        let f = fit(f32::NAN, 100.0);
        assert_eq!((f.scale, f.ox, f.oy), (1.0, 0.0, (100.0 - BASE_H) / 2.0));
        let r = fit(BASE_W / 2.0, BASE_H / 2.0).rect(R::new(100.0, 40.0, 20.0, 10.0));
        assert_eq!(r, R::new(50.0, 20.0, 10.0, 5.0));
    }

    #[test]
    fn knob_angle_spans_270_degrees() {
        assert!((knob_angle(0.0) + 135f32.to_radians()).abs() < 1e-6);
        assert!(knob_angle(0.5).abs() < 1e-6);
        assert!((knob_angle(1.0) - 135f32.to_radians()).abs() < 1e-6);
        assert_eq!(knob_angle(7.0), knob_angle(1.0));
    }

    #[test]
    fn norm_handles_edges() {
        assert_eq!(norm(20.0, 20.0, 400.0), 0.0);
        assert_eq!(norm(400.0, 20.0, 400.0), 1.0);
        assert_eq!(norm(210.0, 20.0, 400.0), 0.5);
        assert_eq!(norm(f64::NAN, 0.0, 1.0), 0.0);
        assert_eq!(norm(5.0, 3.0, 3.0), 0.0);
    }

    #[test]
    fn accumulator_keeps_remainders_in_both_directions() {
        let mut a = StepAccumulator::default();
        assert_eq!(a.feed(1.0, 4.0), 0);
        assert_eq!(a.feed(1.0, 4.0), 0);
        assert_eq!(a.feed(2.0, 4.0), 1);
        assert_eq!(a.feed(-9.0, 4.0), -2);
        assert_eq!(a.feed(-1.0, 4.0), 0);
        assert_eq!(a.feed(-2.0, 4.0), -1);
        assert_eq!(a.feed(f32::NAN, 4.0), 0);
        assert_eq!(a.feed(5.0, 0.0), 0);
    }

    #[test]
    fn steps_clamp_or_wrap() {
        assert_eq!(apply_steps_i64(5, 100, 1, 16), 16);
        assert_eq!(apply_steps_i64(5, -100, 1, 16), 1);
        assert_eq!(apply_steps_bars(16, 1), MAX_BARS);
        assert_eq!(apply_steps_bars(1, -3), 1);
        assert_eq!(apply_steps_bars(4, 2), 6);
        assert_eq!(apply_steps_seed(u64::MAX, 1), 0);
        assert_eq!(apply_steps_seed(0, -1), u64::MAX);
        assert_eq!(apply_steps_seed(10, 5), 15);
    }

    #[test]
    fn seed_text_is_fixed_width_hex() {
        assert_eq!(seed_text(1), "0000000000000001");
        assert_eq!(seed_text(u64::MAX), "FFFFFFFFFFFFFFFF");
    }

    #[test]
    fn seed_phase_is_one_turn_over_16() {
        assert_eq!(seed_phase(0), 0.0);
        assert_eq!(seed_phase(8), 0.5);
        assert_eq!(seed_phase(16), 0.0);
    }

    #[test]
    fn long_chord_names_shrink_to_the_room_on_the_screen() {
        assert_eq!(chord_font_factor("Cmaj7", "Imaj7"), 1.0);
        assert_eq!(chord_font_factor("--", ""), 1.0);
        let k = chord_font_factor("Bm7b5b9", "viiø7b9");
        assert!(k < 1.0 && k > 0.4, "{k}");
        let width = 7.0 * 32.0 * 0.6 * k + 7.0 * 18.0 * 0.6 * k + 10.0;
        assert!(width <= CHORD_ROOM + 0.01, "{width}");
        assert_eq!(
            chord_font_factor("Xxxxxxxxxxxxxxxxxxxxxx", "Yyyyyyyyyyyyyy"),
            0.4
        );
    }

    #[test]
    fn blink_alternates() {
        assert!(blink(0.1, 1.0));
        assert!(!blink(0.6, 1.0));
        assert!(blink(1.1, 1.0));
        assert!(!blink(1.0, 0.0));
    }

    #[test]
    fn short_labels_are_non_empty_and_distinct() {
        let scales: Vec<&str> = Scale::ALL.iter().map(|s| short_scale_label(*s)).collect();
        assert!(scales.iter().all(|s| !s.is_empty() && s.len() <= 9));
        let mut sorted = scales.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), scales.len());
        assert_ne!(
            short_chord_type_label(ChordType::Triad),
            short_chord_type_label(ChordType::Seventh)
        );
    }

    fn input<'a>(
        s: &'a Setup,
        parts: &'a PartsView,
        cur: Option<&'a ChordLabel>,
    ) -> DisplayInput<'a> {
        DisplayInput {
            setup: s,
            parts,
            playing: false,
            bar: 0,
            current: cur,
            chord_index: 0,
            progression_len: 4,
            mode: AcceptMode::SequenceOnApply,
            queued: false,
            waiting_for_apply: false,
            message: None,
            bridge: None,
        }
    }

    #[test]
    fn bridge_status_and_chord_reach_the_display() {
        let s = Setup::default();
        let none = PartsView::default();
        let label = |n: &str| ChordLabel {
            numeral: "V".into(),
            name: n.into(),
        };
        let view = BridgeView {
            playing: true,
            landing: false,
            status: "MOST C→G 1/2".into(),
            chord: Some(label("D7")),
            landing_label: label("G"),
        };
        let cur = label("C");
        let mut i = input(&s, &none, Some(&cur));
        i.playing = true;
        i.bridge = Some(&view);
        let t = display_text(&i);
        assert!(t.status.ends_with("| MOST C→G 1/2"), "{}", t.status);
        assert_eq!(t.chord_name, "D7");
        let waiting = BridgeView {
            playing: false,
            chord: None,
            ..view.clone()
        };
        i.bridge = Some(&waiting);
        assert_eq!(display_text(&i).chord_name, "C");
    }

    #[test]
    fn key_hint_levels() {
        assert_eq!(key_hint_led(Hint::Near(1)), Some((0.55, false)));
        assert_eq!(key_hint_led(Hint::Near(3)), Some((0.20, false)));
        assert_eq!(key_hint_led(Hint::Relative), Some((0.45, true)));
        assert_eq!(key_hint_led(Hint::Current), None);
        assert_eq!(key_hint_led(Hint::None), None);
    }

    fn setup_with(f: impl FnOnce(&mut Setup)) -> Setup {
        let mut s = Setup::default();
        f(&mut s);
        s
    }

    #[test]
    fn display_when_stopped() {
        let s = Setup::default();
        let none = PartsView::default();
        let t = display_text(&input(&s, &none, None));
        assert_eq!(t.key, "C");
        assert_eq!(t.scale, "DUR (JOŃSKA)");
        assert_eq!(t.chord_type, "FOLLOW");
        assert_eq!(t.style, "POP");
        assert_eq!(t.bpm, "120");
        assert_eq!(t.chord_name, "--");
        assert_eq!(t.bar, "---");
        assert_eq!(t.position, "-/8");
        assert_eq!(t.status, "STOP | OD SEKWENCJI+OK");
        assert_eq!(t.pad_line, "PAD  FOLLOW 4G  TAKT");
        assert_eq!(t.bass_line, "BAS  TONACJA OKT.2  1/8");
        assert_eq!(t.arp_line, "ARP  UP 2OKT  1/16");
    }

    #[test]
    fn display_when_stopped_in_english() {
        impro_model::i18n::set_lang(impro_model::i18n::Lang::En);
        let s = Setup::default();
        let none = PartsView::default();
        let t = display_text(&input(&s, &none, None));
        assert_eq!(t.scale, "MAJOR (IONIAN)");
        assert_eq!(t.status, "STOP | FROM SEQUENCE+OK");
        assert_eq!(t.pad_line, "PAD  FOLLOW 4V  BAR");
        assert_eq!(t.bass_line, "BAS  KEY OCT.2  1/8");
        assert_eq!(t.arp_line, "ARP  UP 2OCT  1/16");
    }

    #[test]
    fn display_header_names_the_chord_type_or_follow_and_the_style() {
        use impro_core::Style;
        let none = PartsView::default();
        let text = |follow: bool, ty: ChordType, style: Style| {
            let s = setup_with(|s| {
                s.pad.follow = follow;
                s.pad.chord_type = ty;
                s.params.style = style;
            });
            let t = display_text(&input(&s, &none, None));
            (t.chord_type, t.style)
        };
        let table = [
            (true, ChordType::Seventh, Style::Pop, ("FOLLOW", "POP")),
            (true, ChordType::Triad, Style::Modal, ("FOLLOW", "MODALNY")),
            (true, ChordType::Ninth, Style::Classic, ("FOLLOW", "KLASYK")),
            (false, ChordType::Triad, Style::Pop, ("TRIADA", "POP")),
            (false, ChordType::Sus4, Style::Classic, ("SUS4", "KLASYK")),
            (
                false,
                ChordType::Seventh,
                Style::Modal,
                ("SEPTYMA", "MODALNY"),
            ),
        ];
        for (follow, ty, style, (want_type, want_style)) in table {
            assert_eq!(
                text(follow, ty, style),
                (want_type.to_string(), want_style.to_string()),
                "{follow} {ty:?} {style:?}"
            );
        }
    }

    #[test]
    fn display_while_playing() {
        let s = setup_with(|s| {
            s.params.root = 9;
            s.params.scale = Scale::NaturalMinor;
            s.params.bpm = 133.4;
        });
        let none = PartsView::default();
        let label = ChordLabel {
            numeral: "i".into(),
            name: "Am".into(),
        };
        let mut i = input(&s, &none, Some(&label));
        i.playing = true;
        i.bar = 6;
        i.chord_index = 2;
        let t = display_text(&i);
        assert_eq!((t.key.as_str(), t.bpm.as_str()), ("A", "133"));
        assert_eq!(t.chord_name, "Am");
        assert_eq!(t.chord_numeral, "i");
        assert_eq!(t.bar, "007");
        assert_eq!(t.position, "3/4");
        assert_eq!(t.status, "GRA | OD SEKWENCJI+OK");
        i.waiting_for_apply = true;
        assert!(display_text(&i).status.contains("CZEKA NA ZASTOSUJ"));
        i.queued = true;
        assert_eq!(display_text(&i).status, "GRA | OD SEKWENCJI+OK | OCZEKUJE");
        i.mode = AcceptMode::Bar;
        i.queued = false;
        i.waiting_for_apply = false;
        assert_eq!(display_text(&i).status, "GRA | OD TAKTU");
        i.queued = true;
        assert_eq!(display_text(&i).status, "GRA | OD TAKTU | OCZEKUJE");
        i.mode = AcceptMode::Sequence;
        assert_eq!(display_text(&i).status, "GRA | OD SEKWENCJI | OCZEKUJE");
        i.message = Some("blad");
        assert_eq!(display_text(&i).status, "! blad");
    }

    #[test]
    fn display_shows_the_notes_the_engine_plays_in_each_part() {
        use impro_engine::{Rate, Rhythm, BASS_ROUTE, PAD_ROUTE};
        use impro_model::logic_parts::PartLine;
        let s = Setup::default();
        let line = |notes: &[u8], route, rhythm| PartLine {
            notes: notes.to_vec(),
            muted: false,
            velocity: 90,
            route,
            rhythm,
        };
        let mut parts = PartsView {
            pad: Some(line(&[55, 59, 60, 64], PAD_ROUTE, Rhythm::default())),
            bass: Some(line(
                &[36],
                BASS_ROUTE,
                Rhythm::Steps {
                    rate: Rate::Eighth,
                    gate_permille: 600,
                    accent: impro_engine::Accent::Flat,
                },
            )),
            arp: Some(line(
                &[60, 64, 67, 60, 64, 67, 72, 76, 79],
                impro_engine::ARP_ROUTE,
                Rhythm::Steps {
                    rate: Rate::Sixteenth,
                    gate_permille: 500,
                    accent: impro_engine::Accent::Flat,
                },
            )),
            rejected: 0,
        };
        let t = display_text(&input(&s, &parts, None));
        assert_eq!(t.pad_line, "PAD  G3 B3 C4 E4  TAKT");
        assert_eq!(t.bass_line, "BAS  C2  1/8");
        assert_eq!(t.arp_line, "ARP  C4 E4 G4 C5 E5 G5  1/16");
        parts.bass.as_mut().unwrap().muted = true;
        assert_eq!(
            display_text(&input(&s, &parts, None)).bass_line,
            "BAS  MUTE"
        );
    }

    #[test]
    fn display_survives_out_of_range_params() {
        let s = setup_with(|s| {
            s.params.root = 200;
            s.params.bars = 0;
            s.params.bpm = f64::NAN;
        });
        let none = PartsView::default();
        let t = display_text(&input(&s, &none, None));
        assert_eq!(t.bpm, "120");
        assert_eq!(t.position, "-/1");
        assert_eq!(t.key, "Ab");
    }
}
