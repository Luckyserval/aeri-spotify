//! The ponies walking about Aeri's own window, over the pages: the GIFs in the walkers'
//! `pantalla` folder. They're only painted, so a click on one goes to what's under it.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::{self, Pos2, Rect, Vec2, pos2, vec2};

use super::App;
use super::classic::walkers::{self, Walker};

/// How many at once.
pub(super) const MOST: usize = 40;
/// Points a second, for the slowest and the fastest.
const SPEED: [f32; 2] = [26.0, 48.0];
/// The least they go before turning, and the most they go up or down on the way.
const STRETCH: f32 = 90.0;
const CLIMB: f32 = 90.0;
/// How tall a big picture is made; pixel art no taller shows as it is.
const TALLEST: f32 = 64.0;

struct Roamer {
    file: String,
    walker: Box<Walker>,
    /// Where its feet are, and where they're going.
    at: Pos2,
    to: Pos2,
    speed: f32,
    left: bool,
    /// So that they don't all step at once.
    ahead: f64,
}

#[derive(Default)]
pub(super) struct Roam {
    looked: bool,
    all: Vec<Roamer>,
    coming: Option<mpsc::Receiver<(String, Box<Walker>)>>,
    dice: Dice,
}

struct Dice(u64);

impl Default for Dice {
    fn default() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64);
        Self(now | 1)
    }
}

impl Dice {
    /// From `a` to `b`.
    fn between(&mut self, a: f32, b: f32) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        a + (b - a).max(0.0) * ((self.0 >> 40) as f32 / (1u64 << 24) as f32)
    }

    fn place(&mut self, room: Rect) -> Pos2 {
        pos2(self.between(room.left(), room.right()), self.between(room.top(), room.bottom()))
    }

    /// Where one at `at` goes next: far enough along not to spin, and never steeply.
    fn next(&mut self, at: Pos2, room: Rect) -> Pos2 {
        let (before, after) = ((at.x - STRETCH - room.left()).max(0.0), (room.right() - at.x - STRETCH).max(0.0));
        let y = self.between((at.y - CLIMB).max(room.top()), (at.y + CLIMB).min(room.bottom()));
        if before + after <= 0.0 {
            // Too narrow a window for that: to its other side.
            return pos2(if at.x > room.center().x { room.left() } else { room.right() }, y);
        }
        let x = self.between(0.0, before + after);
        pos2(if x < before { room.left() + x } else { at.x + STRETCH + x - before }, y)
    }
}

impl Roam {
    /// Look in the folder again: it has changed.
    pub(super) fn reload(&mut self) {
        self.looked = false;
    }

    /// Those already out stay where they are; new ones are read on a thread of their own.
    fn load(&mut self, folder: &Path, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.looked, true) {
            let mut files = super::ponies::gifs(folder);
            files.truncate(MOST);
            self.all.retain(|r| files.contains(&r.file));
            files.retain(|f| !self.all.iter().any(|r| r.file == *f));
            self.coming = None;
            if !files.is_empty() {
                let (tell, coming) = mpsc::channel();
                let (folder, ctx) = (folder.to_owned(), ctx.clone());
                let read = move || {
                    for file in files {
                        match walkers::bytes(&folder.join(&file)).and_then(|gif| walkers::read(&gif)) {
                            Ok(walker) => {
                                if tell.send((file, Box::new(walker))).is_err() {
                                    return;
                                }
                                ctx.request_repaint();
                            }
                            Err(e) => log::warn!("ponies: {file}: {e:#}"),
                        }
                    }
                };
                match std::thread::Builder::new().name("roaming ponies".into()).spawn(read) {
                    Ok(_) => self.coming = Some(coming),
                    Err(e) => log::warn!("ponies: {e}"),
                }
            }
        }
    }

    fn step(&mut self, room: Rect, dt: f32) {
        while let Some((file, walker)) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) {
            let at = self.dice.place(room);
            let (to, speed) = (self.dice.next(at, room), self.dice.between(SPEED[0], SPEED[1]));
            let ahead = f64::from(self.dice.between(0.0, 2.0));
            self.all.push(Roamer { ahead, file, walker, at, to, speed, left: to.x < at.x });
        }
        for r in &mut self.all {
            // The window may be smaller than it was.
            r.at = room.clamp(r.at);
            r.to = room.clamp(r.to);
            let way = r.to - r.at;
            let step = r.speed * dt;
            if way.length() <= step.max(1.0) {
                r.at = r.to;
                r.to = self.dice.next(r.at, room);
            } else {
                r.at += way.normalized() * step;
            }
            if (r.to.x - r.at.x).abs() > 0.5 {
                r.left = r.to.x < r.at.x;
            }
        }
        // Those nearer the bottom are in front.
        self.all.sort_by(|a, b| a.at.y.total_cmp(&b.at.y));
    }

    /// Their textures are given back while the window can't be seen.
    pub(super) fn forget(&mut self) {
        self.all.iter_mut().for_each(|r| r.walker.forget());
    }
}

