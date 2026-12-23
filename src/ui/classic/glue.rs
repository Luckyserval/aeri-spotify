//! The app's side of the classic mini player: what its `Deck` shows, and what's asked of it.

use std::time::Duration;

use eframe::egui;

use super::deck::{Action, EqSettings, NowPlaying, Row, Theme};
use super::{Deck, window_size};
use crate::model::Target;
use crate::ui::queue::Repeat;
use crate::ui::{App, LibTab, Page, mini};

/// Once a frame, before the mini player's window is seen to: the window's size, what the
/// display and MilkDrop follow, and MilkDrop's process.
pub(in crate::ui) fn tick(app: &mut App, ctx: &egui::Context) {
    let on = app.classic.settings.on;
    let deck = &mut app.classic;
    deck.walkers.load(&app.backend.data_dir().join(super::walkers::FOLDER));
    deck.settings.band = if deck.settings.theme == Theme::Walk { deck.walkers.band() } else { 0 };
    let up = on && app.mini.showing() && !mini::video_active() && !app.window_hidden;
    mini::set_classic(on.then(|| {
        let unit = if app.mini.busy() { super::unit(&app.classic.settings, ctx) } else { app.classic.settings.scale(ctx.pixels_per_point()) as f32 / ctx.pixels_per_point() };
        window_size(&app.classic.settings, unit)
    }));
    crate::classic::set_preamp(if on && app.eq_on { app.classic.settings.preamp_db } else { 0.0 });
    if up || milkdrop_window(&app.classic) {
        sync(app);
    } else if !app.mini.busy() {
        app.classic.state.forget();
        app.classic.walkers.forget();
        #[cfg(windows)]
        app.classic.milkdrop.forget();
    }
    crate::classic::listen(app.playing() && (up || milkdrop_window(&app.classic)));
    #[cfg(windows)]
    {
        crate::classic::loopback::sync();
        let folder = app.backend.data_dir().join("milkdrop");
        super::milkdrop::sync(&mut app.classic, ctx, folder);
    }
    apply(app, ctx);
}

/// The classic player, over the whole window.
pub(in crate::ui) fn show(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    ui.painter().rect_filled(ctx.content_rect(), 0.0, egui::Color32::BLACK);
    app.mini.note_work_area(&ctx);
    super::show(&mut app.classic, ui);
    apply(app, &ctx);
}

fn milkdrop_window(deck: &Deck) -> bool {
    #[cfg(windows)]
    return deck.milkdrop.window_open();
    #[cfg(not(windows))]
    {
        let _ = deck;
        false
    }
}

/// Bring the deck up to date with the app.
fn sync(app: &mut App) {
    let status = &app.audio.status;
    let now = app.current().map(|track| {
        let info = app.stream_info_for(&track.id);
        NowPlaying {
            number: app.queue.index.map_or(1, |i| i + 1),
            title: track.title.clone(),
            subtitle: track.artist_line(),
            duration_ms: status.duration().map(|d| d.as_millis() as u32).filter(|ms| *ms > 0).unwrap_or(track.duration.unwrap_or(0) * 1000),
            position_ms: status.position_smooth().as_millis() as u32,
            playing: app.playing(),
            loading: app.buffering,
            kbps: info.as_ref().and_then(|i| i.kbps),
            khz: info.as_ref().and_then(|i| i.sample_rate).map(|hz| (hz + 500) / 1000),
            album: track.album.as_ref().and_then(|a| a.id.clone()),
            artist: track.first_artist_id().map(str::to_owned),
        }
    });
    let deck = &mut app.classic;
    deck.now = now;
    deck.volume = (app.audio.volume() * 100.0).round().clamp(0.0, 100.0) as u8;
    deck.balance = f32::from(app.stereo.balance) / 100.0;
    deck.mono = app.stereo.mono;
    deck.shuffle = app.queue.shuffled();
    deck.repeat = app.queue.repeat != Repeat::Off;
    deck.on_top = app.mini.pinned;
    deck.eq = EqSettings { on: app.eq_on, preamp_db: deck.settings.preamp_db, bands_db: app.eq_gains };
    deck.notice = app.toast.as_ref().map(|(text, _)| text.clone());
    if !deck.settings.playlist_open || deck.settings.playlist_shaded {
        return;
    }
    // The queue again only when it has changed: it can be thousands of songs.
    let current = app.queue.index;
    let entries = &app.queue.entries;
    // The song playing says how long it is even where its listing didn't.
    let playing_ms = deck.now.as_ref().map_or(0, |now| now.duration_ms);
    let length = |i: usize, track: &crate::model::Track| track.duration.map_or(if current == Some(i) { playing_ms } else { 0 }, |s| s * 1000);
    let same = deck.rows.len() == entries.len()
        && deck.rows.iter().zip(entries).enumerate().all(|(i, (row, e))| row.current == (current == Some(i)) && row.duration_ms == length(i, &e.track) && row.id == e.track.id && row.title == e.track.title);
    if !same {
        // The rows picked are places in the list, which other songs may have now.
        if deck.rows.len() != entries.len() || deck.rows.iter().zip(entries).any(|(row, e)| row.id != e.track.id) {
            deck.state.playlist_selection.clear();
        }
        deck.rows = entries
            .iter()
            .enumerate()
            .map(|(i, e)| Row {
                id: e.track.id.clone(),
                subtitle: e.track.artist_line(),
                title: e.track.title.clone(),
                duration_ms: length(i, &e.track),
                current: current == Some(i),
                album: e.track.album.as_ref().and_then(|a| a.id.clone()),
                artist: e.track.first_artist_id().map(str::to_owned),
            })
            .collect();
    }
    let playlists = app.library.as_ref().map(|l| &l.playlists).or(app.sidebar_cache.as_ref());
    let playlists = playlists.map(Vec::as_slice).unwrap_or_default();
    if !deck.playlists.iter().eq(playlists.iter().map(|c| &c.title)) {
        deck.playlists = playlists.iter().map(|c| c.title.clone()).collect();
    }
}

