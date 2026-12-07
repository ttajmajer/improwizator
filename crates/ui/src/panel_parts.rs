//! egui-free geometry of the part plates around the main screen: BASS above ARP in the left
//! column, PAD above the GENERATOR plate in the right column, and a strip for the MIDI
//! clock along the bottom.
//!
//! Same canvas and units as `panel` (`BASE_W x BASE_H` panel units, mapped to the window by
//! `panel::Fit`). Each part plate has a title, a MUTE key with its LED, knobs, a PORT/KAN field
//! (two steppers) and rows of keys with LEDs. The GENERATOR plate has no part to mute or route:
//! it holds a FOLLOW key, a row of STYL keys, four knobs, a row of KONIEC keys and the five
//! harmony decoration switches. Positions are plain rectangles so that the tests can prove
//! nothing overlaps and everything stays inside its plate.

use crate::panel::{KnobSpot, R};

/// Top of both columns (the same line as the plates of the main screen).
pub const COLUMN_TOP: f32 = 56.0;
/// Space between the window edge and the outer edge of a column.
pub const COLUMN_MARGIN: f32 = 24.0;
/// Space between a column and the main screen section.
pub const COLUMN_GAP: f32 = 18.0;
pub const PLATE_W: f32 = 354.0;
/// Height of a plate: two of them and `PLATE_GAP` fill the height of the main screen section.
pub const PLATE_H: f32 = 236.0;
/// Vertical space between the two plates of a column.
pub const PLATE_GAP: f32 = 12.0;
/// Left edge of the left column and of the right column.
pub const LEFT_X: f32 = COLUMN_MARGIN;
pub const RIGHT_X: f32 = crate::panel::BASE_W - COLUMN_MARGIN - PLATE_W;
/// Top of the lower plate of a column.
pub const LOWER_TOP: f32 = COLUMN_TOP + PLATE_H + PLATE_GAP;
/// Height of the lower plates (ARP, GENERATOR): room for the extra key row.
pub const LOWER_H: f32 = 280.0;
/// Hairline above the clock strip.
pub const DIVIDER_Y: f32 = 596.0;
/// The clock strip: full width between the screws, below the columns.
pub const CLOCK_TOP: f32 = DIVIDER_Y + 8.0;
pub const CLOCK_H: f32 = 40.0;
pub const CLOCK_MARGIN: f32 = 36.0;
/// Offsets from the top of a plate of the knob centres and of the PORT/KAN field.
pub const KNOB_DY: f32 = 76.0;
pub const ROUTE_DY: f32 = 48.0;
/// Offsets of the three key rows of the PAD and BASS plates.
pub const ROW_DY: [f32; 3] = [122.0, 160.0, 198.0];
/// Space between a plate's edge and its controls.
pub const PAD_IN: f32 = 12.0;
pub const KEY_GAP: f32 = 3.0;
pub const ROW_H: f32 = 25.0;
pub const KNOB_R: f32 = 16.0;
pub const KNOB_PITCH: f32 = 79.0;
/// Width of the amber value chip under a knob.
pub const CHIP_W: f32 = 64.0;
pub const CHIP_H: f32 = 14.0;
/// The ARP plate has four knobs in the room of three, so they sit closer with narrower chips.
pub const ARP_KNOB_PITCH: f32 = 60.0;
pub const ARP_CHIP_W: f32 = 58.0;
/// Offsets of the two key rows of the ARP plate from the top of the plate.
pub const ARP_ROW_DY: [f32; 2] = [ROW_DY[1], ROW_DY[2]];
/// Offset of the third key row of the ARP plate (RND DIR).
pub const ARP_EXTRA_DY: f32 = 240.0;

/// GENERATOR plate: offsets from the top of the plate of the caption lines (STYL, KONIEC),
/// of the STYL and KONIEC key rows and of the knob centres.
pub const GEN_CAPTION_DY: [f32; 2] = [46.0, 180.0];
/// Offsets of the DEKORACJE caption and of the row of its five switches.
pub const GEN_DECOR_CAPTION_DY: f32 = 230.0;
pub const GEN_DECOR_DY: f32 = 240.0;
pub const GEN_STYLE_DY: f32 = 56.0;
pub const GEN_KNOB_DY: f32 = 126.0;
pub const GEN_ENDING_DY: f32 = 192.0;
/// Width of the FOLLOW key, in the corner where the part plates have MUTE.
pub const FOLLOW_W: f32 = 96.0;
/// Width of the box a key row caption is engraved in.
#[cfg(test)]
pub const GEN_CAPTION_W: f32 = 120.0;

/// Font sizes (panel units) of the labels, so that tests can check they fit their keys.
pub const ROW_LABEL_SIZE: f32 = 9.0;
pub const RHYTHM_LABEL_SIZE: f32 = 8.5;
pub const MUTE_LABEL_SIZE: f32 = 12.0;
pub const FOLLOW_LABEL_SIZE: f32 = 9.0;
/// Size of the engraved knob names.
pub const KNOB_NAME_SIZE: f32 = 9.5;
/// Average width of an upper-case glyph of the proportional font, in em (generous).
pub const GLYPH_EM: f32 = 0.68;

/// Smallest share of its nominal size a label is shrunk to when it does not fit.
pub const MIN_SHRINK: f32 = 0.7;

/// Font size (panel units) for `text` that nominally has `size`: shrunk, but not below
/// [`MIN_SHRINK`], so that it fits `width` (estimated with [`GLYPH_EM`] per glyph).
pub fn shrink_to_fit(text: &str, size: f32, width: f32) -> f32 {
    let need = text.chars().count() as f32 * size * GLYPH_EM;
    if need <= width {
        size
    } else {
        (size * width / need).max(size * MIN_SHRINK)
    }
}

