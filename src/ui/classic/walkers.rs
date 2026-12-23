//! The Walk theme: little animated pictures that walk from side to side under the player's
//! buttons. They're the listener's own: the GIFs in the data folder's `mascotas`, each
//! walking to the right, as they are in it.

use std::path::Path;
use std::time::Duration;

use egui::{Color32, ColorImage, Context, Pos2, Rect, TextureHandle, Ui, pos2, vec2};
use image::{AnimationDecoder as _, RgbaImage, imageops};

use super::layout;

pub const FOLDER: &str = "mascotas";
/// How many walk at once.
const MOST: usize = 6;
/// No walk is a file bigger than this, or has more frames.
const MAX_BYTES: u64 = 4 << 20;
const MAX_FRAMES: usize = 120;
/// How tall one is at most, in its own pixels, and how many of those make a skin pixel.
const TALLEST: f32 = 64.0;
const PER_SKIN_PIXEL: f32 = 4.0;
/// The player's rows below its buttons that have nothing in them, and the first of them.
pub const FREE: u32 = 7;
pub const FREE_TOP: u32 = 107;
/// Skin pixels a second.
const SPEED: f64 = 14.0;

struct Walker {
    /// Every frame, side by side.
    sheet: ColorImage,
    texture: Option<TextureHandle>,
    /// When each frame ends, in seconds from the first one's start.
    ends: Vec<f64>,
    /// One frame, in skin pixels.
    size: egui::Vec2,
}

#[derive(Default)]
pub struct Walkers {
    looked: bool,
    all: Vec<Walker>,
}

impl Walkers {
    /// Read them, once.
    pub fn load(&mut self, folder: &Path) {
        if std::mem::replace(&mut self.looked, true) {
            return;
        }
        let Ok(files) = std::fs::read_dir(folder) else { return };
        let mut files: Vec<_> = files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"))).collect();
        files.sort();
        for path in files.into_iter().take(MOST) {
            match read(&path) {
                Ok(walker) => self.all.push(walker),
                Err(e) => log::warn!("mini player: {}: {e:#}", path.display()),
            }
        }
    }

    pub fn any(&self) -> bool {
        !self.all.is_empty()
    }

    /// Skin pixels the player grows by to have them under its buttons.
    pub fn band(&self) -> u32 {
        let tall = self.all.iter().map(|w| w.size.y).fold(0.0, f32::max);
        if self.any() { (tall.ceil() as u32 + 1).saturating_sub(FREE) } else { 0 }
    }

    pub fn forget(&mut self) {
        self.all.iter_mut().for_each(|w| w.texture = None);
    }

