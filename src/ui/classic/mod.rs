//! The classic mini player: Winamp's, drawn from a skin of its own (Spotifast's, with Aeri's
//! name), from Spotifast (`src/classic/LICENSE-spotifast.txt`). It's the app's window, as the
//! strip and the pill are (`ui/mini.rs`); its equalizer, playlist and MilkDrop hang under it
//! in the same window, and stay with it.
//!
//! The skin is drawn at a whole number of screen pixels for each of its own. The windows here
//! read a `Deck` and leave their `Action`s in it; `glue.rs` has the app's side of both.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Color32, Id, Pos2, Rect, Response, Sense, TextureId, Ui, Vec2, pos2, vec2};

use crate::classic::skin::generic;
use crate::classic::skin::layout::{self, Area};
use crate::classic::skin::{Mask, Sheet, Skin, Sprite, font, sprites};
use crate::classic::vis;

mod deck;
mod equalizer;
mod glue;
#[cfg(windows)]
mod milkdrop;
mod playlist;
mod walkers;

pub use deck::{Deck, Settings, Theme};
pub(super) use glue::{show as show_in, tick};
use deck::{Action, MAX_SCALE, NowPlaying, VisMode, clock};

enum SliderEvent {
    None,
    Dragging(f32),
    Committed(f32),
}

/// Whole notches the wheel turned over `response`, up being positive.
fn wheel_notches(ui: &Ui, response: &Response) -> i32 {
    if !response.contains_pointer() {
        return 0;
    }
    let turned: f32 = ui.input(|i| {
        i.events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => delta.y / 40.0,
                egui::Event::MouseWheel { delta, .. } if delta.y.abs() >= 1.0 => delta.y.signum(),
                egui::Event::MouseWheel { delta, .. } => delta.y,
                _ => 0.0,
            })
            .sum()
    });
    let id = Id::unique("classic-wheel");
    ui.data_mut(|d| {
        let total = d.get_temp::<f32>(id).unwrap_or(0.0) + turned;
        d.insert_temp(id, total.fract());
        total.trunc() as i32
    })
}

/// Hand the window to the system to move.
fn drag(ui: &Ui) {
    let from = ui.input(|i| i.pointer.press_origin().map(|p| p * i.pixels_per_point()));
    if !from.is_some_and(|p| crate::fullscreen::start_drag((p.x.round() as i32, p.y.round() as i32))) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// The MilkDrop panel's height in skin pixels. It is as wide as the player:
/// the window has no background of its own to fill beside a wider panel.
pub(crate) fn clamped_panel(height: u32) -> u32 {
    height.clamp(generic::MIN_HEIGHT, MILKDROP_PANEL_MAX)
}

/// The tallest the panel grows, in skin pixels.
const MILKDROP_PANEL_MAX: u32 = 960;

/// The panel's height in the stack, if it is open in this build.
fn docked_milkdrop(settings: &Settings) -> Option<u32> {
    (cfg!(windows) && settings.milkdrop_open)
        .then(|| clamped_panel(settings.milkdrop_height))
}

/// The stack's height in skin pixels: the main window, and the equalizer,
/// the playlist and MilkDrop under it, whichever are open.
fn stack_height(settings: &Settings) -> u32 {
    let mut height = if settings.shaded {
        layout::SHADE_HEIGHT
    } else {
        layout::WINDOW_HEIGHT + settings.band
    };
    if settings.eq_open {
        height += if settings.eq_shaded {
            layout::EQ_SHADE_HEIGHT
        } else {
            layout::EQ_HEIGHT
        };
    }
    if settings.playlist_open {
        height += if settings.playlist_shaded {
            layout::PLAYLIST_SHADE_HEIGHT
        } else {
            settings
                .playlist_height
                .clamp(layout::PLAYLIST_MIN_HEIGHT, layout::PLAYLIST_MAX_HEIGHT)
        };
    }
    if let Some(panel) = docked_milkdrop(settings) {
        height += panel;
    }
    height
}

/// The window's size in logical points, for the given points per skin
/// pixel.
pub fn window_size(settings: &Settings, unit: f32) -> Vec2 {
    vec2(layout::WINDOW_WIDTH as f32, stack_height(settings) as f32) * unit
}

/// Logical points per skin pixel: a whole number of screen pixels, unless
/// the window straddles two displays whose scales would make it flip
/// between them (see [`UnitGuard`]).
pub fn unit(settings: &Settings, ctx: &egui::Context) -> f32 {
    let pixels_per_point = ctx.pixels_per_point();
    let natural = settings.scale(pixels_per_point) as f32 / pixels_per_point;
    let id = Id::unique(("classic-unit", ctx.viewport_id()));
    let (position, now) = ctx.input(|input| {
        let position = input.viewport().outer_rect.map(|rect| rect.min);
        (position, input.time)
    });
    let mut guard: UnitGuard = ctx.data(|data| data.get_temp(id)).unwrap_or_default();
    let unit = guard.settle(pixels_per_point, natural, position, now);
    ctx.data_mut(|data| data.insert_temp(id, guard));
    unit
}

/// A scale change that undoes the one before within this many seconds is
/// the window's own resize moving it across a display seam, not the user.
const SCALE_FLIP_SECONDS: f64 = 1.0;

/// Keeps a window parked across two differently scaled displays from
/// resizing forever (#1424).
///
/// Fitting the window to a new scale changes its size, and the bigger or
/// smaller window can then lie mostly on the other display, which brings
/// the first scale back, and so on, every frame. When a scale change undoes
/// the previous one that quickly, the window keeps the size it has: the
/// skin is then drawn at that size on the display that won, perhaps at an
/// uneven number of screen pixels, until the window is moved, the scale
/// changes again or the skin's size is changed.
#[derive(Clone, Copy, Default)]
struct UnitGuard {
    /// The points per pixel the unit is for, and the unit.
    shown: Option<(f32, f32)>,
    /// The points per pixel before the last change that resized the window,
    /// and when it changed.
    before: Option<(f32, f64)>,
    held: Option<Held>,
}

#[derive(Clone, Copy)]
struct Held {
    pixels_per_point: f32,
    natural: f32,
    position: Option<Pos2>,
}

impl UnitGuard {
    /// The unit to draw and fit the window with, given the display's scale
    /// and the unit that scale would have on its own.
    fn settle(
        &mut self,
        pixels_per_point: f32,
        natural: f32,
        position: Option<Pos2>,
        now: f64,
    ) -> f32 {
        let same = |a: f32, b: f32| (a - b).abs() < 1e-3;
        if let Some(held) = self.held {
            // Wayland reports no positions; there only a new scale or size
            // lets go.
            let moved = matches!(
                (held.position, position),
                (Some(at), Some(now)) if (at - now).length() > 2.0
            );
            if let Some((_, unit)) = self.shown
                && !moved
                && same(pixels_per_point, held.pixels_per_point)
                && same(natural, held.natural)
            {
                return unit;
            }
            self.held = None;
            self.before = None;
            if let Some(shown) = &mut self.shown {
                shown.0 = held.pixels_per_point;
            }
        }
        let Some((shown, unit)) = self.shown else {
            self.shown = Some((pixels_per_point, natural));
            return natural;
        };
        if !same(shown, pixels_per_point) && !same(unit, natural) {
            if let Some((before, at)) = self.before
                && same(before, pixels_per_point)
                && now - at < SCALE_FLIP_SECONDS
            {
                self.held = Some(Held {
                    pixels_per_point,
                    natural,
                    position,
                });
                return unit;
            }
            self.before = Some((shown, now));
        }
        self.shown = Some((pixels_per_point, natural));
        natural
    }
}

/// Draws the skin's sprites into the window and reads the pointer against
/// the skin's layout.
struct View<'a> {
    ui: &'a mut Ui,
    origin: Pos2,
    unit: f32,
    skin: &'a Skin,
    textures: &'a HashMap<Sheet, TextureId>,
    /// The window's shape, when the skin is not a rectangle: nothing is
    /// painted outside it.
    mask: Option<&'a Mask>,
}

