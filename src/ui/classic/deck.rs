//! What the classic mini player shows and what its buttons ask for, apart from the app: the
//! windows only read the `Deck` and add `Action`s to it, which `super::apply` carries out.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::classic::pixel_text::PixelText;
use crate::classic::skin::{Sheet, Skin};
use crate::classic::vis::Analyser;

/// The largest size: screen pixels per skin pixel.
pub const MAX_SCALE: u32 = 4;
/// How many characters the marquee shows: thirty whole ones and the edge of another.
const MARQUEE_CHARS: usize = 31;
/// Text this long fits the marquee without scrolling.
const MARQUEE_FITS: usize = 30;
/// How long the marquee waits between one-character steps.
const MARQUEE_STEP: Duration = Duration::from_millis(220);
/// What separates the end of a scrolling title from its start again.
const MARQUEE_GAP: &str = "  ***  ";
/// How long the marquee shows a notice of its own.
const NOTICE: Duration = Duration::from_secs(5);

/// What the small display shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VisMode {
    #[default]
    Bars,
    Scope,
    Off,
}

/// What the player looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Classic,
    /// With the listener's animated pictures walking under the buttons (`walkers`).
    Walk,
}

impl Theme {
    pub const ALL: [Self; 2] = [Self::Classic, Self::Walk];

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => crate::tr!("classic-theme-classic"),
            Self::Walk => crate::tr!("classic-theme-walk"),
        }
    }
}

/// How the player was left, kept with the app's settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The mini player is the classic one, not the strip or the pill.
    pub on: bool,
    pub theme: Theme,
    /// Skin pixels the theme adds under the buttons, for now.
    #[serde(skip)]
    pub band: u32,
    /// Screen pixels per skin pixel; unset, about double size.
    pub scale: Option<u8>,
    pub shaded: bool,
    pub eq_open: bool,
    pub eq_shaded: bool,
    pub preamp_db: f32,
    pub playlist_open: bool,
    pub playlist_shaded: bool,
    pub playlist_height: u32,
    pub vis: VisMode,
    pub time_remaining: bool,
    pub milkdrop_open: bool,
    pub milkdrop_height: u32,
    /// MilkDrop's own window.
    pub milkdrop_size: [f32; 2],
    pub milkdrop_pos: Option<[f32; 2]>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: true,
            theme: Theme::Classic,
            band: 0,
            scale: None,
            shaded: false,
            eq_open: false,
            eq_shaded: false,
            preamp_db: 0.0,
            // Rolled up below the player: the song's name and time at a glance.
            playlist_open: true,
            playlist_shaded: true,
            playlist_height: 174,
            vis: VisMode::Bars,
            time_remaining: false,
            milkdrop_open: false,
            milkdrop_height: 232,
            milkdrop_size: [640.0, 480.0],
            milkdrop_pos: None,
        }
    }
}

impl Settings {
    pub fn load(saved: Option<String>) -> Self {
        let mut s: Self = saved.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        s.preamp_db = if s.preamp_db.is_finite() { s.preamp_db.clamp(-12.0, 12.0) } else { 0.0 };
        s
    }

    pub fn saved(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Screen pixels per skin pixel on a screen of this scale.
    pub fn scale(&self, pixels_per_point: f32) -> u32 {
        self.scale.map_or((2.0 * pixels_per_point).round() as u32, u32::from).clamp(1, MAX_SCALE)
    }
}

/// The song playing, as the player shows it.
#[derive(Clone, Debug, Default)]
pub struct NowPlaying {
    /// Its place in the queue, from 1.
    pub number: usize,
    pub title: String,
    pub subtitle: String,
    pub duration_ms: u32,
    pub position_ms: u32,
    pub playing: bool,
    pub loading: bool,
    pub kbps: Option<u32>,
    pub khz: Option<u32>,
    pub album: Option<String>,
    pub artist: Option<String>,
}

/// The equalizer as it's set in the app.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EqSettings {
    pub on: bool,
    pub preamp_db: f32,
    pub bands_db: [f32; 10],
}

