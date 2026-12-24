//! The Walk theme: little animated pictures that walk from side to side along the player's
//! bottom edge, in front of its buttons. They're the listener's own: the GIFs in the data folder's `mascotas`, each
//! walking to the right, as they are in it.

use std::path::Path;
use std::time::Duration;

use egui::{Color32, ColorImage, Context, Pos2, Rect, TextureHandle, Ui, pos2, vec2};
use image::{AnimationDecoder as _, RgbaImage, imageops};

use super::layout;

pub const FOLDER: &str = "mascotas";
/// How many walk at once.
pub const MOST: usize = 12;
/// No walk is a file bigger than this, or has more frames.
const MAX_BYTES: u64 = 4 << 20;
const MAX_FRAMES: usize = 120;
/// How wide and how tall the picture with every frame can be.
const SHEET: [u32; 2] = [4096, 8192];
/// How tall each is, in skin pixels: up to the buttons' lower half.
const HEIGHT: f32 = 16.0;
/// Skin pixels a second.
const SPEED: f64 = 14.0;

/// How the listener has them.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Look {
    /// Times what they'd be.
    pub size: f32,
    pub speed: f32,
    pub opacity: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { size: 1.0, speed: 1.0, opacity: 1.0 }
    }
}

pub struct Walker {
    /// Every frame, in rows of `across`, each with a clear line above it.
    sheet: ColorImage,
    across: usize,
    texture: Option<TextureHandle>,
    /// When each frame ends, in seconds from the first one's start.
    ends: Vec<f64>,
    /// One frame, in skin pixels.
    size: egui::Vec2,
    /// And in its own.
    art: egui::Vec2,
}

#[derive(Default)]
pub struct Walkers {
    pub look: Look,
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
            match bytes(&path).and_then(|gif| read(&gif)) {
                Ok(walker) => self.all.push(walker),
                Err(e) => log::warn!("mini player: {}: {e:#}", path.display()),
            }
        }
    }

    /// Look in the folder again: it has changed.
    pub fn reload(&mut self) {
        *self = Self { look: self.look, ..Self::default() };
    }

    pub fn any(&self) -> bool {
        !self.all.is_empty()
    }

    pub fn forget(&mut self) {
        self.all.iter_mut().for_each(Walker::forget);
    }

    /// Draw them walking on `ground`, the left end of the line under their feet.
    pub fn show(&mut self, ui: &Ui, ground: Pos2, unit: f32, time: f64) {
        let ctx = ui.ctx().clone();
        let pixel = 1.0 / ctx.pixels_per_point();
        let several = self.all.len() as f64;
        let look = self.look;
        let speed = SPEED * f64::from(look.speed);
        for (i, walker) in self.all.iter_mut().enumerate() {
            let size = walker.size * look.size;
            let room = f64::from(layout::WINDOW_WIDTH as f32 - 4.0 - size.x).max(0.0);
            // Each at its own pace, so they meet somewhere else every time.
            let (at, left) = place(room, time * speed * (1.0 + 0.17 * i as f64) + 2.0 * room * i as f64 / several);
            let x = ground.x + (2.0 + at as f32) * unit;
            let rect = Rect::from_min_size(pos2((x / pixel).round() * pixel, ground.y - size.y * unit), size * unit);
            walker.paint(ui.painter(), rect, left, 0.21 * i as f64, look.opacity, &i.to_string());
        }
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}

impl Walker {
    /// Walking on the spot, as big as fits in `room`.
    pub fn stand(&mut self, ui: &Ui, room: Rect, name: &str) {
        let scale = (room.width() / self.size.x).min(room.height() / self.size.y);
        self.paint(ui.painter(), Rect::from_center_size(room.center(), self.size * scale), false, 0.0, 1.0, name);
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }

    /// Its frame for now, `ahead` seconds on.
    pub fn paint(&mut self, painter: &egui::Painter, rect: Rect, left: bool, ahead: f64, opacity: f32, name: &str) {
        let uv = self.uv(painter.ctx().input(|i| i.time) + ahead);
        let uv = if left { Rect::from_min_max(uv.right_top(), uv.left_bottom()) } else { uv };
        let texture = self.texture(painter.ctx(), name);
        painter.image(texture, rect, uv, Color32::WHITE.gamma_multiply(opacity));
    }

    pub fn art(&self) -> egui::Vec2 {
        self.art
    }

    pub fn forget(&mut self) {
        self.texture = None;
    }

    /// Where in the sheet the frame for this moment is.
    fn uv(&self, time: f64) -> Rect {
        let frame = frame_at(&self.ends, time);
        let down = self.ends.len().div_ceil(self.across);
        let cell = vec2(1.0 / self.across as f32, 1.0 / down as f32);
        let min = pos2((frame % self.across) as f32 * cell.x, (frame / self.across) as f32 * cell.y);
        // Without the clear line.
        Rect::from_min_max(min + vec2(0.0, 1.0 / self.sheet.size[1] as f32), min + cell)
    }

    fn texture(&mut self, ctx: &Context, i: &str) -> egui::TextureId {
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

pub fn bytes(path: &Path) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(std::fs::metadata(path)?.len() <= MAX_BYTES, "it's too big");
    Ok(std::fs::read(path)?)
}

pub fn read(gif: &[u8]) -> anyhow::Result<Walker> {
    anyhow::ensure!(gif.len() as u64 <= MAX_BYTES, "it's too big");
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(gif))?;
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
    // With nothing at its sides, or it would blend with the frames beside it.
    let (w, h) = (r - l + 3, b - t + 1);
    let across = (SHEET[0] / w).clamp(1, frames.len() as u32);
    let down = (frames.len() as u32).div_ceil(across);
    anyhow::ensure!(w <= SHEET[0] && down * (h + 1) <= SHEET[1], "it's too big a picture");
    let mut sheet = RgbaImage::new(w * across, (h + 1) * down);
    for (i, frame) in frames.iter().enumerate() {
        let small = if doubled { imageops::resize(frame, frame.width() / by, frame.height() / by, imageops::FilterType::Nearest) } else { frame.clone() };
        let drawn = imageops::crop_imm(&small, l, t, r - l + 1, b - t + 1).to_image();
        imageops::replace(&mut sheet, &drawn, i64::from(w * (i as u32 % across)) + 1, i64::from((h + 1) * (i as u32 / across)) + 1);
    }
    let sheet = ColorImage::from_rgba_unmultiplied([sheet.width() as usize, sheet.height() as usize], &sheet);
    let size = vec2(w as f32 / h as f32, 1.0) * HEIGHT;
    Ok(Walker { sheet, across: across as usize, texture: None, ends, size, art: vec2(w as f32, h as f32) })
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
        // 4 by 6, with a clear column at each side of both frames.
        assert_eq!(w.sheet.size, [12, 7]);
        assert_eq!(w.size, vec2(HEIGHT, HEIGHT));
        assert!(walker(vec![RgbaImage::new(4, 4)], vec![0.1]).is_err());
    }

    #[test]
    fn many_wide_frames_go_in_rows() {
        let frame = RgbaImage::from_fn(398, 51, |x, _| image::Rgba([(x % 2) as u8, 2, 3, 255]));
        let w = walker(vec![frame; 25], (1..=25).map(f64::from).collect()).unwrap();
        // Ten across of 400 by 52.
        assert_eq!((w.across, w.sheet.size), (10, [4000, 156]));
        let uv = w.uv(11.5);
        assert!((uv.left() - 0.1).abs() < 1e-5 && (uv.top() - 53.0 / 156.0).abs() < 1e-5 && (uv.bottom() - 104.0 / 156.0).abs() < 1e-5, "{uv}");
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
        assert_eq!(walkers.all[0].size.y, HEIGHT);
        let mut none = Walkers::default();
        none.load(&dir);
        assert!(!none.any());
    }
}