/// How big one's drawn, in points: its own pixels, whole, unless it's a big picture.
fn size(art: Vec2, ppp: f32) -> Vec2 {
    if art.y > TALLEST { art * (TALLEST / art.y) } else { art * ppp.round().max(1.0) / ppp }
}

impl App {
    /// Over everything but dialogs and menus, clear of the top row and the player bar.
    pub(super) fn roaming_ponies(&mut self, ctx: &egui::Context) {
        let options = self.pony_options;
        if self.window_hidden || !options.shown || (self.np_open && !options.over_now_playing) {
            self.roam.forget();
            return;
        }
        self.roam.load(&super::ponies::Place::Screen.folder(self.backend.data_dir()), ctx);
        let bar = if self.fullscreen { 0.0 } else { self.bar_height() };
        let screen = ctx.content_rect();
        let look = options.screen;
        let side = 36.0 * look.size;
        let mut room = Rect::from_min_max(screen.min + vec2(side, 64.0 + TALLEST * look.size), screen.max - vec2(side, bar + 6.0));
        if options.along_the_bottom {
            room.min.y = room.max.y;
        }
        // However small the window.
        room.min = room.min.min(room.max);
        self.roam.step(room, ctx.input(|i| i.stable_dt).min(0.1) * look.speed);
        if self.roam.all.is_empty() {
            return;
        }
        let ppp = ctx.pixels_per_point();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("roaming-ponies")));
        for r in &mut self.roam.all {
            let size = size(r.walker.art(), ppp) * look.size;
            let min = r.at - vec2(size.x / 2.0, size.y);
            let min = pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
            r.walker.paint(&painter, Rect::from_min_size(min, size), r.left, r.ahead, look.opacity, &r.file);
        }
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_stay_inside_and_never_turn_on_the_spot() {
        let mut dice = Dice(12345);
        for room in [Rect::from_min_max(pos2(36.0, 120.0), pos2(1200.0, 700.0)), Rect::from_min_max(pos2(36.0, 120.0), pos2(150.0, 121.0))] {
            let mut at = dice.place(room);
            for _ in 0..2000 {
                let to = dice.next(at, room);
                assert!(room.expand(0.01).contains(to), "{to} not in {room}");
                assert!((to.x - at.x).abs() >= 50.0, "{at} to {to}");
                assert!((to.y - at.y).abs() <= CLIMB + 0.01);
                at = to;
            }
        }
    }

    #[test]
    fn pixel_art_keeps_whole_pixels_and_big_pictures_shrink() {
        assert_eq!(size(vec2(40.0, 46.0), 1.0), vec2(40.0, 46.0));
        assert_eq!(size(vec2(40.0, 46.0), 1.25), vec2(32.0, 36.8));
        assert_eq!(size(vec2(100.0, 128.0), 1.0), vec2(50.0, 64.0));
    }
}