/// One half of the PORT/KAN field: caption, minus key, value, plus key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepRow {
    pub label: R,
    pub minus: R,
    pub value: R,
    pub plus: R,
}

/// The PORT/KAN field: two stepper rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortField {
    pub frame: R,
    pub port: StepRow,
    pub channel: StepRow,
}

/// What every plate shares: frame, title, MUTE, `N` knobs and the route field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlateFrame<const N: usize = 3> {
    pub plate: R,
    pub title: R,
    pub mute: R,
    pub knobs: [KnobSpot; N],
    /// Width of the value chip under a knob.
    pub chip_w: f32,
    pub route: PortField,
}

/// The area a knob occupies: name above the ring, ring, value chip below.
#[cfg(test)]
fn footprint(k: KnobSpot, chip_w: f32) -> R {
    let top = k.cy - 1.36 * k.r - 14.0;
    let bottom = k.cy + k.r + 13.0 + CHIP_H / 2.0;
    R::new(k.cx - chip_w / 2.0, top, chip_w, bottom - top)
}

/// A plate with knobs that carry a name above and a value chip below.
pub trait KnobPlate {
    fn knob_spot(&self, i: usize) -> KnobSpot;

    /// Where the knob captions go: (name anchor, value chip centre) for knob `i`.
    fn knob_caption_anchors(&self, i: usize) -> ((f32, f32), (f32, f32)) {
        let k = self.knob_spot(i);
        ((k.cx, k.cy - 1.36 * k.r - 9.0), (k.cx, k.cy + k.r + 13.0))
    }
}

impl<const N: usize> KnobPlate for PlateFrame<N> {
    fn knob_spot(&self, i: usize) -> KnobSpot {
        self.knobs[i]
    }
}

impl<const N: usize> PlateFrame<N> {
    #[cfg(test)]
    pub fn knob_footprint(&self, i: usize) -> R {
        footprint(self.knobs[i], self.chip_w)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadPlate {
    pub frame: PlateFrame,
    /// Chord type keys, in `ChordType::ALL` order.
    pub types: [R; 6],
    /// CLOSE, OPEN, WIDE.
    pub voicing: [R; 3],
    /// Smooth voice leading on/off.
    pub lead: R,
    /// Inversion cycle key.
    pub inversion: R,
    /// HOLD, bar, 1/2, 1/4, 1/8.
    pub rhythms: [R; 5],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BassPlate {
    pub frame: PlateFrame,
    /// Key of the song, chord root.
    pub triggers: [R; 2],
    pub accent: R,
    /// Root, root + octave, root + fifth, root + fifth + octave.
    pub notes: [R; 4],
    /// HOLD, bar, 1/2, 1/4, 1/8, 1/16, 1/8T, 1/16T.
    pub rhythms: [R; 8],
}

/// The ARP plate: four knobs (OCTAVES, RATCHET, GATE, VELOCITY) and two rows of keys.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArpPlate {
    pub frame: PlateFrame<4>,
    /// UP, DOWN, UP-DN, RANDOM, AKORD, 1-3-2-4 (see `logic_parts::arp_patterns`).
    pub patterns: [R; 6],
    /// 1/8, 1/16, 1/8T, 1/16T (see `logic_parts::ARP_RATES`).
    pub rhythms: [R; 4],
    pub accent: R,
    /// Cycle runs across chords (`ArpRestart::Free`) or restarts with each chord.
    pub restart: R,
    /// Random direction on every chord change.
    pub rnd_dir: R,
}

/// The GENERATOR plate: progression style, complexity, tension, phrase length, decoration density
/// and ending, plus the FOLLOW key of the Pad's chord types and the five decoration switches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeneratorPlate {
    pub plate: R,
    pub title: R,
    /// The Pad's chord types follow the generator: on/off.
    pub follow: R,
    /// Centres of the STYL and KONIEC captions.
    pub style_caption: (f32, f32),
    pub ending_caption: (f32, f32),
    pub decor_caption: (f32, f32),
    /// One key per entry of `logic::STYLES`.
    pub styles: [R; 3],
    /// COMPLEXITY, TENSION, PHRASE, DENSITY.
    pub knobs: [KnobSpot; 4],
    pub chip_w: f32,
    /// One key per entry of `logic::ENDINGS`.
    pub endings: [R; 4],
    /// SEC.DOM, BORROW, TRITONE, SLASH, PEDAL.
    pub decor: [R; 5],
}

impl KnobPlate for GeneratorPlate {
    fn knob_spot(&self, i: usize) -> KnobSpot {
        self.knobs[i]
    }
}

impl GeneratorPlate {
    #[cfg(test)]
    pub fn knob_footprint(&self, i: usize) -> R {
        footprint(self.knobs[i], self.chip_w)
    }