/// One line of the playlist: a song of the queue.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The song's id, to notice when the queue has changed.
    pub id: String,
    pub subtitle: String,
    pub title: String,
    pub duration_ms: u32,
    pub current: bool,
    pub album: Option<String>,
    pub artist: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    TogglePlay,
    Previous,
    Next,
    /// To this many milliseconds.
    Seek(u32),
    SetVolume(u8),
    /// -1 (left) to 1 (right).
    SetBalance(f32),
    ToggleMono,
    ToggleShuffle,
    SetRepeat(bool),
    ToggleEq,
    SetEqBand(usize, f32),
    SetEqPreamp(f32),
    SetEq([f32; 10]),
    BigWindow,
    Minimize,
    ToggleOnTop,
    Quit,
    PlayRow(usize),
    RemoveRows(Vec<usize>),
    ClearQueue,
    Search,
    Liked,
    Album(String),
    Artist(String),
    /// The playlist in this place of `Deck::playlists`.
    PlayPlaylist(usize),
    SaveQueue,
    /// MilkDrop in a window of its own, over the whole screen or not.
    MilkdropWindow { full: bool },
    /// The next preset (1) or the one before (-1).
    MilkdropEffect(i32),
}

/// What the windows remember while they're open.
pub struct State {
    pub skin: Arc<Skin>,
    textures: HashMap<Sheet, egui::TextureHandle>,
    /// The balance while its thumb is held, for the marquee to say.
    pub balance_preview: Option<f32>,
    marquee_text: String,
    marquee_offset: usize,
    marquee_moved: Option<Instant>,
    pub analyser: Analyser,
    /// The playlist's first row in view, the rows picked, and what's left of a turn of the
    /// wheel and of a drag of its corner.
    pub playlist_scroll: usize,
    pub playlist_selection: std::collections::HashSet<usize>,
    pub playlist_wheel: f32,
    pub playlist_resize: f32,
    pub milkdrop_resize: f32,
    pub playlist_text: PixelText,
    /// The song the playlist was last scrolled to.
    pub followed: Option<(usize, usize)>,
}

pub struct Deck {
    pub settings: Settings,
    pub state: State,
    pub actions: Vec<Action>,
    pub seek_preview: Option<f32>,
    pub volume_preview: Option<f32>,
    pub now: Option<NowPlaying>,
    pub volume: u8,
    pub balance: f32,
    pub mono: bool,
    pub shuffle: bool,
    pub repeat: bool,
    pub on_top: bool,
    pub eq: EqSettings,
    pub rows: Vec<Row>,
    /// The names of the playlists there are to play.
    pub playlists: Vec<String>,
    /// What the app has to say, in the marquee.
    pub notice: Option<String>,
    own_notice: Option<(String, Instant)>,
    pub walkers: super::walkers::Walkers,
    #[cfg(windows)]
    pub milkdrop: super::milkdrop::MilkDrop,
}

impl Deck {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            state: State {
                skin: Skin::builtin(),
                textures: HashMap::new(),
                balance_preview: None,
                marquee_text: String::new(),
                marquee_offset: 0,
                marquee_moved: None,
                analyser: Analyser::default(),
                playlist_scroll: 0,
                playlist_selection: Default::default(),
                playlist_wheel: 0.0,
                playlist_resize: 0.0,
                milkdrop_resize: 0.0,
                playlist_text: PixelText::default(),
                followed: None,
            },
            actions: Vec::new(),
            seek_preview: None,
            volume_preview: None,
            now: None,
            volume: 0,
            balance: 0.0,
            mono: false,
            shuffle: false,
            repeat: false,
            on_top: false,
            eq: EqSettings::default(),
            rows: Vec::new(),
            playlists: Vec::new(),
            notice: None,
            own_notice: None,
            walkers: Default::default(),
            #[cfg(windows)]
            milkdrop: Default::default(),
        }
    }

    /// Say something of the player's own in the marquee for a moment.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn say(&mut self, text: impl Into<String>) {
        self.own_notice = Some((text.into(), Instant::now()));
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref().or(self.own_notice.as_ref().filter(|(_, at)| at.elapsed() < NOTICE).map(|(text, _)| text.as_str()))
    }

    /// The display and MilkDrop have a sound to follow.
    pub fn sounding(&self) -> bool {
        self.now.as_ref().is_some_and(|now| now.playing)
    }
}

