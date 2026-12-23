//! MilkDrop in the mini player: a panel under the equalizer and the playlist,
//! in the same window, drawn from the classic skin's `gen.bmp` as Winamp 5
//! framed it, around the frames another process draws (`classic/milkdrop`).
//!
//! Sharing the player's window, it moves with it for free. A double click (or its button)
//! gives it the whole screen, in a window of its own; Esc brings it back. The same window,
//! not full screen, opens from Settings too, beside the big window.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Color32, Context, Key, Modifiers, Rect, Sense};

use crate::classic::milkdrop::pane::{Picture, Stream, UV};
use crate::classic::milkdrop::{self, Presets, frames, host::Host};
use crate::classic::skin::layout::{self, Area};
use crate::classic::skin::{Sheet, generic};
use crate::classic::vis;

use super::deck::{Action, Deck};
use super::{View, drag};

/// Winamp's frame spells its titles with the skin's own letters.
const TITLE: &str = "MILKDROP";

/// The panel, its top left at the view's origin. Returns whether it moves by
/// itself.
pub(super) fn show(app: &mut Deck, view: &mut View, focused: bool) -> bool {
    let ctx = view.ui.ctx().clone();
    let width = layout::WINDOW_WIDTH;
    let height = super::clamped_panel(app.settings.milkdrop_height);
    read_keys(app, &ctx);

    // What the frame's sprites leave over between them.
    view.fill(0, 0, width, height, Color32::BLACK);
    let skin = view.skin;
    let letters = generic::letters(skin.sheet(Sheet::Gen), focused);
    let title_width = generic::title_width(&letters, TITLE);
    for (sprite, x, y) in generic::frame(width, height, title_width, focused) {
        view.sprite_at(sprite, x, y);
    }
    for (sprite, x, y) in generic::title(&letters, TITLE, width) {
        view.sprite_at(sprite, x, y);
    }

    let unit = view.unit;
    let inside = generic::inside(width, height);
    let inside_rect = view.rect(inside);
    let moving = picture(app, view, inside_rect, unit);

    let body = view.interact(inside, "milkdrop-body", Sense::click());
    if body.double_clicked() {
        app.actions.push(Action::MilkdropWindow { full: true });
    } else if body.secondary_clicked() {
        app.actions.push(Action::MilkdropEffect(1));
    }
    let bar = Area::new(0, 0, width, generic::TOP_HEIGHT);
    let title = view.interact(bar, "milkdrop-title", Sense::click_and_drag());
    if title.drag_started() {
        drag(view.ui);
    }
    if title.double_clicked() {
        app.actions.push(Action::MilkdropWindow { full: true });
    }
    let close_area = generic::close_button(width);
    let close = view.interact(close_area, "milkdrop-close", Sense::click());
    if close.is_pointer_button_down_on() {
        view.sprite(generic::CLOSE_PRESSED, close_area);
    }
    if close.clicked() {
        app.settings.milkdrop_open ^= true;
    }
    let big = generic::full_screen_button(width);
    let [r, g, b] = generic::title_colour(skin.sheet(Sheet::Gen), focused);
    for (x, y, across, down) in generic::FULL_SCREEN_GLYPH {
        view.fill(
            big.x + x,
            big.y + y,
            across,
            down,
            Color32::from_rgb(r, g, b),
        );
    }
    if view
        .interact(big, "milkdrop-full-screen", Sense::click())
        .on_hover_text(tr!("classic-milkdrop-full-screen"))
        .clicked()
    {
        app.actions.push(Action::MilkdropWindow { full: true });
    }
    grip(app, view, width, height);
    moving
}

/// The corner that makes the panel, and the window with it, taller, in whole
/// skin pixels so the frame's tiles stay crisp.
fn grip(app: &mut Deck, view: &mut View, width: u32, height: u32) {
    let response = view
        .interact(generic::grip(width, height), "milkdrop-grip", Sense::drag())
        .on_hover_cursor(egui::CursorIcon::ResizeVertical);
    if response.dragged() {
        app.state.milkdrop_resize += response.drag_delta().y / view.unit;
        let steps = app.state.milkdrop_resize.trunc();
        app.state.milkdrop_resize -= steps;
        if steps != 0.0 {
            let wanted = (i64::from(height) + steps as i64).max(0) as u32;
            app.settings.milkdrop_height = super::clamped_panel(wanted);
        }
    }
    if response.drag_stopped() {
        app.state.milkdrop_resize = 0.0;
    }
}

/// The picture, or bars until there is one. Returns whether it moves by itself.
fn picture(app: &mut Deck, view: &mut View, inside: Rect, unit: f32) -> bool {
    let ctx = view.ui.ctx().clone();
    // Its own window has it meanwhile: one picture at a time.
    if !app.milkdrop.window_open() {
        let pixels = inside.size() * ctx.pixels_per_point();
        let stream = app.milkdrop.stream.get_or_insert_with(|| Stream::new(Arc::clone(crate::classic::tap())));
        if let Picture::Frame(texture) = stream.show(&ctx, [pixels.x, pixels.y], 1, frames::PANE_SIDE) {
            view.ui.painter().image(texture, inside, UV, Color32::WHITE);
            return true;
        }
    }
    let background = generic::window_background(view.skin.sheet(Sheet::GenEx)).map_or(Color32::BLACK, |[r, g, b]| Color32::from_rgb(r, g, b));
    view.ui.painter().rect_filled(inside, 0.0, background);
    let sounding = app.sounding();
    let samples = if sounding { crate::classic::tap().window(vis::FFT_SAMPLES, vis::LAG) } else { vec![0.0; vis::FFT_SAMPLES] };
    let bars = app.milkdrop.bars.step(&samples, Instant::now());
    let width = inside.width() / vis::BARS as f32;
    for (index, bar) in bars.iter().enumerate() {
        let tall = inside.height() * f32::from(bar.height) / f32::from(vis::ROWS);
        let [r, g, b] = view.skin.vis_colors[2 + usize::from(vis::ROWS.saturating_sub(bar.height)).min(15)];
        let left = inside.left() + width * index as f32;
        let rect = Rect::from_min_max(egui::pos2(left, inside.bottom() - tall), egui::pos2(left + width - unit, inside.bottom()));
        view.ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(r, g, b));
    }
    sounding || !app.milkdrop.bars.settled()
}

