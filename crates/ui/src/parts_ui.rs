//! The PAD, BASS, ARP and GENERATOR plates: paints the controls of `panel_parts` and applies what the user does
//! to the setup. Structural edits (chord type, rhythm, ...) wait in the accept modes with the
//! rest of the setup; mute, route, velocity and gate act at once (see `logic_parts`).

use egui::Id;
use impro_core::{ArpRestart, BassTrigger, ChordType, Lead, Voicing, OCTAVES, RATCHETS};
use impro_engine::PartId;

use crate::front::{Draw, UiAction};
use crate::panel::{blink, norm, short_chord_type_label, StepAccumulator, R};
use crate::panel_parts::{
    KnobPlate, PortField, FOLLOW_LABEL_SIZE, MUTE_LABEL_SIZE, RHYTHM_LABEL_SIZE, ROW_LABEL_SIZE,
};
use crate::widgets::{Btn, Gfx, KnobOut, LedPos, Ring};
use impro_model::i18n::{self, Msg};
use impro_model::logic::{
    ending_label, style_label, DecoSwitch, GenKnob, ENDINGS, SLIDER_MAX, STYLES,
};
use impro_model::logic_parts::{
    arp_pattern_label, arp_patterns, bass_notes_label, channel_text, inversion_label,
    next_inversion, note_name, port_text, rate_label, trigger_label, voicing_label, ArpParams,
    BassParams, PadParams, RouteField, ARP_RATES, BASS_NOTE_SETS, BASS_OCTAVE_MAX, BASS_OCTAVE_MIN,
    BASS_RHYTHMS, GATE_MAX, GATE_MIN, PAD_RHYTHMS, POSITION_MAX, POSITION_MIN,
};
use impro_model::pending::{choice_led, Led, Pending, BLINK_PERIOD};

/// A key of a part plate with its LED level, tip and label size.
struct Key<'a> {
    id: Id,
    rect: R,
    label: &'a str,
    size: f32,
    led: f32,
    tip: &'a str,
    /// MIDI learn target key.
    learn: Option<&'static str>,
}

/// Lamp of an on/off key: it blinks while the change waits.
fn toggle_led(g: &Gfx, on: bool, waiting: bool) -> f32 {
    if waiting {
        Draw::level(g, Led::Blink)
    } else {
        f32::from(u8::from(on))
    }
}

fn key(ui: &mut egui::Ui, g: &Gfx, k: Key) -> bool {
    key_enabled(ui, g, k, true)
}

/// A key that can be dimmed: it neither lights nor reacts while `enabled` is false.
fn key_enabled(ui: &mut egui::Ui, g: &Gfx, k: Key, enabled: bool) -> bool {
    let b = Btn {
        label: k.label,
        label_size: k.size,
        led: if enabled { k.led } else { 0.0 },
        led_color: g.pal.amber,
        led_pos: LedPos::Top,
        enabled,
    };
    g.button_k(ui, k.id, k.rect, &b, k.learn)
        .on_hover_text(g.learn_tip(k.learn, k.tip))
        .clicked()
}

fn mute_key(
    ui: &mut egui::Ui,
    g: &Gfx,
    (id, rect, learn): (Id, R, &'static str),
    muted: bool,
) -> bool {
    let b = Btn {
        label: "MUTE",
        label_size: MUTE_LABEL_SIZE,
        led: f32::from(u8::from(muted)),
        led_color: g.pal.red,
        led_pos: LedPos::Left,
        enabled: true,
    };
    g.button_k(ui, id, rect, &b, Some(learn))
        .on_hover_text(g.learn_tip(Some(learn), Msg::TipMute.t()))
        .clicked()
}

/// MIDI learn target of a CH stepper; PORT is configuration and stays unmappable.
fn channel_key(part: PartId, field: RouteField) -> Option<&'static str> {
    match (field, part) {
        (RouteField::Port, _) => None,
        (RouteField::Channel, PartId::Pad) => Some("pad.channel"),
        (RouteField::Channel, PartId::Bass) => Some("bass.channel"),
        (RouteField::Channel, PartId::Arp) => Some("arp.channel"),
    }
}

/// One knob of a plate: ring, caption and the steps the user turned.
struct Knob<'a> {
    id: &'static str,
    index: usize,
    name: &'a str,
    value: String,
    ring: Ring,
    px_per_step: f32,
    tip: &'a str,
    /// MIDI learn target key.
    learn: Option<&'static str>,
}

