//! The window that picks the MIDI output port of each part (opened from the header).

use eframe::egui::{self, Align2, RichText};
use impro_model::i18n::{self, Msg};
use midi::{find_port, OutputKind, PortTarget};

use crate::midi_learn::InputChange;

/// The outputs the app opens, in port order (the clock port is not used by the app).
pub const KINDS: [OutputKind; 3] = [OutputKind::Pad, OutputKind::Bass, OutputKind::Arp];

pub fn kind_label(kind: OutputKind) -> &'static str {
    match kind {
        OutputKind::Pad => "PAD",
        OutputKind::Bass => "BASS",
        OutputKind::Arp => "ARP",
        OutputKind::Sync => "SYNC",
    }
}

/// `PAD, ARP`.
pub fn kinds_text(kinds: &[OutputKind]) -> String {
    kinds
        .iter()
        .map(|&k| kind_label(k))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a combo box shows for `target`.
fn target_text(kind: OutputKind, target: &PortTarget, available: &[String]) -> String {
    match target {
        PortTarget::Virtual => format!("{}: {}", Msg::PortVirtual.t(), kind.virtual_name()),
        PortTarget::System(name) if find_port(name, available).is_some() => name.clone(),
        PortTarget::System(name) => format!("{name} ({})", Msg::PortMissing.t()),
    }
}

/// The MIDI outputs window: one port per output, applied at the next START.
pub struct PortsWindow {
    pub open: bool,
    /// The chosen port of each output of [`KINDS`].
    pub wanted: Vec<PortTarget>,
    available: Vec<String>,
    list_error: Option<String>,
}

impl PortsWindow {
    pub fn new() -> Self {
        Self {
            open: false,
            wanted: vec![PortTarget::Virtual; KINDS.len()],
            available: Vec::new(),
            list_error: None,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.refresh();
        }
    }

    pub fn refresh(&mut self) {
        match midi::system_output_ports() {
            Ok(ports) => {
                self.available = ports;
                self.list_error = None;
            }
            Err(e) => {
                self.available.clear();
                self.list_error = Some(e.to_string());
            }
        }
    }

    /// `playing` locks the choice; `fallbacks` are the outputs whose chosen port was missing
    /// at the last START.
    pub fn show(&mut self, ctx: &egui::Context, playing: bool, fallbacks: &[OutputKind]) {
        let mut open = self.open;
        egui::Window::new(Msg::PortsTitle.t())
            .id(egui::Id::unique("midi_ports_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| self.contents(ui, playing, fallbacks));
        self.open = open;
    }

    fn contents(&mut self, ui: &mut egui::Ui, playing: bool, fallbacks: &[OutputKind]) {
        ui.set_max_width(460.0);
        ui.label(Msg::PortsIntro.t());
        ui.add_space(6.0);
        egui::Grid::new("midi_ports_grid")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for (i, kind) in KINDS.into_iter().enumerate() {
                    ui.label(RichText::new(kind_label(kind)).strong());
                    self.combo(ui, i, kind, playing);
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button(Msg::PortsRefresh.t())
                .on_hover_text(Msg::TipPortsRefresh.t())
                .clicked()
            {
                self.refresh();
            }
            if let Some(e) = &self.list_error {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    i18n::ports_list_error(i18n::lang(), e),
                );
            } else if self.available.is_empty() {
                ui.weak(Msg::PortsNone.t());
            }
        });
        if !fallbacks.is_empty() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                i18n::port_fallback(i18n::lang(), &kinds_text(fallbacks)),
            );
        }
        ui.weak(if playing {
            Msg::PortsLocked.t()
        } else {
            Msg::PortsTakesEffect.t()
        });
    }

    fn combo(&mut self, ui: &mut egui::Ui, i: usize, kind: OutputKind, playing: bool) {
        let target = &mut self.wanted[i];
        let selected = target_text(kind, target, &self.available);
        let resp = ui.add_enabled_ui(!playing, |ui| {
            egui::ComboBox::from_id_salt(("midi_port", i))
                .width(320.0)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        target,
                        PortTarget::Virtual,
                        target_text(kind, &PortTarget::Virtual, &[]),
                    );
                    if !self.available.is_empty() {
                        ui.separator();
                        ui.weak(Msg::PortsSystem.t());
                    }
                    for name in &self.available {
                        ui.selectable_value(target, PortTarget::System(name.clone()), name);
                    }
                })
        });
        resp.response.on_disabled_hover_text(Msg::PortsLocked.t());
    }
}

/// One choice of the MIDI input window: what selecting it asks for, its text, whether it is the
/// current one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputRow {
    pub port: Option<String>,
    pub text: String,
    pub selected: bool,
}

/// The virtual port, then every system port; a wanted port that is not listed comes last,
/// marked as missing (the app reads the virtual port meanwhile).
pub fn input_rows(wanted: Option<&str>, available: &[String]) -> Vec<InputRow> {
    let mut rows = vec![InputRow {
        port: None,
        text: Msg::MidiInVirtual.t().to_string(),
        selected: wanted.is_none(),
    }];
    rows.extend(available.iter().map(|name| InputRow {
        port: Some(name.clone()),
        text: name.clone(),
        selected: wanted == Some(name.as_str()),
    }));
    if let Some(name) = wanted.filter(|w| find_port(w, available).is_none()) {
        rows.push(InputRow {
            port: Some(name.to_string()),
            text: format!("{name} ({})", Msg::PortMissing.t()),
            selected: true,
        });
    }
    rows
}

