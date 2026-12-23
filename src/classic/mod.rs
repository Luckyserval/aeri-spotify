//! The classic mini player's parts that aren't drawing: its skin, the sound its display and
//! MilkDrop follow, and MilkDrop itself. From Spotifast (LICENSE-spotifast.txt); what draws
//! them is in `ui/classic`.
//!
//! The sound is tapped where the engine hands it over (`Feed`). Spotify's songs are played
//! by Soloist, not the engine, so Windows is asked for what that program plays (`loopback`).
//! Neither changes what's heard.

pub mod fonts;
#[cfg(windows)]
pub mod loopback;
// These two are kept as Spotifast has them, so its fixes are easy to take: some of it isn't
// used here.
#[cfg(windows)]
#[allow(dead_code)]
pub mod milkdrop;
pub mod pixel_text;
#[allow(dead_code)]
pub mod skin;
pub mod vis;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};

static TAP: LazyLock<Arc<vis::AudioTap>> = LazyLock::new(vis::AudioTap::new);
/// Something on screen follows the sound.
static WANTED: AtomicBool = AtomicBool::new(false);
/// The song playing is Soloist's, and what the engine plays meanwhile is silence.
static SPOTIFY: AtomicBool = AtomicBool::new(false);
/// The equalizer's preamp as a gain, by its bits.
static PREAMP: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

pub fn tap() -> &'static Arc<vis::AudioTap> {
    &TAP
}

/// Follow the sound, or stop: nothing is copied while nobody looks.
pub fn listen(on: bool) {
    if WANTED.swap(on, Ordering::Relaxed) != on && !on {
        TAP.clear();
    }
}

pub fn listening() -> bool {
    WANTED.load(Ordering::Relaxed)
}

/// Said by the audio thread: whether the song playing is one Soloist plays.
pub fn set_spotify(on: bool) {
    if SPOTIFY.load(Ordering::Relaxed) != on {
        SPOTIFY.store(on, Ordering::Relaxed);
        TAP.clear();
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn spotify() -> bool {
    SPOTIFY.load(Ordering::Relaxed)
}

/// The preamp's gain, in dB; 0 with the equalizer off.
pub fn set_preamp(db: f32) {
    PREAMP.store(10f32.powf(db / 20.0).to_bits(), Ordering::Relaxed);
}

/// The preamp as the engine applies it, gliding to a new gain rather than clicking.
pub struct Preamp(f32);

impl Default for Preamp {
    fn default() -> Self {
        Self(f32::from_bits(PREAMP.load(Ordering::Relaxed)))
    }
}

impl Preamp {
    /// The gain for the next frame of sound.
    pub fn next(&mut self) -> f32 {
        let to = f32::from_bits(PREAMP.load(Ordering::Relaxed));
        self.0 = if (to - self.0).abs() < 1e-4 { to } else { self.0 + (to - self.0) * 0.002 };
        self.0
    }
}

const FEED: usize = 512;

/// A song's samples on their way to the tap, handed over a block at a time.
pub struct Feed {
    channels: usize,
    at: usize,
    left: f32,
    block: [f32; FEED],
    filled: usize,
}

impl Feed {
    pub fn new(channels: u16) -> Self {
        Self { channels: usize::from(channels.max(1)), at: 0, left: 0.0, block: [0.0; FEED], filled: 0 }
    }

    /// The next sample; `phase` is its channel.
    pub fn push(&mut self, s: f32, phase: usize) {
        self.at = phase;
        let right = if self.channels == 1 {
            self.left = s;
            s
        } else if self.at == 0 {
            self.left = s;
            return;
        } else if self.at == 1 {
            s
        } else {
            return;
        };
        self.block[self.filled] = self.left;
        self.block[self.filled + 1] = right;
        self.filled += 2;
        if self.filled == FEED {
            self.filled = 0;
            if !SPOTIFY.load(Ordering::Relaxed) {
                TAP.push(&self.block, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preamp_glides_to_its_gain_and_rests_there() {
        let mut preamp = Preamp(0.5);
        // The app's is at 0 dB here.
        let first = preamp.next();
        assert!(first > 0.5 && first < 0.51);
        (0..20_000).for_each(|_| { preamp.next(); });
        assert_eq!(preamp.next(), 1.0);
    }

    #[test]
    fn a_mono_song_feeds_both_sides_and_a_surround_one_its_front() {
        let mut mono = Feed::new(1);
        mono.push(0.5, 0);
        assert_eq!(mono.block[..2], [0.5, 0.5]);
        let mut surround = Feed::new(6);
        (0..12).for_each(|i| surround.push(i as f32, i % 6));
        assert_eq!((surround.filled, &surround.block[..4]), (4, &[0.0, 1.0, 6.0, 7.0][..]));
    }
}
