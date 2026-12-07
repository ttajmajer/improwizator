//! Custom-painted controls of the panel: LEDs with glow, key caps, encoders, the amber screen.

use std::cell::RefCell;
use std::f32::consts::TAU;

use egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, Painter, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui,
};

use crate::front::{LearnView, UiAction};
use crate::panel::{blink, knob_angle, DisplayText, Fit, KnobSpot, StepAccumulator, R};
use crate::panel_parts::shrink_to_fit;
use crate::theme::{mix, Palette};
use impro_model::i18n::{Lang, Msg};
use impro_model::pending::BLINK_PERIOD;

/// Distance between the MIDI indicator text and the language switch, in panel units.
const SWITCH_GAP: f32 = 58.0;
/// Distance between the right edge of the language switch and the header links.
const LINKS_GAP: f32 = 58.0;

/// "HARMONY" -> "H A R M O N Y".
fn spaced(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Painting context: painter, panel-to-window mapping and palette.
pub struct Gfx<'a> {
    pub painter: &'a Painter,
    pub fit: Fit,
    pub pal: Palette,
    pub time: f64,
    pub learn: LearnView<'a>,
    /// MIDI learn menu picks of this frame, in the order made.
    pub learn_acts: RefCell<Vec<UiAction>>,
    /// Target keys of the controls drawn this frame, one entry per control.
    pub learn_keys: RefCell<Vec<&'static str>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedPos {
    Top,
    Left,
}

pub struct Btn<'a> {
    pub label: &'a str,
    pub label_size: f32,
    /// LED brightness 0..=1.
    pub led: f32,
    pub led_color: Color32,
    pub led_pos: LedPos,
    pub enabled: bool,
}