impl View<'_> {
    fn rect(&self, area: Area) -> Rect {
        Rect::from_min_size(
            self.origin + vec2(area.x as f32, area.y as f32) * self.unit,
            vec2(area.width as f32, area.height as f32) * self.unit,
        )
    }

    /// A pointer position as a skin x coordinate.
    fn skin_x(&self, pos: Pos2) -> f32 {
        (pos.x - self.origin.x) / self.unit
    }

    fn paint(&self, painter: &egui::Painter, sprite: Sprite, x: u32, y: u32) {
        let Some((bitmap, clipped)) = self.skin.sprite(sprite) else {
            return;
        };
        let Some(&texture) = self.textures.get(&sprite.sheet) else {
            return;
        };
        let (width, height) = (bitmap.width as f32, bitmap.height as f32);
        // A piece of the sprite, `dx` in and `columns` wide, on one row or
        // all of them.
        let piece = |dx: u32, dy: u32, columns: u32, rows: u32| {
            let uv = Rect::from_min_max(
                pos2(
                    (clipped.x + dx) as f32 / width,
                    (clipped.y + dy) as f32 / height,
                ),
                pos2(
                    (clipped.x + dx + columns) as f32 / width,
                    (clipped.y + dy + rows) as f32 / height,
                ),
            );
            let dest = Rect::from_min_size(
                self.origin + vec2((x + dx) as f32, (y + dy) as f32) * self.unit,
                vec2(columns as f32, rows as f32) * self.unit,
            );
            painter.image(texture, dest, uv, Color32::WHITE);
        };
        match self.mask {
            None => piece(0, 0, clipped.width, clipped.height),
            Some(mask) => {
                for dy in 0..clipped.height {
                    for (start, end) in mask.spans(y + dy) {
                        let from = (*start).max(x);
                        let to = (*end).min(x + clipped.width);
                        if to > from {
                            piece(from - x, dy, to - from, 1);
                        }
                    }
                }
            }
        }
    }

    fn sprite_at(&self, sprite: Sprite, x: u32, y: u32) {
        self.paint(self.ui.painter(), sprite, x, y);
    }

    /// A sprite cut to an area, for tiles that run past the edge.
    fn sprite_clipped(&self, sprite: Sprite, x: u32, y: u32, clip: Area) {
        let clip = self.rect(clip).intersect(self.ui.clip_rect());
        let painter = self.ui.painter().with_clip_rect(clip);
        self.paint(&painter, sprite, x, y);
    }

    /// A block of skin pixels in one colour.
    fn fill(&self, x: u32, y: u32, width: u32, height: u32, color: Color32) {
        let block = |x: u32, y: u32, width: u32, height: u32| {
            let rect = Rect::from_min_size(
                self.origin + vec2(x as f32, y as f32) * self.unit,
                vec2(width as f32, height as f32) * self.unit,
            );
            self.ui.painter().rect_filled(rect, 0.0, color);
        };
        match self.mask {
            None => block(x, y, width, height),
            Some(mask) => {
                for row in y..y + height {
                    for (start, end) in mask.spans(row) {
                        let from = (*start).max(x);
                        let to = (*end).min(x + width);
                        if to > from {
                            block(from, row, to - from, 1);
                        }
                    }
                }
            }
        }
    }

    fn sprite(&self, sprite: Sprite, area: Area) {
        self.sprite_at(sprite, area.x, area.y);
    }

    /// A line of the skin's bitmap font, cut off at the area's edge.
    fn text(&self, text: &str, area: Area) {
        let clip = self.rect(area).intersect(self.ui.clip_rect());
        let painter = self.ui.painter().with_clip_rect(clip);
        for (index, character) in text.chars().enumerate() {
            let x = area.x + 5 * index as u32;
            if x >= area.x + area.width {
                break;
            }
            self.paint(&painter, font::glyph(character), x, area.y);
        }
    }

    fn interact(&mut self, area: Area, id: &str, sense: Sense) -> Response {
        let rect = self.rect(area);
        self.ui.interact(rect, Id::unique(("classic", id)), sense)
    }

    /// A button drawn pressed while the pointer holds it down.
    fn button(&mut self, area: Area, normal: Sprite, pressed: Sprite, id: &str) -> Response {
        let response = self.interact(area, id, Sense::click());
        let sprite = if response.is_pointer_button_down_on() {
            pressed
        } else {
            normal
        };
        self.sprite(sprite, area);
        response
    }

    /// A button whose only sprite is its lit state, drawn over the
    /// background while it is on or held.
    fn lamp_button(&mut self, area: Area, lit: Sprite, on: bool, id: &str) -> Response {
        let response = self.interact(area, id, Sense::click());
        if on || response.is_pointer_button_down_on() {
            self.sprite(lit, area);
        }
        response
    }

    /// A slider along an area, its thumb `thumb` pixels wide: the pointer's
    /// position as a fraction of the thumb's travel.
    fn slider(&mut self, area: Area, id: &str, thumb: u32) -> (Response, SliderEvent) {
        let response = self.interact(area, id, Sense::click_and_drag());
        let memory = Id::unique(("classic-slider", id));
        let dragging = self.ui.data(|data| data.get_temp::<f32>(memory));
        let travel = (area.width - thumb) as f32;
        // egui hands a press near a widget to the closest one, so a click
        // just past the end of the volume bar lands on the balance slider
        // beside it, clamped to its far left (#804). A slider only moves
        // for a press on its own track.
        let rect = self.rect(area);
        let grabbed = Id::unique(("classic-slider-grabbed", id));
        if response.drag_started() {
            let on_track = self
                .ui
                .input(|input| input.pointer.press_origin())
                .is_some_and(|origin| rect.contains(origin));
            self.ui.data_mut(|data| data.insert_temp(grabbed, on_track));
        }
        let on_track = if response.clicked() && !response.dragged() {
            response
                .interact_pointer_pos()
                .is_some_and(|pos| rect.contains(pos))
        } else {
            self.ui
                .data(|data| data.get_temp::<bool>(grabbed))
                .unwrap_or(false)
        };
        if response.drag_stopped() {
            self.ui.data_mut(|data| data.remove::<bool>(grabbed));
        }
        if !on_track {
            return (response, SliderEvent::None);
        }
        let pointer = response.interact_pointer_pos().map(|pos| {
            ((self.skin_x(pos) - area.x as f32 - thumb as f32 / 2.0) / travel).clamp(0.0, 1.0)
        });
        let mut event = SliderEvent::None;
        if (response.drag_started() || response.dragged())
            && let Some(value) = pointer
        {
            self.ui.data_mut(|data| data.insert_temp(memory, value));
            event = SliderEvent::Dragging(value);
        }
        if response.drag_stopped() {
            if let Some(value) = dragging.or(pointer) {
                event = SliderEvent::Committed(value);
            }
            self.ui.data_mut(|data| data.remove::<f32>(memory));
        } else if response.clicked()
            && let Some(value) = pointer
        {
            event = SliderEvent::Committed(value);
        }
        (response, event)
    }
}

