//! Setting up Spotify's own player (`crate::soloist`): its key, and picking it in Spotify.

use eframe::egui;

use super::{App, notes, widgets};
use crate::backend::Req;
use crate::soloist::{DEVICE, KEY_PAGE, Status, status};
use crate::theme;

#[derive(Default)]
pub(super) struct Setup {
    open: bool,
    key: String,
    /// Another key is to be typed while the player waits to be picked.
    another: bool,
}

impl App {
    /// The setup, while it's asked for (`soloist::take_ask`) and until the player is ready.
    pub(super) fn soloist_setup(&mut self, ctx: &egui::Context) {
        self.soloist.open |= crate::soloist::take_ask();
        if !self.soloist.open {
            return;
        }
        let now = status();
        if now == Status::Ready {
            self.soloist = Setup::default();
            self.toast(crate::tr!("spotify-setup-done"));
            return;
        }
        // The player says how it's doing on its own time.
        ctx.request_repaint_after(std::time::Duration::from_millis(300));
        let id = egui::Id::unique("soloist-setup");
        widgets::modal_extras(ctx, id);
        let Setup { key, another, .. } = &mut self.soloist;
        if now != Status::Pairing {
            *another = false;
        }
        let modal = egui::Modal::new(id).frame(notes::surface()).backdrop_color(theme::shade(0.55)).show(ctx, |ui| {
            ui.set_width(460.0_f32.min(ctx.content_rect().width() - 48.0));
            egui::Frame::new().inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 22 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                ui.label(egui::RichText::new(crate::tr!("spotify-setup-title")).font(theme::bold(22.0)).color(theme::text()));
                ui.add_space(14.0);
                let note = |ui: &mut egui::Ui, text: &str| widgets::note(ui, text, theme::regular(14.0), theme::text_dim());
                let mut ask = None;
                match &now {
                    Status::Pairing if !*another => drop(note(ui, &crate::tr!("spotify-setup-pair", device = DEVICE))),
                    Status::NeedsKey | Status::Failed(_) | Status::Pairing => {
                        if let Status::Failed(why) = &now {
                            widgets::note(ui, why, theme::semibold(14.0), theme::text());
                            ui.add_space(10.0);
                        }
                        if super::account::cookie_paste_box(ui, key, crate::tr!("spotify-setup-key"), crate::tr!("spotify-setup-key-hint"), KEY_PAGE, false) {
                            ask = Some(Req::SoloistKey(std::mem::take(key)));
                        }
                    }
                    Status::Missing => drop(note(ui, crate::tr!("spotify-setup-missing"))),
                    Status::Starting | Status::Off | Status::Ready => drop(note(ui, crate::tr!("spotify-setup-starting"))),
                }
                ui.add_space(20.0);
                let mut close = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    close = widgets::pill(ui, crate::tr!("ui-cancel"), None, false).clicked();
                    if matches!(now, Status::Failed(_) | Status::Missing) && widgets::pill(ui, crate::tr!("spotify-setup-again"), None, false).clicked() {
                        ask = Some(Req::Soloist);
                    }
                    if now == Status::Pairing && !*another && widgets::pill(ui, crate::tr!("spotify-setup-another"), None, false).clicked() {
                        *another = true;
                    }
                });
                (ask, close)
            }).inner
        });
        let dismissed = modal.should_close();
        let (ask, close) = modal.inner;
        if let Some(req) = ask {
            self.backend.request(req);
        }
        if close || dismissed {
            self.soloist = Setup::default();
        }
    }
}
