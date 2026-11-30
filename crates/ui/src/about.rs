//! The About window, opened from the header.

use egui::{Align2, Context};
use impro_model::i18n::Msg;

pub const REPOSITORY: &str = "https://github.com/ttajmajer/improwizator";
pub const AUTHOR: &str = "Tomasz Tajmajer";

/// The About window.
pub fn about(ctx: &Context, open: &mut bool) {
    egui::Window::new(Msg::AboutTitle.t())
        .id(egui::Id::unique("about_window"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Improwizator");
            ui.label(format!(
                "{} {}",
                Msg::AboutVersion.t(),
                env!("CARGO_PKG_VERSION")
            ));
            ui.add_space(6.0);
            ui.label(Msg::AboutDescription.t());
            ui.add_space(6.0);
            ui.label(format!("{}: {AUTHOR}", Msg::AboutAuthor.t()));
            ui.label(Msg::AboutLicense.t());
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}:", Msg::AboutRepository.t()));
                ui.monospace(REPOSITORY);
            });
            ui.add_space(6.0);
            ui.weak(Msg::AboutLibraries.t());
        });
}