/// Every open part of it, from the top of `ui`.
pub fn show(app: &mut Deck, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let unit = unit(&app.settings, &ctx);
    let origin = ui.max_rect().min;
    let focused = ctx.input(|input| input.viewport().focused.unwrap_or(true));

    let textures = app.state.textures(&ctx);
    let skin = app.state.skin.clone();
    let now = app.now.clone();
    let time = ctx.input(|input| input.time);
    let shaded = app.settings.shaded;
    let mask = if shaded {
        skin.regions.shade.as_ref()
    } else {
        skin.regions.normal.as_ref()
    };
    let mut view = View {
        ui,
        origin,
        unit,
        skin: &skin,
        textures: &textures,
        mask,
    };
    let vis_moving = if shaded {
        shade_bar(app, &mut view, focused, now.as_ref())
    } else {
        full_window(app, &mut view, focused, now.as_ref(), time)
    };

    // The other windows hang under this one in Winamp's order.
    let mut below_y = if shaded {
        layout::SHADE_HEIGHT
    } else {
        layout::WINDOW_HEIGHT + app.settings.band
    };
    if app.settings.eq_open {
        let eq_shaded = app.settings.eq_shaded;
        let mut below = View {
            ui: view.ui,
            origin: origin + vec2(0.0, below_y as f32 * unit),
            unit,
            skin: &skin,
            textures: &textures,
            mask: if eq_shaded {
                skin.regions.equalizer_shade.as_ref()
            } else {
                skin.regions.equalizer.as_ref()
            },
        };
        equalizer::show(app, &mut below, focused);
        below_y += if eq_shaded {
            layout::EQ_SHADE_HEIGHT
        } else {
            layout::EQ_HEIGHT
        };
    }
    if app.settings.playlist_open {
        let mut below = View {
            ui: view.ui,
            origin: origin + vec2(0.0, below_y as f32 * unit),
            unit,
            skin: &skin,
            textures: &textures,
            mask: None,
        };
        playlist::show(app, &mut below, now.as_ref(), focused);
        below_y += if app.settings.playlist_shaded {
            layout::PLAYLIST_SHADE_HEIGHT
        } else {
            app.settings
                .playlist_height
                .clamp(layout::PLAYLIST_MIN_HEIGHT, layout::PLAYLIST_MAX_HEIGHT)
        };
    }
    #[cfg(windows)]
    if app.settings.milkdrop_open {
        let mut below = View {
            ui: view.ui,
            origin: origin + vec2(0.0, below_y as f32 * unit),
            unit,
            skin: &skin,
            textures: &textures,
            mask: None,
        };
        if milkdrop::show(app, &mut below, focused) {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
    #[cfg(not(windows))]
    let _ = below_y;

    if vis_moving {
        ctx.request_repaint_after(Duration::from_millis(16));
    } else if now.is_some() {
        ctx.request_repaint_after(Duration::from_millis(220));
    }
}

/// The main window as it usually is. Returns whether the visualiser is
/// still moving.
fn full_window(
    app: &mut Deck,
    view: &mut View,
    focused: bool,
    now: Option<&NowPlaying>,
    time: f64,
) -> bool {
    view.sprite(
        sprites::MAIN_BACKGROUND,
        Area::new(0, 0, layout::WINDOW_WIDTH, layout::WINDOW_HEIGHT),
    );
    title_bar(app, view, focused);
    clutter_bar(app, view, now);
    status(app, view, now);
    time_display(app, view, now, time);
    let vis_moving = visualiser(app, view, layout::VISUALIZER);
    marquee(app, view);
    rates(view, now);
    sliders(app, view, now);
    windows_buttons(app, view);
    transport(app, view, now);
    shuffle_repeat(app, view);
    if view
        .interact(layout::ABOUT, "about", Sense::click())
        .on_hover_text(tr!("classic-big-window"))
        .clicked()
    {
        app.actions.push(Action::BigWindow);
    }
    if app.settings.band > 0 {
        walk(app, view, time);
    }

    vis_moving
}

/// The Walk theme's strip: the player's empty rows under its buttons, as many more as the
/// walkers need, and its bottom edge below them.
fn walk(app: &mut Deck, view: &View, time: f64) {
    let band = app.settings.band;
    let slice = |y: u32, height: u32| Sprite { y, height, ..sprites::MAIN_BACKGROUND };
    for row in 0..band {
        view.sprite_at(slice(layout::WINDOW_HEIGHT - 2, 1), 0, layout::WINDOW_HEIGHT - 2 + row);
    }
    view.sprite_at(slice(layout::WINDOW_HEIGHT - 2, 2), 0, layout::WINDOW_HEIGHT - 2 + band);
    let ground = view.origin + vec2(0.0, (layout::WINDOW_HEIGHT - 1 + band) as f32 * view.unit);
    let strip = Area::new(1, walkers::FREE_TOP, layout::WINDOW_WIDTH - 2, walkers::FREE + 1 + band);
    app.walkers.show(view.ui, view.rect(strip), ground, view.unit, time);
}

/// The main window rolled up: the bar with the time in the small font,
/// a little visualiser, transport and seek bar. Returns whether the
/// visualiser is still moving, just as the full window does.
fn shade_bar(
    app: &mut Deck,
    view: &mut View,
    focused: bool,
    now: Option<&NowPlaying>,
) -> bool {
    let bar = if focused {
        sprites::SHADE_BAR_ACTIVE
    } else {
        sprites::SHADE_BAR_INACTIVE
    };
    view.sprite(
        bar,
        Area::new(0, 0, layout::WINDOW_WIDTH, layout::SHADE_HEIGHT),
    );
    let title = view.interact(
        Area::new(0, 0, layout::WINDOW_WIDTH, layout::SHADE_HEIGHT),
        "shade-bar",
        Sense::click_and_drag(),
    );
    if title.drag_started() {
        drag(view.ui);
    }
    if title.double_clicked() {
        app.settings.shaded ^= true;
    }
    let unit = view.unit;
    menu(egui::Popup::context_menu(&title), view.skin, unit, |ui| {
        options_menu(app, ui, unit);
    });
    let big_window = tr!("classic-big-window");
    if view
        .button(
            layout::OPTIONS_BUTTON,
            sprites::OPTIONS_BUTTON,
            sprites::OPTIONS_BUTTON_PRESSED,
            "logo",
        )
        .on_hover_text(big_window)
        .clicked()
    {
        app.actions.push(Action::BigWindow);
    }
    if view
        .button(
            layout::MINIMIZE_BUTTON,
            sprites::MINIMIZE_BUTTON,
            sprites::MINIMIZE_BUTTON_PRESSED,
            "minimize",
        )
        .clicked()
    {
        app.actions.push(Action::Minimize);
    }
    if view
        .button(
            layout::SHADE_BUTTON,
            sprites::UNSHADE_BUTTON,
            sprites::UNSHADE_BUTTON_PRESSED,
            "unshade",
        )
        .on_hover_text(tr!("classic-roll-down"))
        .clicked()
    {
        app.settings.shaded ^= true;
    }
    if view
        .button(
            layout::CLOSE_BUTTON,
            sprites::CLOSE_BUTTON,
            sprites::CLOSE_BUTTON_PRESSED,
            "close",
        )
        .on_hover_text(big_window)
        .clicked()
    {
        app.actions.push(Action::BigWindow);
    }

    // The time, in the small font; a click counts down instead.
    if view
        .interact(layout::SHADE_TIME, "shade-time", Sense::click())
        .clicked()
    {
        app.settings.time_remaining = !app.settings.time_remaining;
    }
    let playing = now.is_some_and(|now| now.playing);
    if let Some(now) = now.filter(|now| !stopped(Some(now))) {
        let position = match app.seek_preview {
            Some(fraction) => (fraction * now.duration_ms as f32) as u32,
            None => now.position_ms,
        };
        let remaining = app.settings.time_remaining && now.duration_ms > 0;
        let shown = if remaining {
            now.duration_ms.saturating_sub(position)
        } else {
            position
        };
        let text = format!(
            "{}{}",
            if remaining { "-" } else { " " },
            clock(shown)
        );
        view.text(&text, layout::SHADE_TIME);
    }

    let vis_moving = visualiser(app, view, layout::SHADE_VISUALIZER);

    // The little transport: painted into the bar, so these only listen.
    let mini: [(&str, Area); 6] = [
        ("previous", layout::SHADE_PREVIOUS),
        ("play", layout::SHADE_PLAY),
        ("pause", layout::SHADE_PAUSE),
        ("stop", layout::SHADE_STOP),
        ("next", layout::SHADE_NEXT),
        ("eject", layout::SHADE_EJECT),
    ];
    for (name, area) in mini {
        let response = view.interact(area, &format!("shade-{name}"), Sense::click());
        if !response.clicked() {
            continue;
        }
        match name {
            "previous" => app.actions.push(Action::Previous),
            "play" => app.actions.push(if playing {
                Action::Seek(0)
            } else {
                Action::TogglePlay
            }),
            "pause" if now.is_some() => app.actions.push(Action::TogglePlay),
            "stop" if now.is_some() => {
                if playing {
                    app.actions.push(Action::TogglePlay);
                }
                app.actions.push(Action::Seek(0));
            }
            "next" => app.actions.push(Action::Next),
            "eject" => app.actions.push(Action::BigWindow),
            _ => {}
        }
    }

    // The little seek bar.
    view.sprite(sprites::SHADE_POSITION_TRACK, layout::SHADE_POSITION);
    let Some(now) = now.filter(|now| now.duration_ms > 0 && !stopped(Some(now))) else {
        return vis_moving;
    };
    let (response, event) = view.slider(layout::SHADE_POSITION, "shade-position", 3);
    match event {
        SliderEvent::Dragging(value) => app.seek_preview = Some(value),
        SliderEvent::Committed(value) => {
            app.seek_preview = None;
            app.actions
                .push(Action::Seek((value * now.duration_ms as f32) as u32));
        }
        SliderEvent::None => {}
    }
    let fraction = app
        .seek_preview
        .unwrap_or(now.position_ms as f32 / now.duration_ms as f32)
        .clamp(0.0, 1.0);
    let travel = layout::SHADE_POSITION.width - 3;
    let thumb = if response.dragged() {
        sprites::SHADE_POSITION_THUMB_RIGHT
    } else {
        sprites::SHADE_POSITION_THUMB
    };
    view.sprite_at(
        thumb,
        layout::SHADE_POSITION.x + (fraction * travel as f32).round() as u32,
        layout::SHADE_POSITION.y,
    );
    vis_moving
}

fn title_bar(app: &mut Deck, view: &mut View, focused: bool) {
    let bar = if focused {
        sprites::TITLE_BAR_ACTIVE
    } else {
        sprites::TITLE_BAR_INACTIVE
    };
    view.sprite(bar, layout::TITLE_BAR);
    let title = view.interact(layout::TITLE_BAR, "title", Sense::click_and_drag());
    if title.drag_started() {
        drag(view.ui);
    }
    if title.double_clicked() {
        app.settings.shaded ^= true;
    }
    let unit = view.unit;
    menu(egui::Popup::context_menu(&title), view.skin, unit, |ui| {
        options_menu(app, ui, unit);
    });
    // The logo and the close button lead back to the big window: the mini
    // player is a way of looking at the same app, not a second one to
    // close. Quitting is in the menu and through the platform shortcut.
    let big_window = tr!("classic-big-window");
    if view
        .button(
            layout::OPTIONS_BUTTON,
            sprites::OPTIONS_BUTTON,
            sprites::OPTIONS_BUTTON_PRESSED,
            "logo",
        )
        .on_hover_text(big_window)
        .clicked()
    {
        app.actions.push(Action::BigWindow);
    }
    if view
        .button(
            layout::MINIMIZE_BUTTON,
            sprites::MINIMIZE_BUTTON,
            sprites::MINIMIZE_BUTTON_PRESSED,
            "minimize",
        )
        .clicked()
    {
        app.actions.push(Action::Minimize);
    }
    if view
        .button(
            layout::SHADE_BUTTON,
            sprites::SHADE_BUTTON,
            sprites::SHADE_BUTTON_PRESSED,
            "shade",
        )
        .on_hover_text(tr!("classic-roll-up"))
        .clicked()
    {
        app.settings.shaded ^= true;
    }
    if view
        .button(
            layout::CLOSE_BUTTON,
            sprites::CLOSE_BUTTON,
            sprites::CLOSE_BUTTON_PRESSED,
            "close",
        )
        .on_hover_text(big_window)
        .clicked()
    {
        app.actions.push(Action::BigWindow);
    }
}

/// The menu behind a right-click on the title bar and the O of the clutter bar.
fn options_menu(app: &mut Deck, ui: &mut Ui, unit: f32) {
    ui.set_min_width(menu_font(unit) * 11.0);
    let scale = app.settings.scale(ui.ctx().pixels_per_point());
    ui.horizontal(|ui| {
        ui.label(tr!("classic-size"));
        for candidate in 1..=MAX_SCALE {
            if ui.selectable_label(candidate == scale, format!("{candidate}x")).clicked() {
                app.settings.scale = Some(candidate as u8);
            }
        }
    });
    if app.walkers.any() {
        ui.horizontal(|ui| {
            ui.label(tr!("classic-theme"));
            for theme in Theme::ALL {
                ui.selectable_value(&mut app.settings.theme, theme, theme.label());
            }
        });
    }
    let mut on_top = app.on_top;
    if switch_item(ui, &mut on_top, tr!("settings-keep-on-top")) {
        app.actions.push(Action::ToggleOnTop);
    }
    if cfg!(windows) {
        switch_item(ui, &mut app.settings.milkdrop_open, "MilkDrop");
    }
    if ui.button(tr!("classic-big-window-short")).clicked() {
        app.actions.push(Action::BigWindow);
    }
    if ui.button(tr!("classic-quit")).clicked() {
        app.actions.push(Action::Quit);
    }
}

/// A menu's item that's lit while it's on. Whether it was clicked, which turns it.
fn switch_item(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    let clicked = ui.selectable_label(*on, label).clicked();
    *on ^= clicked;
    clicked
}

/// A menu for the mini player: the skin's playlist colours on a square
/// frame, type that follows the scale, and never taller than the window.
/// A long list, such as the presets or the playlists, scrolls inside
/// instead of running off the screen and being cut where the window
/// ends. Classic Winamp used the system's menus and a skin says nothing
/// about them, so the playlist's colours are the nearest thing it says
/// about text on a background.
pub(super) fn menu<R>(
    popup: egui::Popup<'_>,
    skin: &Skin,
    unit: f32,
    contents: impl FnOnce(&mut Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    let rgb = |[r, g, b]: [u8; 3]| egui::Color32::from_rgb(r, g, b);
    let text = rgb(skin.playlist.normal);
    let current = rgb(skin.playlist.current);
    let background = rgb(skin.playlist.normal_background);
    let selected = rgb(skin.playlist.selected_background);
    let font = menu_font(unit);
    let margin = unit.max(1.0).round();
    let style = move |style: &mut egui::Style| {
        for text_style in [egui::TextStyle::Body, egui::TextStyle::Button] {
            style
                .text_styles
                .insert(text_style, egui::FontId::proportional(font));
        }
        style.spacing.item_spacing = vec2(4.0, 1.0);
        style.spacing.button_padding = vec2(6.0, 1.0);
        // A row is its text and padding, not egui's 18 points.
        style.spacing.interact_size = vec2(font * 2.0, font + 2.0);
        style.spacing.menu_margin = egui::Margin::same(margin as i8);
        let visuals = &mut style.visuals;
        visuals.window_fill = background;
        visuals.panel_fill = background;
        visuals.window_stroke = egui::Stroke::new(1.0, text.gamma_multiply(0.5));
        visuals.window_corner_radius = egui::CornerRadius::ZERO;
        visuals.menu_corner_radius = egui::CornerRadius::ZERO;
        visuals.window_shadow = egui::Shadow::NONE;
        visuals.popup_shadow = egui::Shadow::NONE;
        visuals.override_text_color = None;
        visuals.selection.bg_fill = selected;
        visuals.selection.stroke = egui::Stroke::new(1.0, current);
        let widgets = &mut visuals.widgets;
        for state in [&mut widgets.noninteractive, &mut widgets.inactive] {
            state.fg_stroke.color = text;
            state.weak_bg_fill = background;
            state.bg_fill = background;
            state.bg_stroke = egui::Stroke::NONE;
        }
        for state in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
            state.fg_stroke.color = current;
            state.weak_bg_fill = selected;
            state.bg_fill = selected;
            state.bg_stroke = egui::Stroke::NONE;
            state.expansion = 0.0;
            state.corner_radius = egui::CornerRadius::ZERO;
        }
    };
    popup.style(style).show(|ui| {
        egui::ScrollArea::vertical().max_height(menu_limit(ui)).show(ui, contents).inner
    })
}

/// The type size of a menu at this scale.
pub(super) fn menu_font(unit: f32) -> f32 {
    (5.0 * unit).clamp(9.0, 14.0)
}

/// How tall a menu's contents may be before they scroll: the window less
/// the menu's own frame, so egui can always find it a place inside. A
/// submenu is a popup of its own and caps itself the same way.
pub(super) fn menu_limit(ui: &Ui) -> f32 {
    let frame = ui.spacing().menu_margin.sum().y + 6.0;
    (ui.ctx().content_rect().height() - frame).max(menu_font(1.0))
}

/// The O A I D V strip: options, always on top, info, double size, and
/// the visualiser. Each lights while held; A and D stay lit while on.
fn clutter_bar(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>) {
    view.sprite(sprites::CLUTTER_BAR, layout::CLUTTER_BAR);
    let options = view.lamp_button(
        layout::CLUTTER_O,
        sprites::CLUTTER_O_LIT,
        false,
        "clutter-o",
    );
    let unit = view.unit;
    menu(egui::Popup::menu(&options), view.skin, unit, |ui| {
        options_menu(app, ui, unit);
    });
    if view
        .lamp_button(
            layout::CLUTTER_A,
            sprites::CLUTTER_A_LIT,
            app.on_top,
            "clutter-a",
        )
        .on_hover_text(tr!("settings-keep-on-top"))
        .clicked()
    {
        app.actions.push(Action::ToggleOnTop);
    }
    if view
        .lamp_button(
            layout::CLUTTER_I,
            sprites::CLUTTER_I_LIT,
            false,
            "clutter-i",
        )
        .on_hover_text(tr!("classic-song-info"))
        .clicked()
        && let Some(now) = now
    {
        if let Some(album) = &now.album {
            app.actions.push(Action::Album(album.clone()));
        } else if let Some(artist) = &now.artist {
            app.actions.push(Action::Artist(artist.clone()));
        }
    }
    // D goes round every size, 1x to 4x: 1x is the skin pixel for pixel
    // on a display without scaling.
    let scale = app.settings.scale(view.ui.ctx().pixels_per_point());
    if view
        .lamp_button(
            layout::CLUTTER_D,
            sprites::CLUTTER_D_LIT,
            scale >= 2,
            "clutter-d",
        )
        .on_hover_text(tr!("classic-size-steps"))
        .clicked()
    {
        let next = if scale >= MAX_SCALE { 1 } else { scale + 1 };
        app.settings.scale = Some(next as u8);
    }
    // V opened Winamp's visualisation menu; this one has the display's
    // three looks and MilkDrop.
    let vis = view
        .lamp_button(
            layout::CLUTTER_V,
            sprites::CLUTTER_V_LIT,
            app.settings.milkdrop_open,
            "clutter-v",
        )
        .on_hover_text(tr!("classic-visualisation"));
    menu(egui::Popup::menu(&vis), view.skin, unit, |ui| {
        for (mode, label) in [
            (VisMode::Bars, tr!("classic-spectrum")),
            (VisMode::Scope, tr!("classic-oscilloscope")),
            (VisMode::Off, tr!("classic-visualisation-off")),
        ] {
            if ui
                .selectable_label(app.settings.vis == mode, label)
                .clicked()
            {
                app.settings.vis = mode;
            }
        }
        if cfg!(windows) {
            ui.separator();
            switch_item(ui, &mut app.settings.milkdrop_open, "MilkDrop");
        }
    });
}

/// The full or rolled-up display: the spectrum analyser, the oscilloscope,
/// or nothing, in the skin's own colours. A click goes to the next.
/// Returns whether anything is still moving.
fn visualiser(app: &mut Deck, view: &mut View, area: Area) -> bool {
    if view.interact(area, "visualiser", Sense::click()).clicked() {
        app.settings.vis = match app.settings.vis {
            VisMode::Bars => VisMode::Scope,
            VisMode::Scope => VisMode::Off,
            VisMode::Off => VisMode::Bars,
        };
    }
    let mode = app.settings.vis;
    if mode == VisMode::Off {
        return false;
    }
    let palette = view.skin.vis_colors;
    let color =
        |index: usize| Color32::from_rgb(palette[index][0], palette[index][1], palette[index][2]);
    view.fill(area.x, area.y, area.width, area.height, color(0));
    let compact = area == layout::SHADE_VISUALIZER;
    if !compact {
        for y in (0..area.height).step_by(2) {
            for x in (0..area.width).step_by(2) {
                view.fill(area.x + x, area.y + y, 1, 1, color(1));
            }
        }
    }
    let row_at = |row: u8| u32::from(row) * area.height / u32::from(vis::ROWS);
    let sounding = app.sounding();
    match mode {
        VisMode::Bars => {
            let samples = if sounding {
                crate::classic::tap().window(vis::FFT_SAMPLES, vis::LAG)
            } else {
                vec![0.0; vis::FFT_SAMPLES]
            };
            let bars = app.state.analyser.step(&samples, Instant::now());
            let stride = area.width / vis::BARS as u32;
            for (index, bar) in bars.iter().enumerate() {
                let x = area.x + stride * index as u32;
                for row in row_at(vis::ROWS - bar.height)..area.height {
                    let shade = if compact {
                        // Sample the skin's gradient across the five rows.
                        [4, 8, 11, 14, 17][row as usize]
                    } else {
                        2 + row as usize
                    };
                    view.fill(x, area.y + row, stride - 1, 1, color(shade));
                }
                if let Some(peak) = bar.peak {
                    let row = row_at(vis::ROWS - peak);
                    view.fill(x, area.y + row, stride - 1, 1, color(23));
                }
            }
            sounding || !app.state.analyser.settled()
        }
        VisMode::Scope => {
            let samples = if sounding {
                crate::classic::tap().window(vis::SCOPE_SAMPLES, vis::LAG)
            } else {
                vec![0.0; vis::SCOPE_SAMPLES]
            };
            let rows = vis::scope(&samples);
            let columns = area.width.min(vis::COLUMNS as u32);
            let mut last = row_at(rows[0]);
            for x in 0..columns {
                let source = rows[(x * vis::COLUMNS as u32 / columns) as usize];
                let y = row_at(source);
                let (mut top, mut bottom) = (y, last);
                if bottom < top {
                    (top, bottom) = (bottom + 1, top);
                }
                last = y;
                let shade = color(18 + if compact { 0 } else { vis::scope_shade(source) });
                for row in top..=bottom {
                    view.fill(area.x + x, area.y + row, 1, 1, shade);
                }
            }
            sounding
        }
        VisMode::Off => false,
    }
}

/// Whether the player is stopped, as Winamp meant it: something loaded and
/// paused at the very start. Spotify has no stop, so this is what Stop
/// leaves behind, and what the display treats as stopped.
fn stopped(now: Option<&NowPlaying>) -> bool {
    now.is_some_and(|now| !now.playing && !now.loading && now.position_ms == 0)
}

/// The play, pause, and stop lamp, the work indicator, and the mono and
/// stereo lamps, which are a switch here: MONO folds the channels together.
fn status(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>) {
    let status = match now {
        Some(now) if now.playing || now.loading => sprites::STATUS_PLAYING,
        Some(_) if !stopped(now) => sprites::STATUS_PAUSED,
        _ => sprites::STATUS_STOPPED,
    };
    view.sprite(status, layout::STATUS);
    let working = now.is_some_and(|now| now.loading);
    view.sprite(
        if working {
            sprites::WORK_INDICATOR_ON
        } else {
            sprites::WORK_INDICATOR_OFF
        },
        layout::WORK_INDICATOR,
    );
    let sounding = now.is_some() && !stopped(now);
    let mono = app.mono;
    let (stereo, mono_lamp) = match (sounding, mono) {
        (false, _) => (sprites::STEREO_OFF, sprites::MONO_OFF),
        (true, true) => (sprites::STEREO_OFF, sprites::MONO_ON),
        (true, false) => (sprites::STEREO_ON, sprites::MONO_OFF),
    };
    view.sprite(stereo, layout::STEREO);
    view.sprite(mono_lamp, layout::MONO);
    if view
        .interact(layout::MONO, "mono", Sense::click())
        .on_hover_text(tr!("classic-mono"))
        .clicked()
        && !mono
    {
        app.actions.push(Action::ToggleMono);
    }
    if view
        .interact(layout::STEREO, "stereo", Sense::click())
        .on_hover_text(tr!("classic-stereo"))
        .clicked()
        && mono
    {
        app.actions.push(Action::ToggleMono);
    }
}

/// The time in the skin's digits: elapsed, or remaining with a minus sign,
/// blinking while paused, blank with nothing on.
fn time_display(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>, time: f64) {
    let whole = Area::new(
        layout::MINUS_EX.x,
        layout::MINUS_EX.y,
        layout::SECOND_ONES.x + layout::SECOND_ONES.width - layout::MINUS_EX.x,
        layout::MINUS_EX.height,
    );
    if view.interact(whole, "time", Sense::click()).clicked() {
        app.settings.time_remaining = !app.settings.time_remaining;
    }
    let extended = view.skin.has_extended_digits();
    // The blank digit is painted, not left out: what the main sheet has
    // under the digits is the skin's own idea of an empty display, which
    // is not always empty.
    let blank = |view: &mut View| {
        if extended {
            for cell in layout::TIME_DIGITS {
                view.sprite(sprites::NUMS_EX_BLANK, cell);
            }
            view.sprite(sprites::NUMS_EX_BLANK, layout::MINUS_EX);
        } else {
            for cell in layout::TIME_DIGITS {
                view.sprite(sprites::NUMBERS_BLANK, cell);
            }
            view.sprite(sprites::NUMBERS_NO_MINUS, layout::MINUS);
        }
    };
    let Some(now) = now.filter(|now| !stopped(Some(now))) else {
        blank(view);
        return;
    };
    let paused = !now.playing && !now.loading;
    if paused && (time * 2.0).floor() as i64 % 2 == 1 {
        blank(view);
        return;
    }
    let position = match app.seek_preview {
        Some(fraction) => (fraction * now.duration_ms as f32) as u32,
        None => now.position_ms,
    };
    let remaining = app.settings.time_remaining && now.duration_ms > 0;
    let shown = if remaining {
        now.duration_ms.saturating_sub(position)
    } else {
        position
    };
    let seconds = shown / 1000;
    let minutes = (seconds / 60).min(99);
    let seconds = seconds % 60;
    let digits = [minutes / 10, minutes % 10, seconds / 10, seconds % 10];
    for (value, cell) in digits.into_iter().zip(layout::TIME_DIGITS) {
        let sprite = if extended {
            sprites::digit_ex(value)
        } else {
            sprites::digit(value)
        };
        view.sprite(sprite, cell);
    }
    match (extended, remaining) {
        (true, true) => view.sprite(sprites::NUMS_EX_MINUS, layout::MINUS_EX),
        (true, false) => view.sprite(sprites::NUMS_EX_BLANK, layout::MINUS_EX),
        (false, true) => view.sprite(sprites::NUMBERS_MINUS, layout::MINUS),
        (false, false) => view.sprite(sprites::NUMBERS_NO_MINUS, layout::MINUS),
    }
}

/// What the marquee says: a slider while it moves, as Winamp announced them, a seek while
/// it's dragged, what the app has to say, else the song.
fn marquee_text(app: &Deck) -> String {
    if let Some(balance) = app.state.balance_preview {
        let percent = (balance.abs() * 100.0).round() as u32;
        return match balance {
            b if b < 0.0 => tr!("classic-balance-left", percent = percent),
            b if b > 0.0 => tr!("classic-balance-right", percent = percent),
            _ => tr!("classic-balance-center").to_owned(),
        };
    }
    if let Some(volume) = app.volume_preview {
        return tr!("classic-volume", percent = (volume * 100.0).round() as u32);
    }
    if let Some(notice) = app.notice() {
        return notice.to_owned();
    }
    let Some(now) = &app.now else { return "Aeri".to_owned() };
    if let Some(fraction) = app.seek_preview.filter(|_| now.duration_ms > 0) {
        let target = (fraction * now.duration_ms as f32) as u32;
        return tr!("classic-seek", position = clock(target), duration = clock(now.duration_ms), percent = (fraction * 100.0).round() as u32);
    }
    let mut text = if now.subtitle.is_empty() { now.title.clone() } else { format!("{} - {}", now.subtitle, now.title) };
    if now.duration_ms > 0 {
        text.push_str(&format!(" ({})", clock(now.duration_ms)));
    }
    text
}

fn marquee(app: &mut Deck, view: &mut View) {
    let text = marquee_text(app);
    let (shown, offset) = app.state.marquee(&text, Instant::now());
    if text.chars().all(font::covered) {
        view.text(&shown, layout::MARQUEE);
    } else {
        // The skin's bitmap font cannot say this (Japanese, say, came out
        // as question marks, #104): the whole line is rasterised in the
        // pixel face instead and slid past the window a cell at a time.
        marquee_pixels(app, view, &text, offset);
    }
}

/// A still line of text drawn from the pixel face, for skin areas whose
/// bitmap font cannot say it: scaled to the area's height, cut at its
/// edge, tinted in the playlist's colour.
fn pixel_line(app: &mut Deck, view: &mut View, text: &str, area: Area) {
    let ctx = view.ui.ctx().clone();
    let line = app.state.playlist_text.line(&ctx, text);
    let (texture, width, height) = (line.texture.id(), line.width, line.height);
    let (ink_top, ink_height) = (line.ink_top, line.ink_height);
    if width == 0 || ink_height == 0 {
        return;
    }
    let unit = view.unit;
    // Scale the ink, not the face's padded line, so the glyphs fill the bar.
    let scale = (area.height as f32 * unit) / ink_height as f32;
    let drawn = (width as f32 * scale).min(area.width as f32 * unit);
    let rect = view.rect(area);
    let colour = view.skin.playlist.normal;
    let tint = Color32::from_rgb(colour[0], colour[1], colour[2]);
    let image = egui::Rect::from_min_size(rect.min, vec2(drawn, area.height as f32 * unit));
    let uv = egui::Rect::from_min_max(
        egui::pos2(0.0, ink_top as f32 / height as f32),
        egui::pos2(
            drawn / (width as f32 * scale),
            (ink_top + ink_height) as f32 / height as f32,
        ),
    );
    view.ui.painter().image(texture, image, uv, tint);
}

/// The marquee drawn from the pixel face: the strip is rendered once,
/// scaled to the marquee's height, and a window of it shown, wrapping
/// through the gap the way the character marquee does.
fn marquee_pixels(app: &mut Deck, view: &mut View, text: &str, offset: usize) {
    let area = layout::MARQUEE;
    let scrolling = app.state.marquee_scrolling();
    let strip = if scrolling {
        deck::marquee_strip(text)
    } else {
        text.to_string()
    };
    let ctx = view.ui.ctx().clone();
    let line = app.state.playlist_text.line(&ctx, &strip);
    let (texture, width, height) = (line.texture.id(), line.width, line.height);
    let (ink_top, ink_height) = (line.ink_top, line.ink_height);
    if width == 0 || ink_height == 0 {
        return;
    }
    let unit = view.unit;
    // Scale the ink, not the face's padded line, so the glyphs fill the bar.
    let scale = (area.height as f32 * unit) / ink_height as f32;
    let strip_width = width as f32 * scale;
    let rect = view.rect(area);
    let painter = view.ui.painter_at(rect.intersect(view.ui.clip_rect()));
    let colour = view.skin.playlist.normal;
    let tint = Color32::from_rgb(colour[0], colour[1], colour[2]);
    let offset_px = if scrolling && strip_width > 0.0 {
        (offset as f32 * 5.0 * unit) % strip_width
    } else {
        0.0
    };
    let uv = egui::Rect::from_min_max(
        egui::pos2(0.0, ink_top as f32 / height as f32),
        egui::pos2(1.0, (ink_top + ink_height) as f32 / height as f32),
    );
    for copy in 0..2 {
        let left = rect.left() - offset_px + copy as f32 * strip_width;
        if left > rect.right() {
            break;
        }
        let image = egui::Rect::from_min_size(
            egui::pos2(left, rect.top()),
            vec2(strip_width, area.height as f32 * unit),
        );
        painter.image(texture, image, uv, tint);
        if !scrolling {
            break;
        }
    }
}

/// The bitrate and sample rate, as far as they're known.
fn rates(view: &mut View, now: Option<&NowPlaying>) {
    let Some(now) = now.filter(|now| !stopped(Some(now))) else { return };
    if let Some(kbps) = now.kbps {
        view.text(&format!("{:>3}", kbps.min(999)), layout::KBPS);
    }
    if let Some(khz) = now.khz {
        view.text(&format!("{khz:>2}"), layout::KHZ);
    }
}

fn sliders(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>) {
    // Volume: the track is drawn at the level, the thumb rides on it.
    let volume = app.volume;
    let (response, event) = view.slider(layout::VOLUME, "volume", 14);
    let notches = wheel_notches(view.ui, &response);
    if notches != 0 {
        let level = (i32::from(volume) + 5 * notches).clamp(0, 100);
        app.actions.push(Action::SetVolume(level as u8));
    }
    match event {
        SliderEvent::Dragging(value) => {
            app.volume_preview = Some(value);
            app.actions.push(Action::SetVolume((value * 100.0).round() as u8));
        }
        SliderEvent::Committed(value) => {
            app.volume_preview = None;
            app.actions
                .push(Action::SetVolume((value * 100.0).round() as u8));
        }
        SliderEvent::None => {}
    }
    let shown = match app.volume_preview {
        Some(fraction) => (fraction * 100.0).round() as u32,
        None => u32::from(volume),
    };
    let frame = (shown * (sprites::SLIDER_FRAMES - 1) + 50) / 100;
    view.sprite(sprites::volume_frame(frame), layout::VOLUME);
    let thumb = if response.dragged() || response.is_pointer_button_down_on() {
        sprites::VOLUME_THUMB_PRESSED
    } else {
        sprites::VOLUME_THUMB
    };
    let thumb_x = layout::VOLUME.x + (shown * layout::VOLUME_TRAVEL + 50) / 100;
    view.sprite_at(thumb, thumb_x, layout::VOLUME.y + 1);

    // Balance: the channels' gains in the sound path, with Winamp's snap
    // to the centre.
    let (response, event) = view.slider(layout::BALANCE, "balance", 14);
    match event {
        SliderEvent::Dragging(value) => {
            let balance = balance_of(value);
            app.state.balance_preview = Some(balance);
            app.actions.push(Action::SetBalance(balance));
        }
        SliderEvent::Committed(value) => {
            app.state.balance_preview = None;
            app.actions.push(Action::SetBalance(balance_of(value)));
        }
        SliderEvent::None => {}
    }
    let balance = app.state.balance_preview.unwrap_or(app.balance);
    let frame = (balance.abs() * (sprites::SLIDER_FRAMES - 1) as f32).round() as u32;
    view.sprite(sprites::balance_frame(frame), layout::BALANCE);
    let thumb = if response.dragged() || response.is_pointer_button_down_on() {
        sprites::BALANCE_THUMB_PRESSED
    } else {
        sprites::BALANCE_THUMB
    };
    let thumb_x =
        layout::BALANCE.x + ((balance + 1.0) / 2.0 * layout::BALANCE_TRAVEL as f32).round() as u32;
    view.sprite_at(thumb, thumb_x, layout::BALANCE.y + 1);

    // The seek bar. The thumb only exists while something plays, as in
    // Winamp, so an empty or stopped player has nothing to drag.
    view.sprite(sprites::POSITION_TRACK, layout::POSITION);
    let Some(now) = now.filter(|now| now.duration_ms > 0 && !stopped(Some(now))) else {
        return;
    };
    let (response, event) = view.slider(layout::POSITION, "position", 29);
    match event {
        SliderEvent::Dragging(value) => app.seek_preview = Some(value),
        SliderEvent::Committed(value) => {
            app.seek_preview = None;
            app.actions
                .push(Action::Seek((value * now.duration_ms as f32) as u32));
        }
        SliderEvent::None => {}
    }
    let fraction = app
        .seek_preview
        .unwrap_or(now.position_ms as f32 / now.duration_ms as f32)
        .clamp(0.0, 1.0);
    let thumb = if response.dragged() || response.is_pointer_button_down_on() {
        sprites::POSITION_THUMB_PRESSED
    } else {
        sprites::POSITION_THUMB
    };
    let thumb_x = layout::POSITION.x + (fraction * layout::POSITION_TRAVEL as f32).round() as u32;
    view.sprite_at(thumb, thumb_x, layout::POSITION.y);
}

/// A slider position as a balance, -1 to 1, snapping to the centre the
/// way Winamp's did.
fn balance_of(value: f32) -> f32 {
    let balance = value * 2.0 - 1.0;
    if balance.abs() < 0.08 { 0.0 } else { balance }
}

/// The EQ and PL toggles, each lit while its window hangs below.
fn windows_buttons(app: &mut Deck, view: &mut View) {
    let (normal, pressed) = if app.settings.eq_open {
        (sprites::EQ_ON, sprites::EQ_ON_PRESSED)
    } else {
        (sprites::EQ_OFF, sprites::EQ_OFF_PRESSED)
    };
    if view
        .button(layout::EQ_BUTTON, normal, pressed, "equalizer")
        .clicked()
    {
        app.settings.eq_open ^= true;
    }
    let (normal, pressed) = if app.settings.playlist_open {
        (sprites::PLAYLIST_ON, sprites::PLAYLIST_ON_PRESSED)
    } else {
        (sprites::PLAYLIST_OFF, sprites::PLAYLIST_OFF_PRESSED)
    };
    if view
        .button(layout::PLAYLIST_BUTTON, normal, pressed, "playlist")
        .clicked()
    {
        app.settings.playlist_open ^= true;
    }
}

fn transport(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>) {
    let playing = now.is_some_and(|now| now.playing);
    if view
        .button(
            layout::PREVIOUS,
            sprites::PREVIOUS,
            sprites::PREVIOUS_PRESSED,
            "previous",
        )
        .clicked()
    {
        app.actions.push(Action::Previous);
    }
    // Play sits pressed in while the music plays, pause while it waits.
    let play = if playing {
        sprites::PLAY_PRESSED
    } else {
        sprites::PLAY
    };
    if view
        .button(layout::PLAY, play, sprites::PLAY_PRESSED, "play")
        .clicked()
    {
        // Play on a playing song starts it over, as it did.
        if playing {
            app.actions.push(Action::Seek(0));
        } else {
            app.actions.push(Action::TogglePlay);
        }
    }
    let pause = if now.is_some() && !playing && !stopped(now) {
        sprites::PAUSE_PRESSED
    } else {
        sprites::PAUSE
    };
    if view
        .button(layout::PAUSE, pause, sprites::PAUSE_PRESSED, "pause")
        .clicked()
        && now.is_some()
    {
        app.actions.push(Action::TogglePlay);
    }
    let stop = if stopped(now) {
        sprites::STOP_PRESSED
    } else {
        sprites::STOP
    };
    if view
        .button(layout::STOP, stop, sprites::STOP_PRESSED, "stop")
        .clicked()
        && now.is_some()
    {
        if playing {
            app.actions.push(Action::TogglePlay);
        }
        app.actions.push(Action::Seek(0));
    }
    if view
        .button(layout::NEXT, sprites::NEXT, sprites::NEXT_PRESSED, "next")
        .clicked()
    {
        app.actions.push(Action::Next);
    }
    if view
        .button(
            layout::EJECT,
            sprites::EJECT,
            sprites::EJECT_PRESSED,
            "eject",
        )
        .on_hover_text(tr!("classic-big-window"))
        .clicked()
    {
        app.actions.push(Action::BigWindow);
    }
}

fn shuffle_repeat(app: &mut Deck, view: &mut View) {
    let shuffle = app.shuffle;
    let (normal, pressed) = if shuffle {
        (sprites::SHUFFLE_ON, sprites::SHUFFLE_ON_PRESSED)
    } else {
        (sprites::SHUFFLE_OFF, sprites::SHUFFLE_OFF_PRESSED)
    };
    if view
        .button(layout::SHUFFLE, normal, pressed, "shuffle")
        .clicked()
    {
        app.actions.push(Action::ToggleShuffle);
    }
    let repeat = app.repeat;
    let (normal, pressed) = if repeat {
        (sprites::REPEAT_ON, sprites::REPEAT_ON_PRESSED)
    } else {
        (sprites::REPEAT_OFF, sprites::REPEAT_OFF_PRESSED)
    };
    if view
        .button(layout::REPEAT, normal, pressed, "repeat")
        .clicked()
    {
        // Winamp's repeat is on or off; on means the whole list.
        app.actions.push(Action::SetRepeat(!repeat));
    }
    #[cfg(windows)]
    milkdrop_button(app, view);
}

/// MilkDrop's panel, opened and closed right of repeat. No skin has such a button: it's
/// repeat's, narrower, with a wave where the letters are, in their colour.
#[cfg(windows)]
fn milkdrop_button(app: &mut Deck, view: &mut View) {
    let area = layout::MILKDROP;
    let response = view.interact(area, "milkdrop-toggle", Sense::click()).on_hover_text("MilkDrop");
    let face = match (app.settings.milkdrop_open, response.is_pointer_button_down_on()) {
        (true, false) => sprites::REPEAT_ON,
        (true, true) => sprites::REPEAT_ON_PRESSED,
        (false, false) => sprites::REPEAT_OFF,
        (false, true) => sprites::REPEAT_OFF_PRESSED,
    };
    // Its two ends, without the letters between them.
    let left = Area::new(area.x, area.y, 6, area.height);
    let right = Area::new(area.x + 6, area.y, area.width - 6, area.height);
    view.sprite_clipped(face, area.x, area.y, left);
    view.sprite_clipped(face, area.x + area.width - face.width, area.y, right);
    let sheet = view.skin.sheet(face.sheet);
    let light = |c: &[u8; 4]| c[..3].iter().map(|v| u16::from(*v)).sum::<u16>();
    let ink = (face.x + 7..face.x + 20).filter_map(|x| sheet.pixel(x, face.y + 7)).max_by_key(light).unwrap_or([255; 4]);
    let ink = Color32::from_rgb(ink[0], ink[1], ink[2]);
    for (x, top, tall) in [(2, 6, 3), (4, 4, 7), (6, 6, 3), (8, 3, 9), (10, 6, 3)] {
        view.fill(area.x + x, area.y + top, 1, tall, ink);
    }
    if response.clicked() {
        app.settings.milkdrop_open ^= true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two displays meeting at x = 0: one without scaling on the left, a
    /// Retina one on the right. A window takes the scale of the display that
    /// holds most of it, as macOS and Windows decide.
    fn pixels_per_point(left: f32, width: f32) -> f32 {
        let on_left = (-left).clamp(0.0, width);
        if on_left > width - on_left { 1.0 } else { 2.0 }
    }

    /// Fits a window at `left` frame by frame, each frame with the scale the
    /// previous frame's size gives it, and returns the widths it had.
    fn fit_frames(left: f32, skin_scale: f32, frames: usize) -> Vec<f32> {
        let mut guard = UnitGuard::default();
        let mut width = layout::WINDOW_WIDTH as f32 * skin_scale / 2.0;
        let mut widths = Vec::new();
        for frame in 0..frames {
            let ppp = pixels_per_point(left, width);
            let unit = guard.settle(
                ppp,
                skin_scale / ppp,
                Some(pos2(left, 0.0)),
                frame as f64 / 60.0,
            );
            width = layout::WINDOW_WIDTH as f32 * unit;
            widths.push(width);
        }
        widths
    }

    #[test]
    fn a_window_across_two_scales_stops_resizing() {
        // #1424: at 3x, the window is 412 points wide on the Retina display
        // and 825 on the other, and parked at x = -356 each size puts most of
        // it on the display that wants the other.
        let widths = fit_frames(-356.0, 3.0, 120);
        let last = *widths.last().unwrap();
        let changes = widths.windows(2).filter(|pair| pair[0] != pair[1]).count();
        assert!(changes <= 2, "resized {changes} times: {widths:?}");
        assert!(
            widths[widths.len() - 60..]
                .iter()
                .all(|&width| width == last)
        );
    }

    #[test]
    fn a_window_on_one_display_keeps_whole_pixels() {
        // Wholly on the Retina display, and wholly off it.
        assert_eq!(fit_frames(100.0, 3.0, 10), vec![412.5; 10]);
        assert_eq!(fit_frames(-2000.0, 3.0, 10), vec![825.0; 10]);
    }

    #[test]
    fn a_held_window_refits_once_it_moves_or_changes_size() {
        let mut guard = UnitGuard::default();
        let at = Some(pos2(-356.0, 0.0));
        assert_eq!(guard.settle(2.0, 1.5, at, 0.0), 1.5);
        assert_eq!(guard.settle(1.0, 3.0, at, 0.1), 3.0);
        // The flip back is the resize's doing: the size stays.
        assert_eq!(guard.settle(2.0, 1.5, at, 0.2), 3.0);
        assert_eq!(guard.settle(2.0, 1.5, at, 5.0), 3.0);
        // A new size from the menu applies at once.
        assert_eq!(guard.settle(2.0, 1.0, at, 5.1), 1.0);

        let mut guard = UnitGuard::default();
        guard.settle(2.0, 1.5, at, 0.0);
        guard.settle(1.0, 3.0, at, 0.1);
        guard.settle(2.0, 1.5, at, 0.2);
        // Dragged off the seam onto the Retina display.
        assert_eq!(guard.settle(2.0, 1.5, Some(pos2(400.0, 0.0)), 3.0), 1.5);
    }

    #[test]
    fn a_window_dragged_back_slowly_refits_each_time() {
        let mut guard = UnitGuard::default();
        assert_eq!(guard.settle(2.0, 1.5, None, 0.0), 1.5);
        assert_eq!(guard.settle(1.0, 3.0, None, 1.0), 3.0);
        assert_eq!(guard.settle(2.0, 1.5, None, 3.0), 1.5);
        assert_eq!(guard.settle(1.0, 3.0, None, 5.0), 3.0);
    }
}