    fn new(x: f32, y: f32) -> Self {
        let (inner_x, inner_w) = (x + PAD_IN, PLATE_W - 2.0 * PAD_IN);
        let pitch = inner_w / 4.0;
        Self {
            plate: R::new(x, y, PLATE_W, LOWER_H),
            title: R::new(inner_x + 2.0, y + 8.0, 150.0, 22.0),
            follow: R::new(x + PLATE_W - PAD_IN - FOLLOW_W, y + 6.0, FOLLOW_W, 26.0),
            style_caption: (x + PLATE_W / 2.0, y + GEN_CAPTION_DY[0]),
            ending_caption: (x + PLATE_W / 2.0, y + GEN_CAPTION_DY[1]),
            decor_caption: (x + PLATE_W / 2.0, y + GEN_DECOR_CAPTION_DY),
            styles: row(inner_x, y + GEN_STYLE_DY, inner_w),
            knobs: std::array::from_fn(|i| KnobSpot {
                cx: inner_x + pitch / 2.0 + pitch * i as f32,
                cy: y + GEN_KNOB_DY,
                r: KNOB_R,
            }),
            chip_w: CHIP_W,
            endings: row(inner_x, y + GEN_ENDING_DY, inner_w),
            decor: row(inner_x, y + GEN_DECOR_DY, inner_w),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartsLayout {
    pub pad: PadPlate,
    pub bass: BassPlate,
    pub arp: ArpPlate,
    /// Under the PAD plate.
    pub generator: GeneratorPlate,
    /// Free strip along the bottom, kept for the MIDI CLOCK bar.
    pub clock_strip: R,
    pub divider_y: f32,
    /// Centre of the "HARMONIA" caption in the header band.
    pub harmony_caption: (f32, f32),
}

/// `N` equal keys side by side filling `total_w`.
fn row<const N: usize>(x: f32, y: f32, total_w: f32) -> [R; N] {
    let w = (total_w - KEY_GAP * (N as f32 - 1.0)) / N as f32;
    std::array::from_fn(|i| R::new(x + i as f32 * (w + KEY_GAP), y, w, ROW_H))
}

fn step_row(x: f32, y: f32) -> StepRow {
    let h = 22.0;
    StepRow {
        label: R::new(x, y, 26.0, h),
        minus: R::new(x + 27.0, y, 16.0, h),
        value: R::new(x + 44.0, y, 24.0, h),
        plus: R::new(x + 69.0, y, 16.0, h),
    }
}

/// Frame of a plate at (`x`, `y`), `h` high, with `N` knobs `pitch` apart whose value chips are `chip_w` wide.
fn frame<const N: usize>(x: f32, y: f32, h: f32, pitch: f32, chip_w: f32) -> PlateFrame<N> {
    let inner_x = x + PAD_IN;
    let port_w = 85.0;
    let port_x = x + PLATE_W - PAD_IN - port_w;
    let cy = y + KNOB_DY;
    PlateFrame {
        plate: R::new(x, y, PLATE_W, h),
        title: R::new(inner_x + 2.0, y + 8.0, 110.0, 22.0),
        mute: R::new(x + PLATE_W - PAD_IN - 76.0, y + 6.0, 76.0, 26.0),
        knobs: std::array::from_fn(|i| KnobSpot {
            cx: inner_x + pitch / 2.0 + pitch * i as f32,
            cy,
            r: KNOB_R,
        }),
        chip_w,
        route: PortField {
            frame: R::new(port_x, y + ROUTE_DY, port_w, 48.0),
            port: step_row(port_x, y + ROUTE_DY),
            channel: step_row(port_x, y + ROUTE_DY + 26.0),
        },
    }
}

impl PartsLayout {
    pub fn new() -> Self {
        let (pad_x, pad_y) = (RIGHT_X, COLUMN_TOP);
        let (bass_x, bass_y) = (LEFT_X, COLUMN_TOP);
        let (arp_x, arp_y) = (LEFT_X, LOWER_TOP);
        let rows = |x: f32, y: f32| {
            let inner_x = x + PAD_IN;
            let inner_w = PLATE_W - 2.0 * PAD_IN;
            ROW_DY.map(|dy| (inner_x, y + dy, inner_w))
        };
        let [(px, py0, pw), (_, py1, _), (_, py2, _)] = rows(pad_x, pad_y);
        let [(bx, by0, bw), (_, by1, _), (_, by2, _)] = rows(bass_x, bass_y);
        let voicing_lead_inv: [R; 5] = row(px, py1, pw);
        let (ax, aw) = (arp_x + PAD_IN, PLATE_W - 2.0 * PAD_IN);
        let arp_rhythm_row: [R; 6] = row(ax, arp_y + ARP_ROW_DY[1], aw);
        let arp_extra_row: [R; 3] = row(ax, arp_y + ARP_EXTRA_DY, aw);
        let triggers_accent: [R; 3] = row(bx, by0, bw);
        Self {
            pad: PadPlate {
                frame: frame(pad_x, pad_y, PLATE_H, KNOB_PITCH, CHIP_W),
                types: row(px, py0, pw),
                voicing: [
                    voicing_lead_inv[0],
                    voicing_lead_inv[1],
                    voicing_lead_inv[2],
                ],
                lead: voicing_lead_inv[3],
                inversion: voicing_lead_inv[4],
                rhythms: row(px, py2, pw),
            },
            bass: BassPlate {
                frame: frame(bass_x, bass_y, PLATE_H, KNOB_PITCH, CHIP_W),
                triggers: [triggers_accent[0], triggers_accent[1]],
                accent: triggers_accent[2],
                notes: row(bx, by1, bw),
                rhythms: row(bx, by2, bw),
            },
            arp: ArpPlate {
                frame: frame(arp_x, arp_y, LOWER_H, ARP_KNOB_PITCH, ARP_CHIP_W),
                patterns: row(ax, arp_y + ARP_ROW_DY[0], aw),
                rhythms: [
                    arp_rhythm_row[0],
                    arp_rhythm_row[1],
                    arp_rhythm_row[2],
                    arp_rhythm_row[3],
                ],
                accent: arp_rhythm_row[4],
                restart: arp_rhythm_row[5],
                rnd_dir: arp_extra_row[0],
            },
            generator: GeneratorPlate::new(pad_x, LOWER_TOP),
            clock_strip: R::new(
                CLOCK_MARGIN,
                CLOCK_TOP,
                crate::panel::BASE_W - 2.0 * CLOCK_MARGIN,
                CLOCK_H,
            ),
            divider_y: DIVIDER_Y,
            harmony_caption: (crate::panel::BASE_W / 2.0, 24.0),
        }
    }
}

impl Default for PartsLayout {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{
        fit, short_chord_type_label, Layout, BASE_H, BASE_W, MAIN_W, MAIN_X, MIN_WINDOW,
    };
    use impro_core::{ChordType, Voicing};
    use impro_model::i18n::Msg;
    use impro_model::logic_parts::{
        arp_pattern_label, arp_patterns, bass_notes_label, inversion_label, rate_label,
        trigger_label, voicing_label, ARP_RATES, BASS_NOTE_SETS, BASS_RHYTHMS, INVERSIONS,
        PAD_RHYTHMS,
    };

    /// Every control of a plate with a name; the plate itself is not among them.
    fn controls<const N: usize>(f: &PlateFrame<N>, keys: &[(&'static str, R)]) -> Vec<(String, R)> {
        let mut v: Vec<(String, R)> = vec![
            ("title".into(), f.title),
            ("mute".into(), f.mute),
            ("route".into(), f.route.frame),
        ];
        for i in 0..N {
            v.push((format!("knob{i}"), f.knob_footprint(i)));
        }
        for (name, r) in [("port", f.route.port), ("channel", f.route.channel)] {
            v.push((format!("{name}.label"), r.label));
            v.push((format!("{name}.minus"), r.minus));
            v.push((format!("{name}.value"), r.value));
            v.push((format!("{name}.plus"), r.plus));
        }
        v.extend(keys.iter().map(|(n, r)| ((*n).to_string(), *r)));
        v
    }

    fn pad_keys(p: &PadPlate) -> Vec<(&'static str, R)> {
        let mut v = Vec::new();
        v.extend(p.types.iter().map(|r| ("type", *r)));
        v.extend(p.voicing.iter().map(|r| ("voicing", *r)));
        v.push(("lead", p.lead));
        v.push(("inversion", p.inversion));
        v.extend(p.rhythms.iter().map(|r| ("rhythm", *r)));
        v
    }

    fn bass_keys(b: &BassPlate) -> Vec<(&'static str, R)> {
        let mut v = Vec::new();
        v.extend(b.triggers.iter().map(|r| ("trigger", *r)));
        v.push(("accent", b.accent));
        v.extend(b.notes.iter().map(|r| ("notes", *r)));
        v.extend(b.rhythms.iter().map(|r| ("rhythm", *r)));
        v
    }

    fn arp_keys(a: &ArpPlate) -> Vec<(&'static str, R)> {
        let mut v = Vec::new();
        v.extend(a.patterns.iter().map(|r| ("pattern", *r)));
        v.extend(a.rhythms.iter().map(|r| ("rhythm", *r)));
        v.push(("accent", a.accent));
        v.push(("restart", a.restart));
        v.push(("rnd_dir", a.rnd_dir));
        v
    }

    /// (name, plate, controls) of every plate.
    type Named = (&'static str, R, Vec<(String, R)>);

    /// Every control of the GENERATOR plate with a name (the captions as boxes of their text).
    fn generator_controls(g: &GeneratorPlate) -> Vec<(String, R)> {
        let caption =
            |c: (f32, f32)| R::new(c.0 - GEN_CAPTION_W / 2.0, c.1 - 5.0, GEN_CAPTION_W, 10.0);
        let mut v: Vec<(String, R)> = vec![
            ("title".into(), g.title),
            ("follow".into(), g.follow),
            ("style.label".into(), caption(g.style_caption)),
            ("ending.label".into(), caption(g.ending_caption)),
        ];
        v.extend(g.styles.iter().map(|r| ("style".to_string(), *r)));
        v.extend(g.endings.iter().map(|r| ("ending".to_string(), *r)));
        v.push(("decor.label".into(), caption(g.decor_caption)));
        v.extend(g.decor.iter().map(|r| ("decor".to_string(), *r)));
        for i in 0..4 {
            v.push((format!("knob{i}"), g.knob_footprint(i)));
        }
        v
    }

    fn plates(l: &PartsLayout) -> [Named; 4] {
        [
            (
                "generator",
                l.generator.plate,
                generator_controls(&l.generator),
            ),
            (
                "pad",
                l.pad.frame.plate,
                controls(&l.pad.frame, &pad_keys(&l.pad)),
            ),
            (
                "bass",
                l.bass.frame.plate,
                controls(&l.bass.frame, &bass_keys(&l.bass)),
            ),
            (
                "arp",
                l.arp.frame.plate,
                controls(&l.arp.frame, &arp_keys(&l.arp)),
            ),
        ]
    }

    fn canvas() -> R {
        R::new(0.0, 0.0, BASE_W, BASE_H)
    }

    /// The chassis face inside its rounded edge.
    fn chassis_body() -> R {
        R::new(6.0, 6.0, BASE_W - 12.0, BASE_H - 12.0)
    }

    /// Bounding box of everything of the main screen section that is drawn.
    fn main_section(h: &Layout) -> R {
        let all = h.plates.iter().copied().chain([
            h.display_bezel,
            h.pads_area,
            h.start,
            h.apply,
            h.panic,
            h.random,
        ]);
        let (x0, x1) = all.clone().fold((f32::MAX, f32::MIN), |(a, b), r| {
            (a.min(r.x), b.max(r.right()))
        });
        let (y0, y1) = all.fold((f32::MAX, f32::MIN), |(a, b), r| {
            (a.min(r.y), b.max(r.bottom()))
        });
        R::new(x0, y0, x1 - x0, y1 - y0)
    }

    #[test]
    fn bass_over_arp_on_the_left_and_pad_over_the_slot_on_the_right() {
        let l = PartsLayout::new();
        let (bass, arp) = (l.bass.frame.plate, l.arp.frame.plate);
        let (pad, slot) = (l.pad.frame.plate, l.generator.plate);
        for r in [bass, arp, pad, slot] {
            assert!(
                canvas().contains(&r) && chassis_body().contains(&r),
                "{r:?}"
            );
            assert_eq!(r.w, PLATE_W);
        }
        for r in [bass, pad] {
            assert_eq!(r.h, PLATE_H);
        }
        for r in [arp, slot] {
            assert_eq!(r.h, LOWER_H);
        }
        assert_eq!((bass.x, arp.x), (LEFT_X, LEFT_X));
        assert_eq!((pad.x, slot.x), (RIGHT_X, RIGHT_X));
        assert_eq!((bass.y, pad.y), (COLUMN_TOP, COLUMN_TOP));
        assert!((arp.y - bass.bottom() - PLATE_GAP).abs() < 1e-3);
        assert!((slot.y - pad.bottom() - PLATE_GAP).abs() < 1e-3);
        assert_eq!(
            arp.bottom(),
            slot.bottom(),
            "the columns have the same height"
        );
        assert!(
            (bass.x - (BASE_W - pad.right())).abs() < 1e-3,
            "the columns are symmetric"
        );
    }

    #[test]
    fn main_screen_sits_between_the_columns_and_the_reserved_areas_are_disjoint() {
        let l = PartsLayout::new();
        let h = Layout::new();
        let main = main_section(&h);
        assert!((main.x - MAIN_X).abs() < 1e-3 && (main.w - MAIN_W).abs() < 1e-3);
        assert!(
            (main.x - (BASE_W - main.right())).abs() < 1e-3,
            "the screen is centred"
        );
        assert!((main.x - l.bass.frame.plate.right() - COLUMN_GAP).abs() < 1e-3);
        assert!((l.pad.frame.plate.x - main.right() - COLUMN_GAP).abs() < 1e-3);
        assert!(
            (main.y - COLUMN_TOP).abs() <= 2.5,
            "the columns start with the screen"
        );
        let boxes = [
            ("main", main),
            ("bass", l.bass.frame.plate),
            ("arp", l.arp.frame.plate),
            ("pad", l.pad.frame.plate),
            ("slot", l.generator.plate),
            ("clock", l.clock_strip),
            ("header", h.header),
        ];
        for (i, (na, a)) in boxes.iter().enumerate() {
            assert!(canvas().contains(a), "{na}");
            for (nb, b) in &boxes[i + 1..] {
                assert!(!a.overlaps(b), "{na} overlaps {nb}: {a:?} {b:?}");
            }
        }
        // key shadows of the screen end above the hairline over the clock strip
        let lowest = h
            .plates
            .iter()
            .chain([&h.start, &h.apply, &h.panic, &h.random])
            .map(|p| p.bottom())
            .fold(0.0, f32::max);
        assert!(lowest + 3.0 < DIVIDER_Y, "{lowest}");
        let columns_bottom = l.arp.frame.plate.bottom().max(l.generator.plate.bottom());
        assert!(columns_bottom + 4.0 < DIVIDER_Y);
        assert!(DIVIDER_Y + 4.0 < l.clock_strip.y);
        assert!(
            (columns_bottom - main.bottom()).abs() < 8.0,
            "columns end where the screen ends"
        );
    }

    #[test]
    fn clock_strip_spans_the_width_and_clears_the_chassis_screws() {
        let l = PartsLayout::new();
        let strip = l.clock_strip;
        assert!(canvas().contains(&strip) && chassis_body().contains(&strip));
        assert!(strip.bottom() <= BASE_H - 10.0);
        assert!((strip.x - (BASE_W - strip.right())).abs() < 1e-3, "centred");
        assert!(strip.w > BASE_W * 0.9);
        for (cx, cy) in [(22.0, BASE_H - 22.0), (BASE_W - 22.0, BASE_H - 22.0)] {
            let screw = R::new(cx - 5.0, cy - 5.0, 10.0, 10.0);
            assert!(!screw.overlaps(&strip));
            for r in [
                l.bass.frame.plate,
                l.arp.frame.plate,
                l.pad.frame.plate,
                l.generator.plate,
            ] {
                assert!(!screw.overlaps(&r));
            }
        }
    }

    #[test]
    fn generator_holds_decor_switches_and_four_knobs() {
        let g = PartsLayout::new().generator;
        assert_eq!(g.knobs.len(), 4);
        assert!(g.knobs.windows(2).all(|w| w[0].cy == w[1].cy));
        assert!(g.decor_caption.1 + 5.0 < g.decor[0].y);
        assert!(g.endings[0].bottom() < g.decor_caption.1 - 5.0);
        assert!(g.decor.windows(2).all(|w| w[0].y == w[1].y));
        for sw in &g.decor {
            assert!(sw.w >= 50.0 && g.plate.contains(sw));
            assert!(sw.bottom() + 4.0 <= g.plate.bottom());
        }
        assert!(
            g.chip_w <= g.knobs[1].cx - g.knobs[0].cx,
            "chips do not touch"
        );
    }

    #[test]
    fn arp_rnd_dir_key_sits_in_a_third_row_of_the_plate() {
        let a = PartsLayout::new().arp;
        assert!(a.rnd_dir.y > a.rhythms[0].bottom());
        assert!(a.frame.plate.contains(&a.rnd_dir));
        assert!(a.rnd_dir.bottom() + 4.0 <= a.frame.plate.bottom());
        assert!((a.rnd_dir.x - (a.frame.plate.x + PAD_IN)).abs() < 1e-3);
        assert!(a.rnd_dir.w > 90.0);
    }

    #[test]
    fn canvas_is_wider_than_tall() {
        const { assert!(BASE_W > 2.0 * BASE_H) };
        const { assert!(BASE_W < 1600.0 && BASE_H < 720.0) };
        assert_eq!(BASE_H, 660.0);
        assert_eq!(MAIN_X, LEFT_X + PLATE_W + COLUMN_GAP);
        assert_eq!(BASE_W, 2.0 * MAIN_X + MAIN_W);
        const { assert!(DIVIDER_Y < CLOCK_TOP) };
    }

    #[test]
    fn every_control_fits_its_plate_and_none_overlap() {
        let l = PartsLayout::new();
        for (name, plate, all) in plates(&l) {
            // side margin PAD_IN, at least 4 units (key shadow included) at the bottom
            let inner = R::new(
                plate.x + PAD_IN - 1.0,
                plate.y,
                plate.w - 2.0 * (PAD_IN - 1.0),
                plate.h - 4.0,
            );
            for (cname, r) in &all {
                assert!(r.w > 0.0 && r.h > 0.0, "{name} {cname} has no size");
                assert!(plate.contains(r), "{name} {cname} leaves the plate: {r:?}");
                assert!(
                    inner.contains(r)
                        || cname.starts_with("title")
                        || cname.starts_with("mute")
                        || cname.starts_with("knob"),
                    "{name} {cname} is outside the margin: {r:?}"
                );
            }
            for (i, (na, a)) in all.iter().enumerate() {
                for (nb, b) in &all[i + 1..] {
                    // the port frame holds its stepper rows
                    if (na == "route" && nb.starts_with("port"))
                        || (na == "route" && nb.starts_with("channel"))
                    {
                        assert!(a.contains(b), "{name}: {nb} outside the route field");
                        continue;
                    }
                    assert!(!a.overlaps(b), "{name}: {na} overlaps {nb}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn keys_are_at_least_a_finger_wide_at_the_smallest_window() {
        let l = PartsLayout::new();
        let scale = fit(MIN_WINDOW[0], MIN_WINDOW[1]).scale;
        assert!(
            scale > 0.6,
            "minimum window keeps the plates readable: {scale}"
        );
        for (name, _, all) in plates(&l) {
            for (cname, r) in all {
                let (w, h) = (r.w * scale, r.h * scale);
                if cname.contains("minus") || cname.contains("plus") {
                    assert!(w >= 10.0 && h >= 14.0, "{name} {cname}: {w}x{h} px");
                } else if cname.contains("label") || cname == "route" || cname == "title" {
                } else if cname.ends_with(".value") {
                    assert!(w >= 14.0 && h >= 14.0, "{name} {cname}: {w}x{h} px");
                } else if !cname.starts_with("knob") {
                    assert!(w >= 22.0 && h >= 15.0, "{name} {cname}: {w}x{h} px");
                }
            }
        }
        let min_window = R::new(0.0, 0.0, MIN_WINDOW[0], MIN_WINDOW[1]);
        let f = fit(MIN_WINDOW[0], MIN_WINDOW[1]);
        for plate in [
            l.pad.frame.plate,
            l.bass.frame.plate,
            l.arp.frame.plate,
            l.generator.plate,
            l.clock_strip,
        ] {
            assert!(min_window.contains(&f.rect(plate)), "{plate:?}");
        }
    }

    fn fits(label: &str, size: f32, key: &R) -> bool {
        let size = shrink_to_fit(label, size, key.w - 4.0);
        label.chars().count() as f32 * size * GLYPH_EM <= key.w - 4.0
    }

    #[test]
    fn labels_fit_their_keys() {
        for lang in [impro_model::i18n::Lang::Pl, impro_model::i18n::Lang::En] {
            impro_model::i18n::set_lang(lang);
            let l = PartsLayout::new();
            for (ty, key) in ChordType::ALL.iter().zip(&l.pad.types) {
                let label = short_chord_type_label(*ty);
                assert!(fits(label, ROW_LABEL_SIZE, key), "{label}");
            }
            for (v, key) in Voicing::ALL.iter().zip(&l.pad.voicing) {
                assert!(fits(voicing_label(*v), ROW_LABEL_SIZE, key));
            }
            for inv in INVERSIONS {
                assert!(fits(
                    &inversion_label(inv),
                    ROW_LABEL_SIZE,
                    &l.pad.inversion
                ));
            }
            assert!(fits(Msg::Smooth.t(), ROW_LABEL_SIZE, &l.pad.lead));
            assert_eq!(PAD_RHYTHMS.len(), l.pad.rhythms.len());
            for (r, key) in PAD_RHYTHMS.iter().zip(&l.pad.rhythms) {
                assert!(fits(r.label(), RHYTHM_LABEL_SIZE, key), "{}", r.label());
            }
            assert_eq!(BASS_RHYTHMS.len(), l.bass.rhythms.len());
            for (r, key) in BASS_RHYTHMS.iter().zip(&l.bass.rhythms) {
                assert!(fits(r.label(), RHYTHM_LABEL_SIZE, key), "{}", r.label());
            }
            assert_eq!(BASS_NOTE_SETS.len(), l.bass.notes.len());
            for (n, key) in BASS_NOTE_SETS.iter().zip(&l.bass.notes) {
                assert!(fits(bass_notes_label(*n), ROW_LABEL_SIZE, key));
            }
            let triggers = [
                trigger_label(impro_core::BassTrigger::Root),
                trigger_label(impro_core::BassTrigger::Chord),
            ];
            for (t, key) in triggers.iter().zip(&l.bass.triggers) {
                assert!(fits(t, ROW_LABEL_SIZE, key), "{t}");
            }
            assert!(fits(Msg::Accent.t(), ROW_LABEL_SIZE, &l.bass.accent));
            for (mute, route) in [
                (l.pad.frame.mute, l.pad.frame.route),
                (l.bass.frame.mute, l.bass.frame.route),
                (l.arp.frame.mute, l.arp.frame.route),
            ] {
                assert!(fits(
                    "MUTE",
                    MUTE_LABEL_SIZE,
                    &R::new(0.0, 0.0, mute.w - 22.0, 1.0)
                ));
                assert!(route.port.value.w >= 20.0, "two-digit value fits");
            }
        }
    }

    #[test]
    fn arp_labels_fit_their_keys_and_the_knob_names_their_chips() {
        for lang in [impro_model::i18n::Lang::Pl, impro_model::i18n::Lang::En] {
            impro_model::i18n::set_lang(lang);
            let l = PartsLayout::new();
            let patterns = arp_patterns();
            assert_eq!(patterns.len(), l.arp.patterns.len());
            for (p, key) in patterns.iter().zip(&l.arp.patterns) {
                let label = arp_pattern_label(*p);
                assert!(fits(label, ROW_LABEL_SIZE, key), "{label}");
            }
            assert_eq!(ARP_RATES.len(), l.arp.rhythms.len());
            for (r, key) in ARP_RATES.iter().zip(&l.arp.rhythms) {
                let label = rate_label(*r);
                assert!(fits(label, RHYTHM_LABEL_SIZE, key), "{label}");
            }
            assert!(fits(Msg::Accent.t(), ROW_LABEL_SIZE, &l.arp.accent));
            assert!(fits(Msg::Continuous.t(), ROW_LABEL_SIZE, &l.arp.restart));
            // knob names (9.5 units, proportional) and the widest chip text ("OKT. 4", "100%")
            let chip = R::new(0.0, 0.0, l.arp.frame.chip_w, 1.0);
            for name in [Msg::Octaves.t(), "RATCHET", "GATE", "VELOCITY"] {
                assert!(fits(name, 9.5, &chip), "{name}");
            }
            for value in ["x4", "95%", "127", &format!("4 {}", Msg::OctAbbrev.t())] {
                assert!(fits(value, CHIP_H - 3.0, &chip), "{value}");
            }
            assert!(l.arp.frame.chip_w <= ARP_KNOB_PITCH, "chips do not touch");
        }
    }

    #[test]
    fn pad_and_bass_plates_have_the_same_inner_layout() {
        let l = PartsLayout::new();
        let (pad, bass) = (l.pad.frame.plate, l.bass.frame.plate);
        let rel = |plate: R, r: R| R::new(r.x - plate.x, r.y - plate.y, r.w, r.h);
        let (pf, bf) = (&l.pad.frame, &l.bass.frame);
        assert_eq!(rel(pad, pf.mute), rel(bass, bf.mute));
        assert_eq!(rel(pad, pf.title), rel(bass, bf.title));
        assert_eq!(rel(pad, pf.route.frame), rel(bass, bf.route.frame));
        for i in 0..3 {
            assert_eq!(pf.knobs[i].cy - pad.y, bf.knobs[i].cy - bass.y);
            assert!((pf.knobs[i].cx - pad.x - (bf.knobs[i].cx - bass.x)).abs() < 1e-3);
        }
        assert_eq!(l.pad.types[0].y - pad.y, l.bass.triggers[0].y - bass.y);
        assert_eq!(l.pad.rhythms[0].y - pad.y, l.bass.rhythms[0].y - bass.y);
        assert_eq!(l.pad.types[0].x - pad.x, l.bass.triggers[0].x - bass.x);
    }

    #[test]
    fn rows_fill_the_plate_width_evenly() {
        let l = PartsLayout::new();
        let first = l.pad.types[0].x;
        assert!((first - (l.pad.frame.plate.x + PAD_IN)).abs() < 1e-3);
        let arp_second_row: Vec<R> = l
            .arp
            .rhythms
            .iter()
            .copied()
            .chain([l.arp.accent, l.arp.restart])
            .collect();
        for keys in [
            l.pad.types.to_vec(),
            l.pad.rhythms.to_vec(),
            l.bass.rhythms.to_vec(),
            l.bass.notes.to_vec(),
            l.arp.patterns.to_vec(),
            arp_second_row,
            l.generator.styles.to_vec(),
            l.generator.endings.to_vec(),
        ] {
            let plate = [
                l.pad.frame.plate,
                l.bass.frame.plate,
                l.arp.frame.plate,
                l.generator.plate,
            ]
            .into_iter()
            .find(|p| p.contains(&keys[0]))
            .expect("keys sit on a plate");
            let last = keys.last().unwrap();
            assert!((last.right() - (plate.right() - PAD_IN)).abs() < 1e-3);
            assert!(keys
                .windows(2)
                .all(|w| (w[1].x - w[0].right() - KEY_GAP).abs() < 1e-3));
        }
    }

    #[test]
    fn knob_anchors_stay_inside_the_footprint() {
        fn check(f: &impl KnobPlate, n: usize, footprint: impl Fn(usize) -> R) {
            for i in 0..n {
                let fp = footprint(i);
                let ((nx, ny), (cx, cy)) = f.knob_caption_anchors(i);
                assert!(fp.x <= nx && nx <= fp.right() && fp.y <= ny && ny <= fp.bottom());
                assert!(fp.x <= cx && cx <= fp.right() && fp.y <= cy && cy <= fp.bottom());
                assert!(ny < f.knob_spot(i).cy && cy > f.knob_spot(i).cy);
            }
        }
        let l = PartsLayout::new();
        check(&l.pad.frame, 3, |i| l.pad.frame.knob_footprint(i));
        check(&l.bass.frame, 3, |i| l.bass.frame.knob_footprint(i));
        check(&l.arp.frame, 4, |i| l.arp.frame.knob_footprint(i));
        check(&l.generator, 4, |i| l.generator.knob_footprint(i));
    }

    #[test]
    fn arp_plate_has_the_same_title_mute_and_route_slots_as_the_other_plates() {
        let l = PartsLayout::new();
        let (dx, dy) = (
            l.arp.frame.plate.x - l.pad.frame.plate.x,
            l.arp.frame.plate.y - l.pad.frame.plate.y,
        );
        let moved = |r: R| R::new(r.x + dx, r.y + dy, r.w, r.h);
        assert_eq!(moved(l.pad.frame.title), l.arp.frame.title);
        assert_eq!(moved(l.pad.frame.mute), l.arp.frame.mute);
        assert_eq!(moved(l.pad.frame.route.frame), l.arp.frame.route.frame);
        assert_eq!(l.arp.frame.knobs.len(), 4);
        assert!(l
            .arp
            .frame
            .knobs
            .windows(2)
            .all(|w| (w[1].cx - w[0].cx - ARP_KNOB_PITCH).abs() < 1e-3 && w[0].cy == w[1].cy));
        let last = l.arp.frame.knob_footprint(3);
        assert!(
            last.right() < l.arp.frame.route.frame.x,
            "knobs clear of PORT/KAN"
        );
    }

    #[test]
    fn generator_labels_fit_their_keys_and_the_knob_names_their_chips() {
        for lang in [impro_model::i18n::Lang::Pl, impro_model::i18n::Lang::En] {
            impro_model::i18n::set_lang(lang);
            use impro_model::logic::{ENDINGS, STYLES};
            let g = PartsLayout::new().generator;
            assert_eq!(STYLES.len(), g.styles.len());
            for (style, key) in STYLES.iter().zip(&g.styles) {
                let label = impro_model::logic::style_label(*style).to_uppercase();
                assert!(fits(&label, ROW_LABEL_SIZE, key), "{label}");
            }
            assert_eq!(ENDINGS.len(), g.endings.len());
            for (ending, key) in ENDINGS.iter().zip(&g.endings) {
                let label = impro_model::logic::ending_label(*ending).to_uppercase();
                assert!(fits(&label, ROW_LABEL_SIZE, key), "{label}");
            }
            // the label sits right of the LED, so it has less room than a key without one
            for label in [
                Msg::DecoSecDom,
                Msg::DecoBorrow,
                Msg::DecoTritone,
                Msg::DecoSlash,
                Msg::DecoPedal,
            ] {
                let beside_led = R::new(0.0, 0.0, g.decor[0].w - 18.0, 1.0);
                assert!(fits(label.t(), FOLLOW_LABEL_SIZE, &beside_led), "{label:?}");
            }
            let beside_led = R::new(0.0, 0.0, g.follow.w - 18.0, 1.0);
            assert!(fits("PAD FOLLOW", FOLLOW_LABEL_SIZE, &beside_led));
            let chip = R::new(0.0, 0.0, g.chip_w, 1.0);
            for name in [
                Msg::Complexity.t(),
                Msg::Tension.t(),
                Msg::Phrase.t(),
                Msg::DecoAmount.t(),
            ] {
                assert!(fits(name, KNOB_NAME_SIZE, &chip), "{name}");
            }
            for value in ["10/10", &format!("8 {}", Msg::BarsAbbrev.t())] {
                assert!(fits(value, CHIP_H - 3.0, &chip), "{value}");
            }
            let caption = R::new(0.0, 0.0, GEN_CAPTION_W, 1.0);
            for text in [Msg::ProgressionStyle.t(), Msg::PhraseEnding.t()] {
                assert!(fits(text, 10.0, &caption), "{text}");
            }
            // the DEKORACJE caption is centred over the whole row of switches
            let row = R::new(0.0, 0.0, PLATE_W - 2.0 * PAD_IN, 1.0);
            assert!(fits(Msg::DecoTitle.t(), 10.0, &row));
            assert!(
                g.chip_w <= g.knobs[1].cx - g.knobs[0].cx,
                "chips do not touch"
            );
        }
    }

    #[test]
    fn generator_plate_shares_the_title_and_corner_slots_of_the_part_plates() {
        let l = PartsLayout::new();
        let (g, pad) = (l.generator, l.pad.frame);
        let (dx, dy) = (g.plate.x - pad.plate.x, g.plate.y - pad.plate.y);
        assert_eq!((g.title.x - dx, g.title.y - dy), (pad.title.x, pad.title.y));
        assert_eq!(g.follow.y - dy, pad.mute.y);
        assert_eq!(g.follow.right() - dx, pad.mute.right());
        assert_eq!(g.follow.h, pad.mute.h);
        assert!(
            g.title.right() < g.follow.x,
            "title and FOLLOW share a line"
        );
        assert!(g.knobs.windows(2).all(|w| w[0].cy == w[1].cy));
        assert!(g.knobs.windows(2).all(|w| w[1].cx > w[0].cx));
        // top to bottom: FOLLOW row, STYL, knobs, KONIEC
        assert!(g.follow.bottom() < g.style_caption.1 - 5.0);
        assert!(g.style_caption.1 + 5.0 < g.styles[0].y);
        assert!(g.styles[0].bottom() < g.knob_footprint(0).y);
        assert!(g.knob_footprint(0).bottom() < g.ending_caption.1 - 5.0);
        assert!(g.ending_caption.1 + 5.0 < g.endings[0].y);
    }

    #[test]
    fn header_caption_is_clear_of_the_title_and_midi_indicator() {
        let l = PartsLayout::new();
        let (x, y) = l.harmony_caption;
        assert!(y < Layout::new().header.bottom());
        assert!(x > 300.0 && x < BASE_W - 200.0);
    }
}