/// Carry out what the windows asked for.
fn apply(app: &mut App, ctx: &egui::Context) {
    use crate::ui::Action as Ask;
    for action in std::mem::take(&mut app.classic.actions) {
        match action {
            Action::TogglePlay => app.toggle(),
            Action::Previous => app.prev(),
            Action::Next => app.next(),
            Action::Seek(ms) => app.seek_to(Duration::from_millis(ms.into())),
            Action::SetVolume(percent) => app.audio.set_volume(f32::from(percent) / 100.0),
            Action::SetBalance(balance) => {
                app.stereo.balance = (balance * 100.0).round() as i8;
                app.audio.set_stereo(app.stereo);
            }
            Action::ToggleMono => {
                app.stereo.mono ^= true;
                app.audio.set_stereo(app.stereo);
            }
            Action::ToggleShuffle => app.toggle_shuffle(),
            Action::SetRepeat(on) => app.queue.repeat = if on { Repeat::All } else { Repeat::Off },
            Action::ToggleEq => {
                app.eq_on ^= true;
                app.set_eq();
            }
            Action::SetEqBand(band, db) => {
                app.eq_gains[band] = db;
                app.set_eq();
            }
            Action::SetEq(gains) => {
                app.eq_gains = gains;
                app.set_eq();
            }
            Action::SetEqPreamp(db) => app.classic.settings.preamp_db = db,
            Action::BigWindow => app.actions.push(Ask::Mini(false)),
            Action::Minimize => app.mini.minimize(ctx),
            Action::ToggleOnTop => app.mini.set_pinned(ctx, !app.mini.pinned),
            Action::Quit => app.quit(ctx),
            Action::PlayRow(row) => app.actions.push(Ask::QueueJump(row)),
            Action::RemoveRows(rows) => app.actions.push(Ask::QueueRemoveMany(rows)),
            Action::ClearQueue => app.actions.push(Ask::QueueClear),
            Action::Search => {
                app.actions.push(Ask::Mini(false));
                app.search_refocus = true;
            }
            Action::Liked => app.actions.extend([Ask::Mini(false), Ask::Go(Page::Library(LibTab::Songs))]),
            Action::Album(id) => app.actions.extend([Ask::Mini(false), Ask::Open(Target::Album(id))]),
            Action::Artist(id) => app.actions.extend([Ask::Mini(false), Ask::Open(Target::Artist(id))]),
            Action::PlayPlaylist(index) => {
                let playlists = app.library.as_ref().map(|l| &l.playlists).or(app.sidebar_cache.as_ref());
                if let Some(card) = playlists.and_then(|p| p.get(index)) {
                    app.actions.push(Ask::PlayCollection(card.target.clone(), false));
                }
            }
            Action::SaveQueue => {
                let tracks = app.queue.entries.iter().map(|e| e.track.clone()).collect();
                app.actions.extend([Ask::Mini(false), Ask::NewPlaylist(tracks)]);
            }
            #[cfg(windows)]
            Action::MilkdropWindow { full } => app.classic.milkdrop.set_window(Some(full)),
            #[cfg(windows)]
            Action::MilkdropEffect(by) => app.classic.milkdrop.step(by),
            #[cfg(not(windows))]
            Action::MilkdropWindow { .. } | Action::MilkdropEffect(_) => {}
        }
    }
}