pub enum Ring {
    /// Value 0..=1 shown as a lit arc.
    Range(f32),
    /// Endless encoder, phase 0..1 over one turn.
    Endless(f32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KnobOut {
    pub steps: i32,
    pub reset: bool,
}

/// Largest font size (panel units) at which `text` fits a pad of width `w` (0.58 em per glyph).
fn pad_fit_size(w: f32, text: &str) -> f32 {
    (w - 8.0) / (text.chars().count().max(1) as f32 * 0.58)
}

/// Pad numeral font size: 9.5 (compact) or 11.5, shrunk to fit long labels, never below 7.5.
fn numeral_size(w: f32, numeral: &str, compact: bool) -> f32 {
    let wanted: f32 = if compact { 9.5 } else { 11.5 };
    wanted.min(pad_fit_size(w, numeral)).max(7.5)
}

impl Gfx<'_> {
    fn rect(&self, r: R) -> Rect {
        let r = self.fit.rect(r);
        Rect::from_min_size(Pos2::new(r.x, r.y), egui::vec2(r.w, r.h))
    }

    fn pos(&self, x: f32, y: f32) -> Pos2 {
        let (x, y) = self.fit.point(x, y);
        Pos2::new(x, y)
    }

    fn s(&self, l: f32) -> f32 {
        self.fit.len(l)
    }

    fn prop(&self, size: f32) -> FontId {
        FontId::proportional(self.s(size))
    }

    fn mono(&self, size: f32) -> FontId {
        FontId::monospace(self.s(size))
    }

    fn off_color(&self, color: Color32) -> Color32 {
        mix(self.pal.led_off, color, 0.12)
    }

    pub fn chassis(&self, window: Rect) {
        let p = self.painter;
        let pal = &self.pal;
        p.rect_filled(window, 0.0, mix(pal.chassis_edge, pal.chassis, 0.35));
        let body = Rect::from_min_size(
            self.pos(6.0, 6.0),
            egui::vec2(
                self.s(super::panel::BASE_W - 12.0),
                self.s(super::panel::BASE_H - 12.0),
            ),
        );
        let cr = self.s(16.0);
        p.rect_filled(
            body.translate(egui::vec2(0.0, self.s(2.0))),
            cr,
            Color32::from_black_alpha(90),
        );
        p.rect_filled(body, cr, pal.chassis);
        let inner = body.shrink(self.s(1.0));
        p.rect_stroke(
            inner,
            cr,
            Stroke::new(self.s(1.2), pal.chassis_top),
            StrokeKind::Inside,
        );
        p.rect_stroke(
            body,
            cr,
            Stroke::new(self.s(1.5), pal.chassis_edge),
            StrokeKind::Outside,
        );
        let (right, bottom) = (super::panel::BASE_W - 22.0, super::panel::BASE_H - 22.0);
        for (x, y) in [(22.0, 22.0), (right, 22.0), (22.0, bottom), (right, bottom)] {
            self.screw(self.pos(x, y));
        }
    }

    fn screw(&self, c: Pos2) {
        let p = self.painter;
        let r = self.s(5.0);
        p.circle_filled(
            c + egui::vec2(0.0, self.s(1.0)),
            r,
            Color32::from_black_alpha(100),
        );
        p.circle_filled(c, r, mix(self.pal.chassis_edge, self.pal.chassis_top, 0.45));
        p.circle_stroke(c, r, Stroke::new(self.s(0.8), self.pal.chassis_edge));
        let d = egui::vec2(0.7, -0.7) * r * 0.8;
        p.line_segment(
            [c - d, c + d],
            Stroke::new(self.s(1.3), self.pal.chassis_edge),
        );
    }

    pub fn plate(&self, r: R) {
        let rect = self.rect(r);
        let cr = self.s(10.0);
        self.painter.rect_filled(rect, cr, self.pal.plate);
        let hi = self.pal.chassis_top;
        self.painter.rect_stroke(
            rect,
            cr,
            Stroke::new(self.s(1.0), mix(self.pal.plate, hi, 0.55)),
            StrokeKind::Inside,
        );
    }

    pub fn header(&self, header: R, midi_ok: bool, midi_in_lit: bool) {
        let p = self.painter;
        let y = header.cy() + 2.0;
        self.engraved(
            self.pos(44.0, y),
            Align2::LEFT_CENTER,
            "I M P R O W I Z A T O R",
            self.prop(15.0),
            self.pal.label,
        );
        let c = self.pos(header.right() - 44.0, y - 6.0);
        let color = if midi_ok {
            self.pal.green
        } else {
            self.pal.red
        };
        self.led(c, 3.6, color, 1.0);
        self.engraved(
            c - egui::vec2(self.s(11.0), 0.0),
            Align2::RIGHT_CENTER,
            if midi_ok { "MIDI OUT" } else { Msg::NoMidi.t() },
            self.prop(9.5),
            self.pal.label_dim,
        );
        let c_in = self.pos(header.right() - 44.0, y + 8.0);
        self.led(c_in, 3.6, self.pal.amber, f32::from(u8::from(midi_in_lit)));
        self.engraved(
            c_in - egui::vec2(self.s(11.0), 0.0),
            Align2::RIGHT_CENTER,
            Msg::MidiIn.t(),
            self.prop(9.5),
            self.pal.label_dim,
        );
        let line = Stroke::new(
            self.s(1.0),
            mix(self.pal.chassis, self.pal.chassis_edge, 0.6),
        );
        p.line_segment(
            [
                self.pos(30.0, header.bottom() + 2.0),
                self.pos(header.right() - 30.0, header.bottom() + 2.0),
            ],
            line,
        );
    }

    /// `EN | PL` switch right of the title, left of the MIDI indicator; returns the language
    /// clicked, if any.
    pub fn lang_switch(&self, ui: &mut Ui, header: R, current: Lang) -> Option<Lang> {
        let font = self.prop(9.5);
        let gap = self.s(5.0);
        let mut right = self.pos(header.right() - 44.0 - 11.0 - SWITCH_GAP, header.cy() + 2.0);
        let mut clicked = None;
        for (lang, text) in [(Lang::Pl, "PL"), (Lang::En, "EN")] {
            let color = if lang == current {
                self.pal.amber
            } else {
                self.pal.label_dim
            };
            let rect = self
                .painter
                .text(right, Align2::RIGHT_CENTER, text, font.clone(), color);
            let hit = rect.expand2(egui::vec2(gap * 0.8, self.s(6.0)));
            let resp = ui
                .interact(hit, Id::unique(("lang_switch", text)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(Msg::TipLangToggle.t());
            if resp.clicked() {
                clicked = Some(lang);
            }
            right.x = rect.left() - gap;
            if lang == Lang::Pl {
                let bar = self.painter.text(
                    right,
                    Align2::RIGHT_CENTER,
                    "|",
                    font.clone(),
                    self.pal.label_dim,
                );
                right.x = bar.left() - gap;
            }
        }
        clicked
    }

    /// Clickable header texts left of the language switch, right to left in the order given;
    /// returns the index of the one clicked, if any.
    pub fn header_links(&self, ui: &mut Ui, header: R, links: &[(&str, &str)]) -> Option<usize> {
        let font = self.prop(9.5);
        let gap = self.s(16.0);
        let mut right = self.pos(
            header.right() - 44.0 - 11.0 - SWITCH_GAP - LINKS_GAP,
            header.cy() + 2.0,
        );
        let mut clicked = None;
        for (i, (text, tip)) in links.iter().enumerate() {
            let rect = self.painter.text(
                right,
                Align2::RIGHT_CENTER,
                text,
                font.clone(),
                self.pal.label_dim,
            );
            let hit = rect.expand2(egui::vec2(self.s(4.0), self.s(6.0)));
            let resp = ui
                .interact(hit, Id::unique(("header_link", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(*tip);
            if resp.hovered() {
                self.painter.line_segment(
                    [rect.left_bottom(), rect.right_bottom()],
                    Stroke::new(self.s(0.8), self.pal.label_dim),
                );
            }
            if resp.clicked() {
                clicked = Some(i);
            }
            right.x = rect.left() - gap;
        }
        clicked
    }

    /// Text printed on the faceplate, with a 1px relief shadow.
    fn engraved(&self, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32) {
        let shadow = if self.pal.dark {
            Color32::from_black_alpha(160)
        } else {
            Color32::from_white_alpha(150)
        };
        self.painter.text(
            pos + egui::vec2(0.0, self.s(1.0)),
            anchor,
            text,
            font.clone(),
            shadow,
        );
        self.painter.text(pos, anchor, text, font, color);
    }

    pub fn caption(&self, at: (f32, f32), text: &str) {
        self.engraved(
            self.pos(at.0, at.1),
            Align2::CENTER_CENTER,
            text,
            self.prop(10.0),
            self.pal.label_dim,
        );
    }

    pub fn knob_caption(&self, spot: KnobSpot, name: &str, value: &str) {
        self.engraved(
            self.pos(spot.cx, spot.cy - spot.r * 1.36 - 10.0),
            Align2::CENTER_CENTER,
            name,
            self.prop(10.0),
            self.pal.label_dim,
        );
        self.amber_chip(self.pos(spot.cx, spot.cy + spot.r + 14.0), value);
    }

    fn amber_chip(&self, c: Pos2, text: &str) {
        self.chip(c, 100.0, 15.0, 10.0, text);
    }

    /// Small dark amber display of `w x h` panel units centred on `c`.
    fn chip(&self, c: Pos2, w: f32, h: f32, font: f32, text: &str) {
        let rect = Rect::from_center_size(c, egui::vec2(self.s(w), self.s(h)));
        self.painter
            .rect_filled(rect, self.s(3.0), self.pal.screen_bg);
        self.painter.rect_stroke(
            rect,
            self.s(3.0),
            Stroke::new(self.s(1.0), self.pal.chassis_edge),
            StrokeKind::Outside,
        );
        self.painter.text(
            c,
            Align2::CENTER_CENTER,
            text,
            self.mono(font),
            self.pal.amber,
        );
    }

    /// Title engraved on a part plate.
    pub fn plate_title(&self, r: R, text: &str) {
        self.engraved(
            self.pos(r.x, r.cy()),
            Align2::LEFT_CENTER,
            text,
            self.prop(17.0),
            self.pal.label,
        );
    }

    /// "HARMONIA" over the harmony section and the hairline above the part plates.
    pub fn section_marks(&self, caption: (f32, f32), dividers: &[f32]) {
        self.engraved(
            self.pos(caption.0, caption.1 + 2.0),
            Align2::CENTER_CENTER,
            &spaced(Msg::Harmony.t()),
            self.prop(10.0),
            self.pal.label_dim,
        );
        let line = Stroke::new(
            self.s(1.0),
            mix(self.pal.chassis, self.pal.chassis_edge, 0.6),
        );
        for &divider_y in dividers {
            self.painter.line_segment(
                [
                    self.pos(30.0, divider_y),
                    self.pos(super::panel::BASE_W - 30.0, divider_y),
                ],
                line,
            );
        }
    }

    /// Name above and value chip below a knob of a part plate.
    pub fn part_knob_caption(
        &self,
        name: (f32, f32),
        chip: (f32, f32),
        name_text: &str,
        value: &str,
    ) {
        self.engraved(
            self.pos(name.0, name.1),
            Align2::CENTER_CENTER,
            name_text,
            self.prop(shrink_to_fit(
                name_text,
                crate::panel_parts::KNOB_NAME_SIZE,
                crate::panel_parts::CHIP_W - 4.0,
            )),
            self.pal.label_dim,
        );
        self.chip(
            self.pos(chip.0, chip.1),
            crate::panel_parts::CHIP_W,
            crate::panel_parts::CHIP_H,
            9.0,
            value,
        );
    }

    /// Small plain key (no LED) such as the minus and plus of the PORT/KAN field.
    pub fn step_key(&self, ui: &mut Ui, id: Id, r: R, label: &str, enabled: bool) -> Response {
        let rect = self.rect(r);
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let resp = ui.interact(rect, id, sense);
        let down = enabled && resp.is_pointer_button_down_on();
        let body = self.cap(rect, self.s(4.0), down, None, enabled);
        let color = if !enabled {
            self.pal.cap_text_dim.gamma_multiply(0.5)
        } else if resp.hovered() {
            self.pal.cap_text
        } else {
            self.pal.cap_text_dim
        };
        self.painter.text(
            body.center(),
            Align2::CENTER_CENTER,
            label,
            self.prop(13.0),
            color,
        );
        if enabled {
            resp.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            resp
        }
    }

    /// Engraved name left of a stepper row and its amber value.
    pub fn step_value(&self, label: R, value: R, name: &str, text: &str) {
        self.engraved(
            self.pos(label.x, label.cy()),
            Align2::LEFT_CENTER,
            name,
            self.prop(8.5),
            self.pal.label_dim,
        );
        let c = self.pos(value.x + value.w / 2.0, value.cy());
        self.chip(c, value.w, value.h - 4.0, 9.5, text);
    }

    /// Round LED with a soft halo.
    pub fn led(&self, c: Pos2, radius: f32, color: Color32, level: f32) {
        let p = self.painter;
        let r = self.s(radius);
        let level = level.clamp(0.0, 1.0);
        if level > 0.02 {
            for k in (1..=6).rev() {
                let f = k as f32 / 6.0;
                let a = 0.20 * level * (1.0 - f).powi(2) + 0.02 * level;
                p.circle_filled(c, r + self.s(radius * 2.4) * f, color.gamma_multiply(a));
            }
        }
        p.circle_filled(c, r + self.s(1.3), Color32::from_black_alpha(190));
        let lit = mix(color, Color32::WHITE, 0.25);
        p.circle_filled(c, r, mix(self.off_color(color), lit, level));
        if level > 0.02 {
            p.circle_filled(
                c - egui::vec2(r * 0.28, r * 0.28),
                r * 0.36,
                Color32::from_white_alpha((120.0 * level) as u8),
            );
        } else {
            p.circle_filled(
                c - egui::vec2(r * 0.28, r * 0.28),
                r * 0.3,
                Color32::from_white_alpha(22),
            );
        }
    }

    fn cap(
        &self,
        rect: Rect,
        cr: f32,
        down: bool,
        glow: Option<(Color32, f32)>,
        enabled: bool,
    ) -> Rect {
        let p = self.painter;
        let pal = &self.pal;
        let lift = if down { 0.0 } else { self.s(2.5) };
        if let Some((color, level)) = glow {
            if level > 0.02 {
                for k in (1..=5).rev() {
                    let f = k as f32 / 5.0;
                    let a = 0.16 * level * (1.0 - f).powi(2) + 0.015 * level;
                    p.rect_filled(
                        rect.expand(self.s(7.0) * f),
                        cr + self.s(7.0) * f,
                        color.gamma_multiply(a),
                    );
                }
            }
        }
        p.rect_filled(
            rect.translate(egui::vec2(0.0, self.s(2.5))),
            cr,
            Color32::from_black_alpha(if down { 40 } else { 110 }),
        );
        let body = rect.translate(egui::vec2(0.0, self.s(2.5) - lift));
        let mut face = if down { pal.cap_down } else { pal.cap };
        if let Some((color, level)) = glow {
            face = mix(face, color, 0.16 * level);
        }
        if !enabled {
            face = mix(face, pal.chassis, 0.3);
        }
        p.rect_filled(body, cr, face);
        let hi = if down { pal.cap } else { pal.cap_top };
        p.rect_stroke(body, cr, Stroke::new(self.s(1.2), hi), StrokeKind::Inside);
        p.line_segment(
            [
                body.left_top() + egui::vec2(cr * 0.8, self.s(1.4)),
                body.right_top() + egui::vec2(-cr * 0.8, self.s(1.4)),
            ],
            Stroke::new(self.s(1.0), mix(face, Color32::WHITE, 0.16)),
        );
        p.rect_stroke(
            body.expand(self.s(0.6)),
            cr,
            Stroke::new(self.s(1.0), pal.chassis_edge),
            StrokeKind::Outside,
        );
        body
    }

    /// Key cap with LED and label; clicking returns the response.
    pub fn button(&self, ui: &mut Ui, id: Id, r: R, b: &Btn) -> Response {
        let rect = self.rect(r);
        let sense = if b.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let resp = ui.interact(rect, id, sense);
        let down = b.enabled && resp.is_pointer_button_down_on();
        let hovered = b.enabled && resp.hovered();
        let glow = (b.led > 0.02).then_some((b.led_color, b.led));
        let body = self.cap(rect, self.s(6.0), down, glow, b.enabled);
        let (led_c, label_c) = match b.led_pos {
            LedPos::Top => (
                Pos2::new(body.center().x, body.top() + body.height() * 0.24),
                Pos2::new(body.center().x, body.top() + body.height() * 0.64),
            ),
            LedPos::Left => (
                Pos2::new(body.left() + self.s(13.0), body.center().y),
                Pos2::new(body.center().x + self.s(8.0), body.center().y),
            ),
        };
        self.led(led_c, 3.4, b.led_color, if b.enabled { b.led } else { 0.0 });
        let text_color = if !b.enabled {
            self.pal.cap_text_dim.gamma_multiply(0.5)
        } else if b.led > 0.5 || hovered || b.label_size >= 20.0 {
            self.pal.cap_text
        } else {
            self.pal.cap_text_dim
        };
        let room = r.w - if b.led_pos == LedPos::Left { 26.0 } else { 4.0 };
        self.painter.text(
            label_c,
            Align2::CENTER_CENTER,
            b.label,
            self.prop(shrink_to_fit(b.label, b.label_size, room)),
            text_color,
        );
        if b.enabled {
            resp.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            resp
        }
    }

    /// Progression pad: roman numeral over chord name, lit while the chord sounds and blinking
    /// while a jump to it waits. `clickable` (manual mode) makes a click count; `key` is the
    /// MIDI learn target of the pad. `dim` (a bridge plays) greys the unlit pad's text.
    #[allow(clippy::too_many_arguments)]
    pub fn pad(
        &self,
        ui: &mut Ui,
        id: Id,
        r: R,
        label: (&str, &str),
        state: (bool, bool),
        (clickable, dim): (bool, bool),
        (tip, key): (&str, Option<&'static str>),
    ) -> bool {
        let (numeral, name) = label;
        let (current, waiting) = state;
        let rect = self.rect(r);
        let resp = ui.interact(rect, id, Sense::click());
        let blink_on = waiting && blink(self.time, BLINK_PERIOD);
        if waiting {
            self.painter
                .ctx()
                .request_repaint_after(std::time::Duration::from_millis(50));
        }
        let active = current || blink_on;
        let level = if active { 1.0 } else { 0.0 };
        let body = self.cap(
            rect,
            self.s(7.0),
            clickable && resp.is_pointer_button_down_on(),
            Some((self.pal.amber, level)),
            true,
        );
        let led_c = Pos2::new(body.center().x, body.top() + body.height() * 0.2);
        self.led(led_c, 3.2, self.pal.amber, level);
        let compact = r.w < 52.0;
        let wanted: f32 = if compact { 13.0 } else { 19.0 };
        let name_size = wanted.min(pad_fit_size(r.w, name));
        let c = if active {
            self.pal.amber
        } else if dim {
            self.pal.cap_text_dim
        } else {
            self.pal.cap_text
        };
        self.painter.text(
            Pos2::new(body.center().x, body.top() + body.height() * 0.52),
            Align2::CENTER_CENTER,
            name,
            self.prop(name_size),
            c,
        );
        self.painter.text(
            Pos2::new(body.center().x, body.top() + body.height() * 0.8),
            Align2::CENTER_CENTER,
            numeral,
            self.prop(numeral_size(r.w, numeral, compact)),
            if active {
                mix(self.pal.amber, Color32::WHITE, 0.3)
            } else {
                self.pal.cap_text_dim
            },
        );
        if let Some(key) = key {
            self.note_key(key);
            self.learn_menu(&resp, key);
            self.learn_mark_rect(rect, self.s(7.0), key);
        }
        if clickable {
            resp.on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(self.learn_tip(key, tip))
                .clicked()
        } else {
            self.learn_hover(resp, key);
            false
        }
    }

    /// Endless/ranged encoder. Drag vertically, use the wheel, double-click to reset.
    pub fn knob(
        &self,
        ui: &mut Ui,
        id: Id,
        spot: KnobSpot,
        ring: &Ring,
        px_per_step: f32,
        tip: &str,
    ) -> KnobOut {
        self.knob_resp(ui, id, spot, ring, px_per_step, tip).0
    }

    /// [`Gfx::knob`] of a control that MIDI learn can map to `key`: context menu, armed ring
    /// and the mapping mark.
    #[allow(clippy::too_many_arguments)]
    pub fn knob_k(
        &self,
        ui: &mut Ui,
        id: Id,
        spot: KnobSpot,
        ring: &Ring,
        px_per_step: f32,
        tip: &str,
        key: Option<&'static str>,
    ) -> KnobOut {
        let Some(key) = key else {
            return self.knob(ui, id, spot, ring, px_per_step, tip);
        };
        self.note_key(key);
        let tip = self.learn_tip(Some(key), tip);
        let (out, resp) = self.knob_resp(ui, id, spot, ring, px_per_step, &tip);
        self.learn_menu(&resp, key);
        let r = self.s(spot.r);
        self.learn_mark_circle(self.pos(spot.cx, spot.cy), r * 1.75, key);
        out
    }

    /// [`Gfx::button`] of a control that MIDI learn can map to `key`. The menu also opens on a
    /// disabled key (it just does not click).
    pub fn button_k(
        &self,
        ui: &mut Ui,
        id: Id,
        r: R,
        b: &Btn,
        key: Option<&'static str>,
    ) -> Response {
        let resp = self.button(ui, id, r, b);
        let Some(key) = key else { return resp };
        self.note_key(key);
        let rect = self.rect(r);
        if b.enabled {
            self.learn_menu(&resp, key);
        } else {
            let menu = ui.interact(rect, id.with("learn"), Sense::click());
            self.learn_menu(&menu, key);
        }
        self.learn_mark_rect(rect, self.s(6.0), key);
        resp
    }

    /// [`Gfx::step_key`] of a control that MIDI learn can map to `key`.
    pub fn step_key_k(
        &self,
        ui: &mut Ui,
        id: Id,
        r: R,
        label: &str,
        enabled: bool,
        key: Option<&'static str>,
    ) -> Response {
        let resp = self.step_key(ui, id, r, label, enabled);
        if let Some(key) = key {
            self.note_key(key);
            self.learn_menu(&resp, key);
            self.learn_mark_rect(self.rect(r), self.s(4.0), key);
        }
        resp
    }

    fn note_key(&self, key: &'static str) {
        self.learn_keys.borrow_mut().push(key);
    }

    /// Description of the source mapped to `key`, if any.
    fn learn_source(&self, key: &str) -> Option<&str> {
        self.learn
            .mapped
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, d)| *d)
    }

    /// Hover text of a control: its tip and, when mapped, the MIDI source.
    pub fn learn_tip(&self, key: Option<&str>, tip: &str) -> String {
        match key.and_then(|k| self.learn_source(k)) {
            Some(src) if tip.is_empty() => format!("MIDI: {src}"),
            Some(src) => format!("{tip}\nMIDI: {src}"),
            None => tip.to_string(),
        }
    }

    /// Hover text with the MIDI source of a mapped control that has no tip of its own.
    pub fn learn_hover(&self, resp: Response, key: Option<&str>) -> Response {
        match key.and_then(|k| self.learn_source(k)) {
            Some(src) => resp.on_hover_text(format!("MIDI: {src}")),
            None => resp,
        }
    }

    /// The pulsing amber outline of the armed control and the LED of a mapped one.
    fn learn_mark_circle(&self, c: Pos2, r: f32, key: &str) {
        if self.learn.armed == Some(key) {
            let a = self.learn_pulse();
            let amber = self.pal.amber;
            self.painter
                .circle_stroke(c, r, Stroke::new(self.s(2.2), amber.gamma_multiply(a)));
        }
        if self.learn_source(key).is_some() {
            self.led(c + egui::vec2(r * 0.8, -r * 0.8), 2.2, self.pal.amber, 1.0);
        }
    }

    fn learn_mark_rect(&self, rect: Rect, cr: f32, key: &str) {
        if self.learn.armed == Some(key) {
            let a = self.learn_pulse();
            let amber = self.pal.amber;
            self.painter.rect_stroke(
                rect.expand(self.s(2.0)),
                cr,
                Stroke::new(self.s(2.2), amber.gamma_multiply(a)),
                StrokeKind::Outside,
            );
        }
        if self.learn_source(key).is_some() {
            self.led(
                rect.right_top() + egui::vec2(-self.s(5.0), self.s(5.0)),
                2.2,
                self.pal.amber,
                1.0,
            );
        }
    }

    /// Pulse 0.25..=1; asks for repaints only while something waits for a MIDI message.
    fn learn_pulse(&self) -> f32 {
        self.painter
            .ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
        0.625 + 0.375 * (self.time as f32 * TAU * 1.2).sin()
    }

    /// The MIDI learn context menu of a control mapped to `key`; picks land in `learn_acts`.
    fn learn_menu(&self, resp: &Response, key: &'static str) {
        let armed = self.learn.armed == Some(key);
        let mapped = self.learn_source(key).is_some();
        resp.context_menu(|ui| {
            let mut picked = None;
            if ui.button(Msg::LearnArm.t()).clicked() {
                picked = Some(if armed {
                    UiAction::LearnCancel
                } else {
                    UiAction::LearnArm(key)
                });
            }
            if ui
                .add_enabled(mapped, egui::Button::new(Msg::LearnClear.t()))
                .clicked()
            {
                picked = Some(UiAction::LearnClear(key));
            }
            if armed && ui.button(Msg::LearnCancel.t()).clicked() {
                picked = Some(UiAction::LearnCancel);
            }
            if let Some(a) = picked {
                self.learn_acts.borrow_mut().push(a);
                ui.close();
            }
        });
    }

    fn knob_resp(
        &self,
        ui: &mut Ui,
        id: Id,
        spot: KnobSpot,
        ring: &Ring,
        px_per_step: f32,
        tip: &str,
    ) -> (KnobOut, Response) {
        let c = self.pos(spot.cx, spot.cy);
        let r = self.s(spot.r);
        let hit = Rect::from_center_size(c, egui::vec2(r * 3.0, r * 3.0));
        let resp = ui.interact(hit, id, Sense::click_and_drag());
        let active = resp.dragged();
        let mut out = KnobOut::default();
        let mut steps = 0;
        if resp.dragged() {
            let key = id.with("drag");
            let amount = -resp.drag_delta().y;
            steps += ui.ctx().data_mut(|d| {
                d.get_temp_mut_or_default::<StepAccumulator>(key)
                    .feed(amount, px_per_step)
            });
        }
        if resp.hovered() {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            if dy != 0.0 {
                let key = id.with("wheel");
                steps += ui.ctx().data_mut(|d| {
                    d.get_temp_mut_or_default::<StepAccumulator>(key)
                        .feed(dy, 36.0)
                });
            }
        }
        out.steps = steps;
        out.reset = resp.double_clicked();
        self.paint_knob(c, r, ring, active || resp.hovered());
        let resp = resp
            .on_hover_cursor(CursorIcon::ResizeVertical)
            .on_hover_text(tip);
        (out, resp)
    }

    fn paint_knob(&self, c: Pos2, r: f32, ring: &Ring, bright: bool) {
        let p = self.painter;
        let pal = &self.pal;
        let dot_r = r * 1.36;
        let on = pal.amber;
        let off = mix(pal.chassis, pal.label_dim, 0.55);
        let dot = |angle: f32, lit: f32| {
            let pos = c + egui::vec2(angle.sin(), -angle.cos()) * dot_r;
            if lit > 0.02 {
                p.circle_filled(pos, self.s(4.6), on.gamma_multiply(0.14 * lit));
            }
            p.circle_filled(pos, self.s(2.0), mix(off, on, lit));
        };
        let angle = match ring {
            Ring::Range(norm) => {
                const N: usize = 13;
                for i in 0..N {
                    let t = i as f32 / (N - 1) as f32;
                    let lit = if t <= norm + 1e-4 { 1.0 } else { 0.0 };
                    dot(knob_angle(t), lit);
                }
                knob_angle(*norm)
            }
            Ring::Endless(phase) => {
                const N: usize = 16;
                let cur = ((phase * N as f32).round() as usize) % N;
                for i in 0..N {
                    let lit = if i == cur {
                        1.0
                    } else if (i + 1) % N == cur {
                        0.35
                    } else {
                        0.0
                    };
                    dot(i as f32 / N as f32 * TAU, lit);
                }
                phase * TAU
            }
        };
        p.circle_filled(
            c + egui::vec2(0.0, r * 0.12),
            r * 1.06,
            Color32::from_black_alpha(120),
        );
        p.circle_filled(c, r * 1.02, pal.knob);
        p.circle_stroke(c, r * 1.02, Stroke::new(self.s(1.0), pal.chassis_edge));
        for i in 0..24 {
            let a = i as f32 / 24.0 * TAU;
            let d = egui::vec2(a.sin(), -a.cos());
            p.line_segment(
                [c + d * r * 0.9, c + d * r * 0.99],
                Stroke::new(self.s(1.4), mix(pal.knob, pal.knob_hi, 0.7)),
            );
        }
        let top = if bright { 0.62 } else { 0.5 };
        p.circle_filled(c, r * 0.82, mix(pal.knob, pal.knob_hi, 0.35));
        p.circle_filled(
            c - egui::vec2(0.0, r * 0.05),
            r * 0.7,
            mix(pal.knob, pal.knob_hi, top),
        );
        p.circle_filled(
            c - egui::vec2(0.0, r * 0.1),
            r * 0.5,
            mix(pal.knob, pal.knob_hi, top * 0.85),
        );
        p.circle_stroke(
            c,
            r * 0.82,
            Stroke::new(self.s(1.0), mix(pal.knob, pal.knob_hi, 0.9)),
        );
        let d = egui::vec2(angle.sin(), -angle.cos());
        p.line_segment(
            [c + d * r * 0.22, c + d * r * 0.8],
            Stroke::new(self.s(5.0), Color32::from_black_alpha(80)),
        );
        p.line_segment(
            [c + d * r * 0.22, c + d * r * 0.8],
            Stroke::new(self.s(2.8), pal.amber),
        );
    }

    fn glow_text(
        &self,
        pos: Pos2,
        anchor: Align2,
        text: &str,
        font: FontId,
        color: Color32,
    ) -> Rect {
        let o = self.s(1.3);
        for d in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o)] {
            self.painter.text(
                pos + egui::vec2(d.0, d.1),
                anchor,
                text,
                font.clone(),
                color.gamma_multiply(0.22),
            );
        }
        self.painter.text(pos, anchor, text, font, color)
    }

    /// The amber monospace screen.
    pub fn screen(&self, bezel: R, area: R, t: &DisplayText, playing: bool, has_message: bool) {
        let p = self.painter;
        let pal = &self.pal;
        let outer = self.rect(bezel);
        p.rect_filled(outer, self.s(10.0), mix(pal.chassis_edge, pal.chassis, 0.3));
        p.rect_stroke(
            outer,
            self.s(10.0),
            Stroke::new(self.s(1.2), pal.chassis_edge),
            StrokeKind::Outside,
        );
        p.rect_stroke(
            outer,
            self.s(10.0),
            Stroke::new(self.s(1.0), mix(pal.chassis, pal.chassis_top, 0.5)),
            StrokeKind::Inside,
        );
        let scr = self.rect(area);
        p.rect_filled(scr, self.s(5.0), pal.screen_bg);
        let lines = (scr.height() / self.s(3.0)) as usize;
        for i in 0..lines {
            let y = scr.top() + i as f32 * self.s(3.0);
            p.line_segment(
                [Pos2::new(scr.left(), y), Pos2::new(scr.right(), y)],
                Stroke::new(self.s(0.6), Color32::from_black_alpha(60)),
            );
        }
        p.rect_stroke(
            scr,
            self.s(5.0),
            Stroke::new(self.s(2.0), Color32::from_black_alpha(160)),
            StrokeKind::Inside,
        );

        let (amber, dim) = (pal.amber, mix(pal.screen_bg, pal.amber, 0.45));
        let a = area;
        let tl = Align2::LEFT_TOP;
        let tr = Align2::RIGHT_TOP;
        p.text(
            self.pos(a.x + 14.0, a.y + 8.0),
            tl,
            Msg::Key.t(),
            self.mono(8.5),
            dim,
        );
        self.glow_text(
            self.pos(a.x + 12.0, a.y + 18.0),
            tl,
            &t.key,
            self.mono(46.0),
            amber,
        );
        self.glow_text(
            self.pos(a.x + 92.0, a.y + 26.0),
            tl,
            &t.scale,
            self.mono(14.0),
            amber,
        );
        p.text(
            self.pos(a.x + 92.0, a.y + 48.0),
            tl,
            &t.chord_type,
            self.mono(10.5),
            dim,
        );
        p.text(
            self.pos(a.x + 92.0 + 8.0 * 6.3 + 12.0, a.y + 48.0),
            tl,
            &t.style,
            self.mono(10.5),
            dim,
        );
        p.text(
            self.pos(a.right() - 14.0, a.y + 8.0),
            tr,
            "TEMPO",
            self.mono(8.5),
            dim,
        );
        self.glow_text(
            self.pos(a.right() - 58.0, a.y + 18.0),
            tr,
            &t.bpm,
            self.mono(46.0),
            amber,
        );
        p.text(
            self.pos(a.right() - 14.0, a.y + 40.0),
            tr,
            "BPM",
            self.mono(11.0),
            dim,
        );
        let ly = self.pos(0.0, a.y + 68.0).y;
        p.line_segment(
            [
                Pos2::new(scr.left() + self.s(12.0), ly),
                Pos2::new(scr.right() - self.s(12.0), ly),
            ],
            Stroke::new(self.s(1.0), mix(pal.screen_bg, pal.amber, 0.25)),
        );
        p.text(
            self.pos(a.x + 14.0, a.y + 73.0),
            tl,
            Msg::Chord.t(),
            self.mono(8.5),
            dim,
        );
        let chord_color = if playing { amber } else { dim };
        let k = crate::panel::chord_font_factor(&t.chord_name, &t.chord_numeral);
        let name = self.glow_text(
            self.pos(a.x + 12.0, a.y + 82.0 + 32.0 * (1.0 - k) * 0.5),
            tl,
            &t.chord_name,
            self.mono(32.0 * k),
            chord_color,
        );
        self.glow_text(
            Pos2::new(name.right() + self.s(10.0), name.top() + self.s(10.0 * k)),
            tl,
            &t.chord_numeral,
            self.mono(18.0 * k),
            chord_color,
        );
        let line_color = if playing { amber } else { dim };
        for (i, line) in [&t.pad_line, &t.bass_line, &t.arp_line]
            .into_iter()
            .enumerate()
        {
            p.text(
                self.pos(a.x + 196.0, a.y + 83.0 + 13.0 * i as f32),
                tl,
                line,
                self.mono(8.5),
                if line.ends_with("MUTE") {
                    dim
                } else {
                    line_color
                },
            );
        }
        p.text(
            self.pos(a.right() - 14.0, a.y + 73.0),
            tr,
            Msg::Bar.t(),
            self.mono(8.5),
            dim,
        );
        self.glow_text(
            self.pos(a.right() - 14.0, a.y + 82.0),
            tr,
            &t.bar,
            self.mono(28.0),
            chord_color,
        );
        let base = a.bottom() - 8.0;
        p.text(
            self.pos(a.right() - 14.0, base),
            Align2::RIGHT_CENTER,
            &t.position,
            self.mono(10.0),
            dim,
        );
        let show = !has_message || blink(self.time, 1.0);
        if show {
            let status_color = if playing || has_message { amber } else { dim };
            p.text(
                self.pos(a.x + 14.0, base),
                Align2::LEFT_CENTER,
                &t.status,
                self.mono(10.0),
                status_color,
            );
        }
    }
}

#[cfg(test)]
mod pad_size_tests {
    use super::*;

    #[test]
    fn short_numeral_keeps_full_size() {
        assert_eq!(numeral_size(48.5, "IV", true), 9.5);
        assert_eq!(numeral_size(80.0, "IV", false), 11.5);
    }

    #[test]
    fn longest_numeral_fits_compact_pad() {
        let size = numeral_size(48.5, "iiø7/vi", true);
        assert!(size >= 7.5);
        let longest = "SubV7/ii";
        let size = numeral_size(48.5, longest, true);
        assert!(size >= 7.5);
        assert!(longest.chars().count() as f32 * size * 0.58 <= 48.5 - 8.0 + 1e-3);
    }

    #[test]
    fn ten_char_name_fits_pad() {
        let size = pad_fit_size(48.5, "Ab7sus4/Eb");
        assert!(10.0 * size * 0.58 <= 48.5 - 8.0 + 1e-3);
    }

    #[test]
    fn longest_screen_chord_fits() {
        let k = crate::panel::chord_font_factor("Ab7sus4/Eb", "SubV7/ii");
        assert!(k > 0.4);
        let need = 10.0 * 32.0 * 0.6 * k + 8.0 * 18.0 * 0.6 * k;
        assert!(need <= crate::panel::CHORD_ROOM - 10.0 + 1e-3);
    }
}