fn knob(ui: &mut egui::Ui, g: &Gfx, frame: &impl KnobPlate, k: Knob) -> KnobOut {
    let out = g.knob_k(
        ui,
        Id::unique(k.id),
        frame.knob_spot(k.index),
        &k.ring,
        k.px_per_step,
        k.tip,
        k.learn,
    );
    let (name, chip) = frame.knob_caption_anchors(k.index);
    g.part_knob_caption(name, chip, k.name, &k.value);
    out
}

impl Draw<'_> {
    /// A waiting ring alternates between the value picked and the value that plays.
    fn show_new(g: &Gfx, pend: &Pending) -> bool {
        !pend.waiting || blink(g.time, BLINK_PERIOD)
    }

    fn route_field(&mut self, ui: &mut egui::Ui, g: &Gfx, part: PartId, field: &PortField) {
        let route = self.setup.route_of(part);
        let rows = [
            (
                field.port,
                RouteField::Port,
                "PORT",
                "PORT",
                port_text(route),
            ),
            (
                field.channel,
                RouteField::Channel,
                "CH",
                Msg::Channel.t(),
                channel_text(route),
            ),
        ];
        for (row, which, id_name, name, text) in rows {
            g.step_value(row.label, row.value, name, &text);
            for (rect, label, delta) in [(row.minus, "-", -1), (row.plus, "+", 1)] {
                let id = Id::unique(("route", part, id_name, delta));
                if g.step_key_k(ui, id, rect, label, true, channel_key(part, which))
                    .on_hover_text(g.learn_tip(
                        channel_key(part, which),
                        &i18n::route_tip(i18n::lang(), name, label),
                    ))
                    .clicked()
                {
                    let stepped = self.setup.step_route(part, which, delta);
                    self.actions.push(UiAction::RouteStepped(stepped));
                }
            }
        }
    }

    pub(crate) fn pad_plate(&mut self, ui: &mut egui::Ui, g: &Gfx, pend: &Pending) {
        let plate = self.parts_layout.pad;
        let f = plate.frame;
        let active: Option<PadParams> = self.active.map(|s| s.pad);
        let show_new = Self::show_new(g, pend);
        let default = PadParams::default();
        g.plate(f.plate);
        g.plate_title(f.title, "PAD");
        if mute_key(
            ui,
            g,
            (Id::unique("pad_mute"), f.mute, "pad.mute"),
            self.setup.pad.muted,
        ) {
            self.setup.pad.muted = !self.setup.pad.muted;
        }

        let pad = self.setup.pad;
        let shown = |waiting: bool| waiting && !show_new;
        let voices = if shown(pend.pad.voices) {
            active.map_or(pad.voices, |a| a.voices)
        } else {
            pad.voices
        };
        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "pad_voices",
                learn: Some("pad.voices"),
                index: 0,
                name: Msg::Voices.t(),
                value: pad.voices.to_string(),
                ring: Ring::Range(norm(voices as f64, 1.0, 8.0)),
                px_per_step: 14.0,
                tip: Msg::TipVoices.t(),
            },
        );
        if out.reset {
            self.setup.pad.voices = default.voices;
        } else if out.steps != 0 {
            self.setup.pad.step_voices(out.steps);
        }

        let position = if shown(pend.pad.position) {
            active.map_or(pad.position, |a| a.position)
        } else {
            pad.position
        };
        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "pad_position",
                learn: Some("pad.position"),
                index: 1,
                name: Msg::Position.t(),
                value: note_name(pad.position),
                ring: Ring::Range(norm(
                    f64::from(position),
                    f64::from(POSITION_MIN),
                    f64::from(POSITION_MAX),
                )),
                px_per_step: 5.0,
                tip: Msg::TipPosition.t(),
            },
        );
        if out.reset {
            self.setup.pad.position = default.position;
        } else if out.steps != 0 {
            self.setup.pad.step_position(out.steps);
        }

        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "pad_velocity",
                learn: Some("pad.velocity"),
                index: 2,
                name: "VELOCITY",
                value: pad.velocity.to_string(),
                ring: Ring::Range(norm(f64::from(pad.velocity), 1.0, 127.0)),
                px_per_step: 2.0,
                tip: Msg::TipPadVelocity.t(),
            },
        );
        if out.reset {
            self.setup.pad.velocity = default.velocity;
        } else if out.steps != 0 {
            self.setup.pad.step_velocity(out.steps);
        }
        self.route_field(ui, g, PartId::Pad, &f.route);

        let types_active = pad.type_keys_active(self.setup.params.style);
        for (i, ty) in ChordType::ALL.into_iter().enumerate() {
            let led = choice_led(
                &ty,
                &self.setup.pad.chord_type,
                active.as_ref().map(|a| &a.chord_type),
                pend.pad.chord_type,
            );
            let k = Key {
                id: Id::unique(("pad_type", i)),
                learn: Some("pad.chord_type"),
                rect: plate.types[i],
                label: short_chord_type_label(ty),
                size: ROW_LABEL_SIZE,
                led: Self::level(g, led),
                tip: if types_active {
                    Msg::TipPadType.t()
                } else {
                    Msg::TipPadTypeDisabled.t()
                },
            };
            if key_enabled(ui, g, k, types_active) {
                self.setup.pad.chord_type = ty;
            }
        }
        for (i, v) in Voicing::ALL.into_iter().enumerate() {
            let led = choice_led(
                &v,
                &self.setup.pad.voicing,
                active.as_ref().map(|a| &a.voicing),
                pend.pad.voicing,
            );
            let k = Key {
                id: Id::unique(("pad_voicing", i)),
                learn: Some("pad.spread"),
                rect: plate.voicing[i],
                label: voicing_label(v),
                size: ROW_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipVoicing.t(),
            };
            if key(ui, g, k) {
                self.setup.pad.voicing = v;
            }
        }
        let smooth = self.setup.pad.lead == Lead::Smooth;
        let k = Key {
            id: Id::unique("pad_lead"),
            learn: Some("pad.smooth"),
            rect: plate.lead,
            label: Msg::Smooth.t(),
            size: ROW_LABEL_SIZE,
            led: toggle_led(g, smooth, pend.pad.lead),
            tip: Msg::TipLead.t(),
        };
        if key(ui, g, k) {
            self.setup.pad.lead = if smooth { Lead::Off } else { Lead::Smooth };
        }
        let inversion = self.setup.pad.inversion;
        let label = inversion_label(inversion);
        let k = Key {
            id: Id::unique("pad_inversion"),
            learn: Some("pad.inversion"),
            rect: plate.inversion,
            label: &label,
            size: ROW_LABEL_SIZE,
            led: toggle_led(g, inversion.is_some(), pend.pad.inversion),
            tip: Msg::TipInversion.t(),
        };
        if key(ui, g, k) {
            self.setup.pad.inversion = next_inversion(inversion);
        }
        for (i, r) in PAD_RHYTHMS.into_iter().enumerate() {
            let led = choice_led(
                &r,
                &self.setup.pad.rhythm,
                active.as_ref().map(|a| &a.rhythm),
                pend.pad.rhythm,
            );
            let k = Key {
                id: Id::unique(("pad_rhythm", i)),
                learn: Some("pad.rhythm"),
                rect: plate.rhythms[i],
                label: r.label(),
                size: RHYTHM_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipPadRhythm.t(),
            };
            if key(ui, g, k) {
                self.setup.pad.rhythm = r;
            }
        }
    }

    pub(crate) fn bass_plate(&mut self, ui: &mut egui::Ui, g: &Gfx, pend: &Pending) {
        let plate = self.parts_layout.bass;
        let f = plate.frame;
        let active: Option<BassParams> = self.active.map(|s| s.bass);
        let show_new = Self::show_new(g, pend);
        let default = BassParams::default();
        g.plate(f.plate);
        g.plate_title(f.title, "BASS");
        if mute_key(
            ui,
            g,
            (Id::unique("bass_mute"), f.mute, "bass.mute"),
            self.setup.bass.muted,
        ) {
            self.setup.bass.muted = !self.setup.bass.muted;
        }

        let bass = self.setup.bass;
        let shown = |waiting: bool| waiting && !show_new;
        let octave = if shown(pend.bass.octave) {
            active.map_or(bass.octave, |a| a.octave)
        } else {
            bass.octave
        };
        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "bass_octave",
                learn: Some("bass.octave"),
                index: 0,
                name: Msg::Octave.t(),
                value: format!("{} {}", Msg::OctAbbrev.t(), bass.octave),
                ring: Ring::Range(norm(
                    f64::from(octave),
                    f64::from(BASS_OCTAVE_MIN),
                    f64::from(BASS_OCTAVE_MAX),
                )),
                px_per_step: 14.0,
                tip: Msg::TipBassOctave.t(),
            },
        );
        if out.reset {
            self.setup.bass.octave = default.octave;
        } else if out.steps != 0 {
            self.setup.bass.step_octave(out.steps);
        }

        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "bass_gate",
                learn: Some("bass.gate"),
                index: 1,
                name: "GATE",
                value: format!("{}%", bass.gate_permille / 10),
                ring: Ring::Range(norm(
                    f64::from(bass.gate_permille),
                    f64::from(GATE_MIN),
                    f64::from(GATE_MAX),
                )),
                px_per_step: 4.0,
                tip: Msg::TipBassGate.t(),
            },
        );
        if out.reset {
            self.setup.bass.gate_permille = default.gate_permille;
        } else if out.steps != 0 {
            self.setup.bass.step_gate(out.steps);
        }

        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "bass_velocity",
                learn: Some("bass.velocity"),
                index: 2,
                name: "VELOCITY",
                value: bass.velocity.to_string(),
                ring: Ring::Range(norm(f64::from(bass.velocity), 1.0, 127.0)),
                px_per_step: 2.0,
                tip: Msg::TipBassVelocity.t(),
            },
        );
        if out.reset {
            self.setup.bass.velocity = default.velocity;
        } else if out.steps != 0 {
            self.setup.bass.step_velocity(out.steps);
        }
        self.route_field(ui, g, PartId::Bass, &f.route);

        for (i, t) in [BassTrigger::Root, BassTrigger::Chord]
            .into_iter()
            .enumerate()
        {
            let led = choice_led(
                &t,
                &self.setup.bass.trigger,
                active.as_ref().map(|a| &a.trigger),
                pend.bass.trigger,
            );
            let k = Key {
                id: Id::unique(("bass_trigger", i)),
                learn: Some("bass.root"),
                rect: plate.triggers[i],
                label: trigger_label(t),
                size: ROW_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipBassTrigger.t(),
            };
            if key(ui, g, k) {
                self.setup.bass.trigger = t;
            }
        }
        let accent = self.setup.bass.accent;
        let k = Key {
            id: Id::unique("bass_accent"),
            learn: Some("bass.accent"),
            rect: plate.accent,
            label: Msg::Accent.t(),
            size: ROW_LABEL_SIZE,
            led: toggle_led(g, accent, pend.bass.accent),
            tip: Msg::TipAccent.t(),
        };
        if key(ui, g, k) {
            self.setup.bass.accent = !accent;
        }
        for (i, n) in BASS_NOTE_SETS.into_iter().enumerate() {
            let led = choice_led(
                &n,
                &self.setup.bass.notes,
                active.as_ref().map(|a| &a.notes),
                pend.bass.notes,
            );
            let k = Key {
                id: Id::unique(("bass_notes", i)),
                learn: Some("bass.notes"),
                rect: plate.notes[i],
                label: bass_notes_label(n),
                size: ROW_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipBassNotes.t(),
            };
            if key(ui, g, k) {
                self.setup.bass.notes = n;
            }
        }
        for (i, r) in BASS_RHYTHMS.into_iter().enumerate() {
            let led = choice_led(
                &r,
                &self.setup.bass.rhythm,
                active.as_ref().map(|a| &a.rhythm),
                pend.bass.rhythm,
            );
            let k = Key {
                id: Id::unique(("bass_rhythm", i)),
                learn: Some("bass.rhythm"),
                rect: plate.rhythms[i],
                label: r.label(),
                size: RHYTHM_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipBassRhythm.t(),
            };
            if key(ui, g, k) {
                self.setup.bass.rhythm = r;
            }
        }
    }
}