/// What the MIDI input window shows of the learn state.
#[derive(Debug, Clone, Copy)]
pub struct InputState<'a> {
    pub wanted: Option<&'a str>,
    pub omni: bool,
    pub mappings: usize,
}

/// The MIDI input window (opened from the header): the port MIDI learn reads, OMNI, CLEAR ALL.
pub struct MidiInWindow {
    pub open: bool,
    available: Vec<String>,
    list_error: Option<String>,
}

impl MidiInWindow {
    pub fn new() -> Self {
        Self {
            open: false,
            available: Vec::new(),
            list_error: None,
        }
    }

    /// The ports the system lists now, or why it cannot.
    pub fn set_ports(&mut self, ports: Result<Vec<String>, String>) {
        match ports {
            Ok(ports) => {
                self.available = ports;
                self.list_error = None;
            }
            Err(e) => {
                self.available.clear();
                self.list_error = Some(e);
            }
        }
    }

    /// Draws the window while it is open; returns what the user changed.
    pub fn show(&mut self, ctx: &egui::Context, state: InputState) -> Vec<InputChange> {
        let mut changes = Vec::new();
        let mut open = self.open;
        egui::Window::new(Msg::MidiInTitle.t())
            .id(egui::Id::unique("midi_in_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| self.contents(ui, state, &mut changes));
        self.open = open;
        changes
    }

    fn contents(&self, ui: &mut egui::Ui, state: InputState, changes: &mut Vec<InputChange>) {
        ui.set_max_width(460.0);
        ui.label(Msg::MidiInIntro.t());
        ui.add_space(6.0);
        for row in input_rows(state.wanted, &self.available) {
            if ui.radio(row.selected, row.text).clicked() && !row.selected {
                changes.push(InputChange::Select(row.port));
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui
                .button(Msg::PortsRefresh.t())
                .on_hover_text(Msg::TipPortsRefresh.t())
                .clicked()
            {
                changes.push(InputChange::Refresh);
            }
            if let Some(e) = &self.list_error {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    i18n::ports_list_error(i18n::lang(), e),
                );
            } else if self.available.is_empty() {
                ui.weak(Msg::PortsNone.t());
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let mut omni = state.omni;
            if ui
                .checkbox(&mut omni, Msg::MidiInOmni.t())
                .on_hover_text(Msg::TipMidiInOmni.t())
                .changed()
            {
                changes.push(InputChange::Omni(omni));
            }
            ui.separator();
            ui.label(i18n::midi_in_mappings(i18n::lang(), state.mappings));
            let clear = ui
                .add_enabled(
                    state.mappings > 0,
                    egui::Button::new(Msg::MidiInClearAll.t()),
                )
                .on_hover_text(Msg::TipMidiInClearAll.t());
            if clear.clicked() {
                changes.push(InputChange::ClearAll);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_virtual_port_is_first_and_selected_without_a_wanted_port() {
        let ports = vec!["Keys:out 20:0".to_string()];
        let rows = input_rows(None, &ports);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].port.clone(), rows[0].selected), (None, true));
        assert_eq!(rows[1].port.as_deref(), Some("Keys:out 20:0"));
        assert!(!rows[1].selected);
    }

    #[test]
    fn a_listed_wanted_port_is_the_selected_row() {
        let ports = vec!["A:1".to_string(), "Keys:out 20:0".to_string()];
        let rows = input_rows(Some("Keys:out 20:0"), &ports);
        let selected: Vec<_> = rows.iter().filter(|r| r.selected).collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].port.as_deref(), Some("Keys:out 20:0"));
    }

    #[test]
    fn a_missing_wanted_port_is_added_and_marked() {
        let rows = input_rows(Some("Gone:out 1:0"), &["A:1".to_string()]);
        let last = rows.last().unwrap();
        assert!(
            last.selected && last.text.starts_with("Gone:out 1:0 ("),
            "{last:?}"
        );
        assert_eq!(rows.iter().filter(|r| r.selected).count(), 1);
    }

    #[test]
    fn kinds_are_the_three_part_ports_in_order() {
        let ports: Vec<_> = KINDS.iter().map(|k| k.port()).collect();
        assert_eq!(ports, [0, 1, 2]);
        assert_eq!(kinds_text(&[OutputKind::Pad, OutputKind::Arp]), "PAD, ARP");
    }

    #[test]
    fn a_missing_system_port_is_marked_in_the_combo() {
        let available = vec!["Synth:in 24:0".to_string()];
        let v = target_text(OutputKind::Bass, &PortTarget::Virtual, &available);
        assert!(v.ends_with("improwizator-bass:bass"), "{v}");
        let found = PortTarget::System("Synth:in 24:0".into());
        assert_eq!(
            target_text(OutputKind::Pad, &found, &available),
            "Synth:in 24:0"
        );
        let gone = PortTarget::System("Gone:in 1:0".into());
        let t = target_text(OutputKind::Pad, &gone, &available);
        assert!(t.starts_with("Gone:in 1:0 (") && t.ends_with(')'), "{t}");
    }
}
