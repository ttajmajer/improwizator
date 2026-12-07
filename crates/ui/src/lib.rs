//! The Improwizator front panel drawn with egui, shared by the desktop app and the plugin
//! editors. Needs only an `egui::Context`: no window system, no MIDI.
//!
//! [`Panel::show`] paints the panel from a [`PanelView`] of the state, applies the user's edits
//! to the [`Setup`](impro_model::logic_parts::Setup) and the accept mode, and returns the
//! [`UiAction`]s the host has to carry out. [`PanelHost`] tells which controls the host offers.

pub mod about;
mod front;
pub mod panel;
pub mod panel_parts;
mod parts_ui;
pub mod theme;
pub mod widgets;

pub use front::{learn_keys, LearnNotice, LearnView, Panel, PanelHost, PanelView, UiAction};

/// `IMPRO_THEME=light|dark` forces a variant; otherwise the system theme is used.
pub fn theme_from_env() -> egui::ThemePreference {
    match std::env::var("IMPRO_THEME").as_deref() {
        Ok("light") => egui::ThemePreference::Light,
        Ok("dark") => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    }
}

/// Prepares a context for the panel: the theme variant (the panel uses egui's default fonts).
pub fn setup_context(ctx: &egui::Context, theme: egui::ThemePreference) {
    ctx.set_theme(theme);
}