impl Draw<'_> {
    pub(crate) fn arp_plate(&mut self, ui: &mut egui::Ui, g: &Gfx, pend: &Pending) {
        let plate = self.parts_layout.arp;
        let f = plate.frame;
        let active: Option<ArpParams> = self.active.map(|s| s.arp);
        let show_new = Self::show_new(g, pend);
        let default = ArpParams::default();
        g.plate(f.plate);
        g.plate_title(f.title, "ARP");
        if mute_key(
            ui,
            g,
            (Id::unique("arp_mute"), f.mute, "arp.mute"),
            self.setup.arp.muted,
        ) {
            self.setup.arp.muted = !self.setup.arp.muted;
        }

        let arp = self.setup.arp;
        let shown = |waiting: bool| waiting && !show_new;
        let octaves = if shown(pend.arp.octaves) {
            active.map_or(arp.octaves, |a| a.octaves)
        } else {
            arp.octaves
        };
        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "arp_octaves",
                learn: Some("arp.octaves"),
                index: 0,
                name: Msg::Octaves.t(),
                value: format!("{} {}", arp.octaves, Msg::OctAbbrev.t()),
                ring: Ring::Range(norm(
                    f64::from(octaves),
                    f64::from(*OCTAVES.start()),
                    f64::from(*OCTAVES.end()),
                )),
                px_per_step: 14.0,
                tip: Msg::TipArpOctaves.t(),
            },
        );
        if out.reset {
            self.setup.arp.octaves = default.octaves;
        } else if out.steps != 0 {
            self.setup.arp.step_octaves(out.steps);
        }

        let ratchet = if shown(pend.arp.ratchet) {
            active.map_or(arp.ratchet, |a| a.ratchet)
        } else {
            arp.ratchet
        };
        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "arp_ratchet",
                learn: Some("arp.ratchet"),
                index: 1,
                name: "RATCHET",
                value: format!("x{}", arp.ratchet),
                ring: Ring::Range(norm(
                    f64::from(ratchet),
                    f64::from(*RATCHETS.start()),
                    f64::from(*RATCHETS.end()),
                )),
                px_per_step: 14.0,
                tip: Msg::TipRatchet.t(),
            },
        );
        if out.reset {
            self.setup.arp.ratchet = default.ratchet;
        } else if out.steps != 0 {
            self.setup.arp.step_ratchet(out.steps);
        }

        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "arp_gate",
                learn: Some("arp.gate"),
                index: 2,
                name: "GATE",
                value: format!("{}%", arp.gate_permille / 10),
                ring: Ring::Range(norm(
                    f64::from(arp.gate_permille),
                    f64::from(GATE_MIN),
                    f64::from(GATE_MAX),
                )),
                px_per_step: 4.0,
                tip: Msg::TipArpGate.t(),
            },
        );
        if out.reset {
            self.setup.arp.gate_permille = default.gate_permille;
        } else if out.steps != 0 {
            self.setup.arp.step_gate(out.steps);
        }

        let out = knob(
            ui,
            g,
            &f,
            Knob {
                id: "arp_velocity",
                learn: Some("arp.velocity"),
                index: 3,
                name: "VELOCITY",
                value: arp.velocity.to_string(),
                ring: Ring::Range(norm(f64::from(arp.velocity), 1.0, 127.0)),
                px_per_step: 2.0,
                tip: Msg::TipArpVelocity.t(),
            },
        );
        if out.reset {
            self.setup.arp.velocity = default.velocity;
        } else if out.steps != 0 {
            self.setup.arp.step_velocity(out.steps);
        }
        self.route_field(ui, g, PartId::Arp, &f.route);

        for (i, p) in arp_patterns().into_iter().enumerate() {
            let led = choice_led(
                &p,
                &self.setup.arp.pattern,
                active.as_ref().map(|a| &a.pattern),
                pend.arp.pattern,
            );
            let k = Key {
                id: Id::unique(("arp_pattern", i)),
                learn: Some("arp.pattern"),
                rect: plate.patterns[i],
                label: arp_pattern_label(p),
                size: ROW_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipArpPattern.t(),
            };
            if key(ui, g, k) {
                self.setup.arp.pattern = p;
            }
        }
        for (i, rate) in ARP_RATES.into_iter().enumerate() {
            let led = choice_led(
                &rate,
                &self.setup.arp.rate,
                active.as_ref().map(|a| &a.rate),
                pend.arp.rate,
            );
            let k = Key {
                id: Id::unique(("arp_rate", i)),
                learn: Some("arp.rate"),
                rect: plate.rhythms[i],
                label: rate_label(rate),
                size: RHYTHM_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipArpRate.t(),
            };
            if key(ui, g, k) {
                self.setup.arp.rate = rate;
            }
        }
        let accent = self.setup.arp.accent;
        let k = Key {
            id: Id::unique("arp_accent"),
            learn: Some("arp.accent"),
            rect: plate.accent,
            label: Msg::Accent.t(),
            size: ROW_LABEL_SIZE,
            led: toggle_led(g, accent, pend.arp.accent),
            tip: Msg::TipAccent.t(),
        };
        if key(ui, g, k) {
            self.setup.arp.accent = !accent;
        }
        let free = self.setup.arp.restart == ArpRestart::Free;
        let k = Key {
            id: Id::unique("arp_restart"),
            learn: Some("arp.continuous"),
            rect: plate.restart,
            label: Msg::Continuous.t(),
            size: ROW_LABEL_SIZE,
            led: toggle_led(g, free, pend.arp.restart),
            tip: Msg::TipArpRestart.t(),
        };
        if key(ui, g, k) {
            self.setup.arp.restart = if free {
                ArpRestart::PerChord
            } else {
                ArpRestart::Free
            };
        }
        let rnd = self.setup.arp.rnd_dir;
        let k = Key {
            id: Id::unique("arp_rnd_dir"),
            learn: Some("arp.rnd_dir"),
            rect: plate.rnd_dir,
            label: Msg::RndDir.t(),
            size: ROW_LABEL_SIZE,
            led: toggle_led(g, rnd, pend.arp.rnd_dir),
            tip: Msg::TipRndDir.t(),
        };
        if key(ui, g, k) {
            self.setup.arp.rnd_dir = !rnd;
        }
    }
}

