//! Songs played from Spotify itself.
//!
//! A Spotify song's id is its URI (`spotify:track:…`), which nothing of YouTube's looks
//! like. Spotify's own player puts its sound out (`soloist`); its `stream::Shared` holds no
//! audio, and a decoder opened over it is silence that lasts as long as the song does.
//! The connection here is librespot's, for the library, the home and search (`spotify_web`).
//!
//! Signing in is Spotify's own page in the browser. Only the reusable credential it leads
//! to is kept, in the system's credential store. Spotify Premium is required.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::{Session, SessionConfig};

const VAULT: &str = "spotify playback";
const PREFIX: &str = "spotify:track:";
/// Spotify's desktop client, the identity librespot plays as.
const CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
const REDIRECT: &str = "http://127.0.0.1:8898/login";
const LOGIN_WAIT: Duration = Duration::from_secs(5 * 60);

/// Whether `id` is a song of Spotify's rather than of YouTube's.
pub fn is(id: &str) -> bool {
    id.strip_prefix(PREFIX).is_some_and(|id| id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub fn id_of(track: &str) -> String {
    format!("{PREFIX}{track}")
}

// ---------------------------------------------------------------------------- session

static SESSION: tokio::sync::Mutex<Option<Session>> = tokio::sync::Mutex::const_new(None);

/// Whether there's a saved sign-in, so connecting needn't ask for one in the browser.
pub fn signed_in(data_dir: &Path) -> bool {
    crate::vault::get(VAULT, data_dir).is_some()
}

/// The connection to Spotify: the one there is, a new one with the saved sign-in, or after
/// signing in in the browser.
pub async fn session(data_dir: &Path) -> Result<Session> {
    let mut current = SESSION.lock().await;
    if let Some(s) = current.as_ref().filter(|s| !s.is_invalid()) {
        return Ok(s.clone());
    }
    let saved = crate::vault::get(VAULT, data_dir).and_then(|b| serde_json::from_slice::<Credentials>(&b).ok());
    let session = match saved {
        Some(credentials) => match connect(credentials, data_dir).await {
            Ok(s) => s,
            Err(e) if refused(&e) => {
                log::warn!("spotify: the saved sign-in was refused, signing in again: {e}");
                crate::vault::delete(VAULT, data_dir);
                connect(sign_in().await?, data_dir).await.map_err(said)?
            }
            Err(e) => return Err(said(e)),
        },
        None => connect(sign_in().await?, data_dir).await.map_err(said)?,
    };
    *current = Some(session.clone());
    Ok(session)
}

/// Spotify turned the sign-in itself down. (Its own error type isn't public.)
fn refused(e: &librespot_core::Error) -> bool {
    e.to_string().contains("Bad credentials")
}

fn said(e: librespot_core::Error) -> anyhow::Error {
    anyhow!("Spotify: {e}")
}

async fn connect(credentials: Credentials, data_dir: &Path) -> std::result::Result<Session, librespot_core::Error> {
    // Holds the credential Spotify answers with in memory, for the vault below.
    let cache = Cache::new::<&Path>(None, None, None, None)?.with_memory_credentials();
    let session = Session::new(SessionConfig::default(), Some(cache.clone()));
    session.connect(credentials, true).await?;
    if let Some(saved) = cache.credentials() {
        match serde_json::to_vec(&saved) {
            Ok(b) => {
                let dir = data_dir.to_path_buf();
                let kept = tokio::task::spawn_blocking(move || crate::vault::set(VAULT, &dir, &b)).await;
                if !matches!(kept, Ok(Ok(()))) {
                    log::warn!("spotify: the sign-in couldn't be saved");
                }
            }
            Err(e) => log::warn!("spotify: the sign-in couldn't be saved: {e}"),
        }
    }
    // The account's country comes just after, and songs are looked up by it.
    for _ in 0..60 {
        if !session.country().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    log::info!("spotify: connected");
    Ok(session)
}

/// Opens Spotify's sign-in page in the browser and waits for it.
async fn sign_in() -> Result<Credentials> {
    log::info!("spotify: signing in, in the browser");
    let (tx, rx) = tokio::sync::oneshot::channel();
    // A thread of its own: librespot's listener can't be called off, and mustn't keep the
    // app from closing.
    std::thread::spawn(move || {
        let token = librespot_oauth::OAuthClientBuilder::new(CLIENT_ID, REDIRECT, vec!["streaming"])
            .open_in_browser()
            .with_custom_message("Signed in to Spotify. You can close this page and go back to the app.")
            .build()
            .and_then(|c| c.get_access_token());
        let _ = tx.send(token);
    });
    match tokio::time::timeout(LOGIN_WAIT, rx).await {
        Ok(Ok(Ok(token))) => Ok(Credentials::with_access_token(token.access_token)),
        Ok(Ok(Err(e))) => bail!("Spotify sign-in: {e}"),
        Ok(Err(_)) => bail!("Spotify sign-in stopped"),
        Err(_) => bail!("Spotify sign-in wasn't finished in time"),
    }
}

/// A song ready to be played: what each decoder of it is opened from.
#[derive(Clone)]
pub struct Song {
    pub uri: String,
    pub play: Arc<crate::soloist::Play>,
}

pub async fn open(id: &str, data_dir: &Path) -> Result<Song> {
    anyhow::ensure!(is(id), "not a Spotify song");
    crate::soloist::ready(data_dir).await?;
    Ok(Song { uri: id.to_owned(), play: Arc::default() })
}

/// The silence the engine plays while Soloist plays the song, for as long as it does.
pub struct SpotifySource {
    play: Arc<crate::soloist::Play>,
    shared: Arc<crate::stream::Shared>,
    n: u32,
}

impl SpotifySource {
    pub fn new(song: &Song, shared: Arc<crate::stream::Shared>) -> Self {
        song.play.begin();
        Self { play: song.play.clone(), shared, n: 0 }
    }
}

impl Iterator for SpotifySource {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<rodio::Sample> {
        self.n = self.n.wrapping_add(1);
        if self.play.ended() || self.n.is_multiple_of(4096) && self.shared.cancelled() {
            return None;
        }
        Some(0.0)
    }
}

impl rodio::Source for SpotifySource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        rodio::ChannelCount::new(2).unwrap()
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        rodio::SampleRate::new(44_100).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
    /// Soloist does it (`soloist::Wanted::seek`).
    fn try_seek(&mut self, _: Duration) -> std::result::Result<(), rodio::source::SeekError> {
        Ok(())
    }
}

/// The song an `open.spotify.com` link names, as a track of the app's.
pub fn track(id: &str, entity: &serde_json::Value) -> Result<crate::model::Track> {
    use crate::model::{Link, Thumb, Track};
    let title = entity["name"].as_str().or(entity["title"].as_str()).context("no title")?.trim().to_owned();
    let artists = entity["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).map(|name| Link { name: name.trim().to_owned(), id: None }).collect();
    let mut thumbs: Vec<Thumb> = entity["visualIdentity"]["image"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| Some(Thumb { url: i["url"].as_str().filter(|u| u.starts_with("https://"))?.to_owned(), width: i["maxWidth"].as_u64()? as u32, height: i["maxHeight"].as_u64()? as u32 }))
        .collect();
    thumbs.sort_by_key(|t| t.width);
    let duration = entity["duration"].as_u64().map(|ms| ((ms + 500) / 1000) as u32);
    Ok(Track { id: id_of(id), title, artists, duration, thumbs, explicit: entity["isExplicit"] == true, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_spotify_uris_are_spotify_songs() {
        assert!(is("spotify:track:4PTG3Z6ehGkBFwjybzWkR8"));
        for id in ["dQw4w9WgXcQ", "4PTG3Z6ehGkBFwjybzWkR8", "spotify:track:", "spotify:track:../../x", "spotify:album:4PTG3Z6ehGkBFwjybzWkR8"] {
            assert!(!is(id), "{id}");
        }
    }

    #[test]
    fn a_link_page_becomes_a_track() {
        let e = serde_json::json!({
            "name": "Never Gonna Give You Up", "artists": [{"name": "Rick Astley"}], "duration": 213573, "isExplicit": false,
            "visualIdentity": {"image": [{"url": "https://i/300", "maxHeight": 300, "maxWidth": 300}, {"url": "https://i/64", "maxHeight": 64, "maxWidth": 64}]}
        });
        let t = track("4PTG3Z6ehGkBFwjybzWkR8", &e).unwrap();
        assert!(is(&t.id));
        assert_eq!((t.title.as_str(), t.artist_line().as_str(), t.duration), ("Never Gonna Give You Up", "Rick Astley", Some(214)));
        assert_eq!(t.thumbs.iter().map(|t| t.width).collect::<Vec<_>>(), [64, 300]);
    }
}