impl State {
    /// The skin's sheets as textures, made the first time they're needed.
    pub fn textures(&mut self, ctx: &egui::Context) -> HashMap<Sheet, egui::TextureId> {
        for sheet in Sheet::ALL {
            self.textures.entry(sheet).or_insert_with(|| {
                let bitmap = self.skin.sheet(sheet);
                let image = egui::ColorImage::from_rgba_unmultiplied([bitmap.width as usize, bitmap.height as usize], &bitmap.rgba);
                ctx.load_texture(format!("classic-{}", sheet.file_stem()), image, egui::TextureOptions::NEAREST)
            });
        }
        self.textures.iter().map(|(sheet, handle)| (*sheet, handle.id())).collect()
    }

    /// Back to the full window: what only this one drew with goes.
    pub fn forget(&mut self) {
        if !self.textures.is_empty() {
            self.textures.clear();
            self.playlist_text.clear();
            self.followed = None;
        }
    }

    /// What of `text` the marquee shows now, and how far in it is.
    pub fn marquee(&mut self, text: &str, now: Instant) -> (String, usize) {
        if text != self.marquee_text {
            self.marquee_text = text.to_owned();
            self.marquee_offset = 0;
            self.marquee_moved = Some(now);
        }
        let mut chars: Vec<char> = self.marquee_text.chars().collect();
        if chars.len() <= MARQUEE_FITS {
            return (self.marquee_text.clone(), 0);
        }
        chars.extend(MARQUEE_GAP.chars());
        let moved = self.marquee_moved.get_or_insert(now);
        let steps = (now.saturating_duration_since(*moved).as_millis() / MARQUEE_STEP.as_millis()) as usize;
        if steps > 0 {
            self.marquee_offset = self.marquee_offset.wrapping_add(steps);
            *moved += MARQUEE_STEP * steps as u32;
        }
        let offset = self.marquee_offset;
        ((0..MARQUEE_CHARS).map(|i| chars[(offset + i) % chars.len()]).collect(), offset)
    }

    /// The marquee is on the move, so it wants frames.
    pub fn marquee_scrolling(&self) -> bool {
        self.marquee_text.chars().count() > MARQUEE_FITS
    }
}

/// The text with the gap it scrolls through, for drawing it as pixels.
pub fn marquee_strip(text: &str) -> String {
    format!("{text}{MARQUEE_GAP}")
}

/// A length or a place in a song: 0:05, 1:02:03.
pub fn clock(ms: u32) -> String {
    let (hours, minutes, seconds) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_title_scrolls_a_letter_at_a_time_and_a_short_one_stays() {
        let mut state = Deck::new(Settings::default()).state;
        let start = Instant::now();
        assert_eq!(state.marquee("Short", start), ("Short".into(), 0));
        assert!(!state.marquee_scrolling());
        let long = "An artist - a title that does not fit in it";
        assert_eq!(state.marquee(long, start).0, long[..31]);
        assert_eq!(state.marquee(long, start + MARQUEE_STEP).0, long[1..32]);
        assert!(state.marquee_scrolling());
    }

    #[test]
    fn settings_come_back_and_broken_ones_start_afresh() {
        let mut s = Settings { scale: Some(3), eq_open: true, ..Default::default() };
        assert_eq!(Settings::load(Some(s.saved())), s);
        assert_eq!(Settings::load(Some("nonsense".into())), Settings::default());
        // Saved by a version with fewer of them.
        assert_eq!(Settings::load(Some("{\"on\":false}".into())), Settings { on: false, ..Default::default() });
        assert_eq!((s.scale(1.0), Settings::default().scale(1.0), Settings::default().scale(1.5)), (3, 2, 3));
        s.scale = Some(200);
        assert_eq!(s.scale(1.0), MAX_SCALE);
    }

    #[test]
    fn times_read_as_winamps() {
        assert_eq!([clock(5_000), clock(754_000), clock(3_723_000)], ["0:05", "12:34", "1:02:03"]);
    }
}