/// Wheel turned over a row of keys: whole entries towards the end of the row (wheel down) or
/// its start (wheel up).
fn wheel_over_row(ui: &egui::Ui, g: &Gfx, id: Id, keys: &[R]) -> i32 {
    let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
        return 0;
    };
    let row = g
        .fit
        .rect(R::new(first.x, first.y, last.right() - first.x, first.h));
    let over = ui.rect_contains_pointer(egui::Rect::from_min_size(
        egui::pos2(row.x, row.y),
        egui::vec2(row.w, row.h),
    ));
    let dy = ui.input(|i| i.smooth_scroll_delta.y);
    if !over || dy == 0.0 {
        return 0;
    }
    -ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<StepAccumulator>(id)
            .feed(dy, 36.0)
    })
}

impl Draw<'_> {
    pub(crate) fn generator_plate(&mut self, ui: &mut egui::Ui, g: &Gfx, pend: &Pending) {
        let plate = self.parts_layout.generator;
        let active = self.active.map(|s| s.params.clone());
        let show_new = Self::show_new(g, pend);
        g.plate(plate.plate);
        g.plate_title(plate.title, "GENERATOR");

        let follow = self.setup.pad.follow;
        let b = Btn {
            label: "PAD FOLLOW",
            label_size: FOLLOW_LABEL_SIZE,
            led: toggle_led(g, follow, pend.pad.follow),
            led_color: g.pal.amber,
            led_pos: LedPos::Left,
            enabled: true,
        };
        if g.button_k(
            ui,
            Id::unique("gen_follow"),
            plate.follow,
            &b,
            Some("pad.follow"),
        )
        .on_hover_text(g.learn_tip(Some("pad.follow"), Msg::TipFollow.t()))
        .clicked()
        {
            self.setup.pad.follow = !follow;
        }

        g.caption(plate.style_caption, Msg::ProgressionStyle.t());
        for (i, style) in STYLES.into_iter().enumerate() {
            let led = choice_led(
                &style,
                &self.setup.params.style,
                active.as_ref().map(|a| &a.style),
                pend.style,
            );
            let label = style_label(style).to_uppercase();
            let k = Key {
                id: Id::unique(("gen_style", i)),
                learn: Some("style"),
                rect: plate.styles[i],
                label: &label,
                size: ROW_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipStyle.t(),
            };
            if key(ui, g, k) {
                self.setup.params.style = style;
            }
        }

        let params = self.setup.params.clone();
        let waiting = [pend.complexity, pend.tension, pend.phrase_bars];
        let tips = [
            Msg::TipComplexity.t(),
            Msg::TipTension.t(),
            Msg::TipPhrase.t(),
        ];
        for (i, which) in GenKnob::ALL.into_iter().enumerate() {
            let (min, max) = which.range();
            let shown = if waiting[i] && !show_new {
                active
                    .as_ref()
                    .map_or(params.generator_value(which), |a| a.generator_value(which))
            } else {
                params.generator_value(which)
            };
            let out = knob(
                ui,
                g,
                &plate,
                Knob {
                    id: ["gen_complexity", "gen_tension", "gen_phrase"][i],
                    learn: Some(["complexity", "tension", "phrase"][i]),
                    index: i,
                    name: which.name(),
                    value: which.value_text(params.generator_value(which)),
                    ring: Ring::Range(norm(f64::from(shown), f64::from(min), f64::from(max))),
                    px_per_step: if which == GenKnob::Phrase { 14.0 } else { 12.0 },
                    tip: tips[i],
                },
            );
            if out.reset {
                self.setup.params.reset_generator(which);
            } else if out.steps != 0 {
                self.setup.params.turn_generator(which, out.steps);
            }
        }

        let steps = wheel_over_row(ui, g, Id::unique("gen_style_wheel"), &plate.styles);
        if steps != 0 {
            self.setup.params.step_style(steps);
        }

        g.caption(plate.ending_caption, Msg::PhraseEnding.t());
        for (i, ending) in ENDINGS.into_iter().enumerate() {
            let led = choice_led(
                &ending,
                &self.setup.params.ending,
                active.as_ref().map(|a| &a.ending),
                pend.ending,
            );
            let label = ending_label(ending).to_uppercase();
            let k = Key {
                id: Id::unique(("gen_ending", i)),
                learn: Some("ending"),
                rect: plate.endings[i],
                label: &label,
                size: ROW_LABEL_SIZE,
                led: Self::level(g, led),
                tip: Msg::TipEnding.t(),
            };
            if key(ui, g, k) {
                self.setup.params.ending = ending;
            }
        }
        let steps = wheel_over_row(ui, g, Id::unique("gen_ending_wheel"), &plate.endings);
        if steps != 0 {
            self.setup.params.step_ending(steps);
        }

        g.caption(plate.decor_caption, Msg::DecoTitle.t());
        let items = [
            (
                DecoSwitch::SecDom,
                "deco.secdom",
                pend.deco.secdom,
                Msg::DecoSecDom,
                Msg::TipDecoSecDom,
            ),
            (
                DecoSwitch::Borrow,
                "deco.borrow",
                pend.deco.borrow,
                Msg::DecoBorrow,
                Msg::TipDecoBorrow,
            ),
            (
                DecoSwitch::Tritone,
                "deco.tritone",
                pend.deco.tritone,
                Msg::DecoTritone,
                Msg::TipDecoTritone,
            ),
            (
                DecoSwitch::Slash,
                "deco.slash",
                pend.deco.slash,
                Msg::DecoSlash,
                Msg::TipDecoSlash,
            ),
            (
                DecoSwitch::Pedal,
                "deco.pedal",
                pend.deco.pedal,
                Msg::DecoPedal,
                Msg::TipDecoPedal,
            ),
        ];
        for (i, (switch, key, waiting, label, tip)) in items.into_iter().enumerate() {
            let on = self.setup.params.deco_switch(switch);
            let b = Btn {
                label: label.t(),
                label_size: FOLLOW_LABEL_SIZE,
                led: toggle_led(g, on, waiting),
                led_color: g.pal.amber,
                led_pos: LedPos::Left,
                enabled: true,
            };
            if g.button_k(
                ui,
                Id::unique(("decor_switch", i)),
                plate.decor[i],
                &b,
                Some(key),
            )
            .on_hover_text(g.learn_tip(Some(key), tip.t()))
            .clicked()
            {
                self.setup.params.toggle_deco(switch);
            }
        }

        let amount = self.setup.params.clamped_deco().amount;
        let shown = match self.active {
            Some(a) if pend.deco.amount && !Self::show_new(g, pend) => {
                a.params.clamped_deco().amount
            }
            _ => amount,
        };
        let out = knob(
            ui,
            g,
            &plate,
            Knob {
                id: "decor_amount",
                learn: Some("deco.amount"),
                index: 3,
                name: Msg::DecoAmount.t(),
                value: format!("{amount}/{SLIDER_MAX}"),
                ring: Ring::Range(norm(f64::from(shown), 0.0, f64::from(SLIDER_MAX))),
                px_per_step: 12.0,
                tip: Msg::TipDecoAmount.t(),
            },
        );
        if out.reset {
            self.setup.params.reset_deco_amount();
        } else if out.steps != 0 {
            self.setup.params.turn_deco_amount(out.steps);
        }
    }
}