    /// Draw them in `strip`, walking on `ground`, the left end of the line under their feet.
    pub fn show(&mut self, ui: &Ui, strip: Rect, ground: Pos2, unit: f32, time: f64) {
        let ctx = ui.ctx().clone();
        let pixel = 1.0 / ctx.pixels_per_point();
        let painter = ui.painter().with_clip_rect(strip.intersect(ui.clip_rect()));
        let several = self.all.len() as f64;
        for (i, walker) in self.all.iter_mut().enumerate() {
            let room = f64::from(layout::WINDOW_WIDTH as f32 - 4.0 - walker.size.x).max(0.0);
            // Each at its own pace, so they meet somewhere else every time.
            let (at, left) = place(room, time * SPEED * (1.0 + 0.17 * i as f64) + 2.0 * room * i as f64 / several);
            let frames = walker.ends.len();
            let frame = frame_at(&walker.ends, time + 0.21 * i as f64);
            let x = ground.x + (2.0 + at as f32) * unit;
            let rect = Rect::from_min_size(pos2((x / pixel).round() * pixel, ground.y - walker.size.y * unit), walker.size * unit);
            let (from, to) = (frame as f32 / frames as f32, (frame + 1) as f32 / frames as f32);
            let (from, to) = if left { (to, from) } else { (from, to) };
            let uv = Rect::from_min_max(pos2(from, 0.0), pos2(to, 1.0));
            painter.image(walker.texture(&ctx, i), rect, uv, Color32::WHITE);
        }
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

impl Walker {
    fn texture(&mut self, ctx: &Context, i: usize) -> egui::TextureId {
        self.texture.get_or_insert_with(|| ctx.load_texture(format!("walker-{i}"), self.sheet.clone(), egui::TextureOptions::LINEAR)).id()
    }
}

/// Where something `walked` this far is in a `room` it goes up and down, and whether it's on
/// its way back.
fn place(room: f64, walked: f64) -> (f64, bool) {
    if room <= 0.0 {
        return (0.0, false);
    }
    let at = walked.rem_euclid(2.0 * room);
    if at < room { (at, false) } else { (2.0 * room - at, true) }
}

fn frame_at(ends: &[f64], time: f64) -> usize {
    let at = time.rem_euclid(ends.last().copied().unwrap_or(1.0));
    ends.iter().position(|end| at < *end).unwrap_or(0)
}

fn read(path: &Path) -> anyhow::Result<Walker> {
    anyhow::ensure!(std::fs::metadata(path)?.len() <= MAX_BYTES, "it's too big");
    let decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
    let (mut frames, mut ends, mut end) = (Vec::new(), Vec::new(), 0.0);
    for frame in decoder.into_frames().take(MAX_FRAMES) {
        let frame = frame?;
        let (ms, per) = frame.delay().numer_denom_ms();
        // As browsers have it: a frame of no time at all is a tenth of a second.
        let ms = f64::from(ms) / f64::from(per.max(1));
        end += if ms < 11.0 { 0.1 } else { ms / 1000.0 };
        ends.push(end);
        frames.push(frame.into_buffer());
    }
    walker(frames, ends)
}

fn walker(frames: Vec<RgbaImage>, ends: Vec<f64>) -> anyhow::Result<Walker> {
    // Only what's drawn on in some frame, so that the feet are on the ground.
    let mut drawn: Option<[u32; 4]> = None;
    for frame in &frames {
        for (x, y, _) in frame.enumerate_pixels().filter(|(.., p)| p[3] > 0) {
            let [l, t, r, b] = drawn.unwrap_or([x, y, x, y]);
            drawn = Some([l.min(x), t.min(y), r.max(x), b.max(y)]);
        }
    }
    let [l, t, r, b] = drawn.ok_or_else(|| anyhow::anyhow!("there's nothing in it"))?;
    // Pixel art is often saved at twice its size.
    let doubled = frames.iter().all(|f| f.width() % 2 == 0 && f.height() % 2 == 0 && f.enumerate_pixels().all(|(x, y, p)| p == f.get_pixel(x & !1, y & !1)));
    let ([l, t, r, b], by) = if doubled { ([l / 2, t / 2, r / 2, b / 2], 2) } else { ([l, t, r, b], 1) };
    // An even size, with the feet still at the bottom: at the usual scale, a screen pixel is
    // then exactly four of its own.
    let (w, h) = ((r - l + 1).next_multiple_of(2), (b - t + 1).next_multiple_of(2));
    let mut sheet = RgbaImage::new(w * frames.len() as u32, h);
    for (i, frame) in frames.iter().enumerate() {
        let small = if doubled { imageops::resize(frame, frame.width() / by, frame.height() / by, imageops::FilterType::Nearest) } else { frame.clone() };
        let drawn = imageops::crop_imm(&small, l, t, r - l + 1, b - t + 1).to_image();
        imageops::replace(&mut sheet, &drawn, i64::from(w) * i as i64, i64::from(h - drawn.height()));
    }
    let sheet = ColorImage::from_rgba_unmultiplied([sheet.width() as usize, sheet.height() as usize], &sheet);
    let size = vec2(w as f32, h as f32) * (TALLEST / h as f32).min(1.0) / PER_SKIN_PIXEL;
    Ok(Walker { sheet, texture: None, ends, size })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_turn_round_at_both_ends() {
        assert_eq!(place(100.0, 30.0), (30.0, false));
        assert_eq!(place(100.0, 130.0), (70.0, true));
        assert_eq!(place(100.0, 230.0), (30.0, false));
        assert_eq!(place(0.0, 30.0), (0.0, false));
    }

    #[test]
    fn each_frame_shows_for_its_time() {
        let ends = [0.04, 0.1, 0.14];
        assert_eq!([0.0, 0.05, 0.12, 0.15].map(|t| frame_at(&ends, t)), [0, 1, 2, 0]);
    }

    #[test]
    fn a_doubled_picture_is_halved_and_cut_to_what_is_drawn() {
        let mut frame = RgbaImage::new(20, 20);
        for (x, y) in (4..12).flat_map(|x| (6..18).map(move |y| (x, y))) {
            frame.put_pixel(x, y, image::Rgba([1, 2, 3, 255]));
        }
        let w = walker(vec![frame.clone(), frame], vec![0.1, 0.2]).unwrap();
        assert_eq!(w.sheet.size, [8, 6]);
        assert_eq!(w.size, vec2(1.0, 1.5));
        // It fits in what the player has free already.
        assert_eq!(Walkers { looked: true, all: vec![w] }.band(), 0);
        assert!(walker(vec![RgbaImage::new(4, 4)], vec![0.1]).is_err());
    }

    #[test]
    fn a_folder_of_gifs_is_read_and_anything_else_left_out() {
        let dir = std::env::temp_dir().join(format!("aeri-walkers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bad.gif"), b"no").unwrap();
        std::fs::write(dir.join("other.txt"), b"no").unwrap();
        let mut encoder = image::codecs::gif::GifEncoder::new(std::fs::File::create(dir.join("a.GIF")).unwrap());
        let frame = || image::Frame::from_parts(RgbaImage::from_fn(30, 41, |x, y| image::Rgba([x as u8 * 8, y as u8, 0, 255])), 0, 0, image::Delay::from_numer_denom_ms(40, 1));
        encoder.encode_frames([frame(), frame()]).unwrap();
        drop(encoder);
        let mut walkers = Walkers::default();
        walkers.load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(walkers.all.len(), 1);
        assert_eq!(walkers.all[0].ends.len(), 2);
        // 41 rows are 42, and a skin pixel of air above them.
        assert_eq!(walkers.band(), 11 + 1 - FREE);
        let mut none = Walkers::default();
        none.load(&dir);
        assert!(!none.any());
        assert_eq!(none.band(), 0);
    }
}