/// The keys its own window has for what it shows.
fn read_keys(app: &mut Deck, ctx: &Context) {
    let pressed = |key: Key| ctx.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    if pressed(Key::Escape) {
        app.settings.milkdrop_open ^= true;
    }
    if pressed(Key::N) {
        app.actions.push(Action::MilkdropEffect(1));
    }
    if pressed(Key::P) {
        app.actions.push(Action::MilkdropEffect(-1));
    }
}

/// MilkDrop as the app runs it: the panel's frames, its own window, and its presets.
#[derive(Default)]
pub struct MilkDrop {
    stream: Option<Stream>,
    host: Option<Host>,
    /// Its window, while it's wanted: for the whole screen from the panel (`true`), whose
    /// Esc goes back to it, or a plain one.
    window: Option<bool>,
    presets: Presets,
    bars: vis::Analyser,
    /// The presets couldn't be fetched: not again until it's next opened.
    failed: bool,
}

impl MilkDrop {
    pub fn window_open(&self) -> bool {
        self.window.is_some()
    }

    /// Open the window, or close it.
    pub fn set_window(&mut self, window: Option<bool>) {
        self.window = window;
        self.failed = false;
    }

    pub fn step(&self, by: i32) {
        if let Some(stream) = &self.stream {
            stream.step(by);
        }
    }

    /// The big window is back: the panel's texture goes.
    pub fn forget(&mut self) {
        if let Some(stream) = &mut self.stream {
            stream.forget_texture();
        }
    }
}

/// Once a frame, whatever is on screen: start and stop what draws, fetch the presets the
/// first time, and take what its window's keys asked of the player.
pub(super) fn sync(app: &mut Deck, ctx: &Context, folder: PathBuf) {
    let md = &mut app.milkdrop;
    let mut opened = md.stream.as_mut().is_some_and(Stream::take_opened);
    if opened {
        md.failed = false;
    }
    let mut say = None;
    match md.presets.poll() {
        Some(Ok(_)) => {
            if let Some(stream) = &mut md.stream {
                stream.presets_arrived();
            }
            say = Some(tr!("classic-milkdrop-ready").to_owned());
        }
        Some(Err(error)) => {
            log::warn!("milkdrop: couldn't fetch the presets: {error}");
            md.failed = true;
            say = Some(tr!("classic-milkdrop-failed").to_owned());
        }
        None => {}
    }
    if let Some(stream) = &mut md.stream {
        stream.tick(&folder, milkdrop::DEFAULT_FPS, milkdrop::DEFAULT_SECONDS, false);
    }
    if let Some(full) = md.window {
        let host = md.host.get_or_insert_with(|| Host::new(Arc::clone(crate::classic::tap())));
        // With nothing to draw yet, it opens once the presets are here.
        if !host.is_running() && md.presets.downloading().is_none() {
            if milkdrop::has_presets(&folder) {
                host.open(&folder, app.settings.milkdrop_size, app.settings.milkdrop_pos, full, milkdrop::DEFAULT_FPS, milkdrop::DEFAULT_SECONDS, 1);
                if !host.is_running() {
                    md.window = None;
                }
            } else if md.failed {
                md.window = None;
            } else {
                opened = true;
            }
        }
        host.song(app.now.as_ref().map(|now| vec![now.title.clone(), now.subtitle.clone(), String::new()]));
        let poll = host.poll();
        if let Some(size) = poll.size.filter(|_| !full) {
            app.settings.milkdrop_size = size;
        }
        if let Some(pos) = poll.pos.filter(|_| !full) {
            app.settings.milkdrop_pos = Some(pos);
        }
        // Esc in full screen: back to the panel it came from.
        if poll.closed || (full && poll.fullscreen == Some(false)) {
            host.close();
            md.window = None;
        }
        let volume = app.volume;
        app.actions.extend(poll.commands.iter().filter_map(|command| match command.as_str() {
            "previous" => Some(Action::Previous),
            "next" => Some(Action::Next),
            "play-pause" => Some(Action::TogglePlay),
            "shuffle" => Some(Action::ToggleShuffle),
            "volume-up" => Some(Action::SetVolume((volume + 5).min(100))),
            "volume-down" => Some(Action::SetVolume(volume.saturating_sub(5))),
            _ => None,
        }));
        // What its window says is looked at even while nothing else draws.
        ctx.request_repaint_after(Duration::from_millis(200));
    } else if let Some(host) = md.host.as_mut().filter(|host| host.is_running()) {
        host.close();
    }
    if opened && !md.failed && md.presets.downloading().is_none() && !milkdrop::has_presets(&folder) {
        md.presets.download_missing(folder, ctx.clone());
        say = Some(tr!("classic-milkdrop-fetching").to_owned());
    }
    if let Some(say) = say {
        app.say(say);
    }
}
