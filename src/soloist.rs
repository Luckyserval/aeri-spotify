//! Spotify's own player (Soloist), which plays the songs of Spotify's.
//!
//! It's a program of Spotify's, run beside the app and ended with it, that puts the sound
//! out itself. The audio engine plays silence for such a song, so that the queue, seeking,
//! pausing and the volume go through it as for any other, and says after every step what
//! should be playing (`follow`); a task here has Soloist do that over its local API, and
//! tells where the song really is (`position`) and when it's over.
//!
//! It takes the listener's own Soloist key, which Soloist keeps itself, and has to be
//! picked once in Spotify's list of devices.
//!
//! It's never part of the app's own downloads: it comes from Spotify's server the first
//! time it's needed, and again in the last month of the 90 days each build works for.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

/// Its name in Spotify's list of devices.
pub const DEVICE: &str = "Aeri Soloist";
pub const KEY_PAGE: &str = "https://developer.spotify.com/dashboard/soloist";

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A song is over this long before its end: Soloist would go on to a song of its choosing.
const END: Duration = Duration::from_millis(300);
/// How long Soloist's own account of the song counts for nothing after a command that
/// changed it: it can still be the one from before.
const SETTLE: Duration = Duration::from_millis(600);
/// How long a song may take to start.
const STALL: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Off,
    /// Soloist itself isn't there.
    Missing,
    NeedsKey,
    Starting,
    /// Waiting to be picked in Spotify's list of devices.
    Pairing,
    Ready,
    Failed(String),
}

static STATUS: LazyLock<watch::Sender<Status>> = LazyLock::new(|| watch::Sender::new(Status::Off));
/// The setup is to be shown.
static ASK: AtomicBool = AtomicBool::new(false);
/// The one running is to end, for another key.
static STOP: AtomicBool = AtomicBool::new(false);
static WANTED: LazyLock<watch::Sender<Option<Wanted>>> = LazyLock::new(|| watch::Sender::new(None));
static HEARD: Mutex<Option<Heard>> = Mutex::new(None);
/// Only one is started at a time.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn status() -> Status {
    STATUS.borrow().clone()
}

fn set_status(s: Status) {
    STATUS.send_if_modified(|now| {
        let changed = *now != s;
        if changed {
            log::info!("soloist: {}", match &s {
                Status::Failed(why) => why.as_str(),
                Status::Off => "off",
                Status::Missing => "not installed",
                Status::NeedsKey => "no key yet",
                Status::Starting => "starting",
                Status::Pairing => "waiting to be picked in Spotify",
                Status::Ready => "ready",
            });
            *now = s;
        }
        changed
    });
}

/// Whether the setup is to be shown, once each time it's asked for.
pub fn take_ask() -> bool {
    ASK.swap(false, Relaxed)
}

fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("soloist")
}

fn exe(data_dir: &Path) -> PathBuf {
    dir(data_dir).join(if cfg!(windows) { "soloist.exe" } else { "soloist" })
}

/// Soloist's own folder, with its key and sign-in.
fn state_dir(data_dir: &Path) -> PathBuf {
    dir(data_dir).join("state")
}

/// There once a key has been handed to Soloist.
fn key_mark(data_dir: &Path) -> PathBuf {
    dir(data_dir).join("has-key")
}

fn command(data_dir: &Path) -> Command {
    program(&exe(data_dir))
}

fn program(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window.
        c.creation_flags(0x0800_0000);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}

/// Hands Soloist the listener's key, on its standard input: it never shows in a command line.
pub fn set_key(data_dir: &Path, key: &str) -> Result<()> {
    let key = key.trim();
    ensure!(!key.is_empty() && key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic()), "that isn't a Soloist key");
    std::fs::create_dir_all(state_dir(data_dir))?;
    let mut child = command(data_dir).arg("setup-api-key").arg("--data-dir").arg(state_dir(data_dir)).stdin(Stdio::piped()).spawn().context("Soloist couldn't be started")?;
    let mut input = child.stdin.take().context("Soloist takes no key")?;
    let sent = writeln!(input, "{key}");
    drop(input);
    let since = Instant::now();
    let exit = loop {
        match child.try_wait()? {
            Some(exit) => break exit,
            None if since.elapsed() > Duration::from_secs(15) => {
                let _ = child.kill();
                bail!("Soloist didn't take the key in time");
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    ensure!(exit.success() && sent.is_ok(), "Soloist didn't take the key");
    std::fs::write(key_mark(data_dir), "")?;
    Ok(())
}

/// Ends the one running, if there is one.
pub async fn stop() {
    let _one = STARTING.lock().await;
    let up = |s: &Status| matches!(s, Status::Starting | Status::Pairing | Status::Ready);
    if up(&status()) {
        STOP.store(true, Relaxed);
        let _ = tokio::time::timeout(Duration::from_secs(25), STATUS.subscribe().wait_for(|s| !up(s))).await;
    }
}

/// Starts Soloist unless it's there already, and waits for it to be up: `Ready`, or what's
/// still missing.
pub async fn start(data_dir: &Path) -> Status {
    let _one = STARTING.lock().await;
    let mut seen = STATUS.subscribe();
    if !matches!(status(), Status::Starting | Status::Pairing | Status::Ready) {
        STOP.store(false, Relaxed);
        set_status(Status::Starting);
        if let Err(e) = install(data_dir).await {
            log::warn!("soloist: {e:#}");
        }
        if !exe(data_dir).is_file() {
            set_status(Status::Missing);
        } else if !key_mark(data_dir).exists() {
            set_status(Status::NeedsKey);
        } else {
            let data_dir = data_dir.to_path_buf();
            tokio::spawn(async move {
                let end = run(&data_dir).await;
                *HEARD.lock().unwrap() = None;
                let why = end.map_or_else(|e| format!("{e:#}"), |()| "Soloist stopped".into());
                // What was playing has stopped with it.
                if let Some(w) = WANTED.borrow().as_ref() {
                    w.shared.give_up("Spotify's player stopped");
                    w.play.end();
                }
                set_status(Status::Failed(why));
            });
        }
    }
    // Saved sign-ins take a moment: told apart from having none.
    let up = tokio::time::timeout(Duration::from_secs(25), seen.wait_for(|s| !matches!(s, Status::Starting))).await;
    match up {
        Ok(Ok(s)) => s.clone(),
        _ => status(),
    }
}

/// Soloist ready to play, or an error, with the setup shown if that's what it takes.
pub async fn ready(data_dir: &Path) -> Result<()> {
    match start(data_dir).await {
        Status::Ready => Ok(()),
        Status::Failed(why) => {
            ASK.store(true, Relaxed);
            bail!("{why}")
        }
        _ => {
            ASK.store(true, Relaxed);
            bail!("{}", crate::tr!("spotify-setup-first"))
        }
    }
}

// ---------------------------------------------------------------------------- what's asked

/// One song's play, which its silent decoder and the task share.
#[derive(Default)]
pub struct Play {
    ended: AtomicBool,
}

impl Play {
    /// A decoder over it starts: whatever ended before, this hasn't.
    pub fn begin(&self) {
        self.ended.store(false, Relaxed);
    }
    fn end(&self) {
        self.ended.store(true, Relaxed);
    }
    pub fn ended(&self) -> bool {
        self.ended.load(Relaxed)
    }
}

/// What the audio engine plays of Spotify's.
#[derive(Clone)]
pub struct Wanted {
    pub generation: u64,
    pub uri: String,
    pub play: Arc<Play>,
    pub shared: Arc<crate::stream::Shared>,
    /// The latest seek that's done, and where it (or the start) went.
    pub seek: u64,
    pub from: Duration,
    pub playing: bool,
    /// 0 to 100.
    pub volume: u8,
}

impl Wanted {
    fn same(&self, o: &Self) -> bool {
        (self.generation, self.seek, self.from, self.playing, self.volume) == (o.generation, o.seek, o.from, o.playing, o.volume)
    }
}

/// Has Soloist play `wanted` from now on, or nothing.
pub fn follow(wanted: Option<Wanted>) {
    #[cfg(windows)]
    if let Some(w) = &wanted {
        crate::classic::loopback::set_playing(w.playing, w.volume);
    }
    WANTED.send_if_modified(|now| {
        let same = match (&*now, &wanted) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same(b),
            _ => false,
        };
        if !same {
            *now = wanted;
        }
        !same
    });
}

#[derive(Clone, Copy)]
struct Heard {
    generation: u64,
    seek: u64,
    at: Duration,
    since: Instant,
    moving: bool,
}

impl Heard {
    fn now(&self) -> Duration {
        if self.moving { self.at + self.since.elapsed() } else { self.at }
    }
}

/// Where the song of `generation` is up to, once Soloist plays it from its latest seek.
pub fn position(generation: u64, seek: u64) -> Option<Duration> {
    HEARD.lock().unwrap().filter(|h| h.generation == generation && h.seek == seek).map(|h| h.now())
}

// ---------------------------------------------------------------------------- the process

/// What Spotify calls its player's download for this computer.
fn artifact() -> Option<&'static str> {
    (cfg!(windows) && cfg!(target_arch = "x86_64")).then_some("soloist_release_windows_x86_64.zip")
}

const SERVER: &str = "soloist-builds.spotifycdn.com";
/// More than a download, or the player itself, ever takes.
const MOST: usize = 160 * 1024 * 1024;
const DAY: u64 = 86_400;
/// A build works this long, and a newer one is looked for daily from this age on.
const LIFE: u64 = 90 * DAY;
const RENEW: u64 = 60 * DAY;

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// When a build was made, as its `--version` says it: `soloist 2.1.1.6 build <unix time> …`.
fn built(said: &str) -> Option<u64> {
    let mut words = said.split_whitespace();
    (words.next()? == "soloist").then_some(())?;
    words.find(|w| *w == "build")?;
    words.next()?.parse().ok()
}

fn built_of(exe: &Path) -> Option<u64> {
    let mut child = program(exe).arg("--version").stdout(Stdio::piped()).spawn().ok()?;
    let since = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if since.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut said = String::new();
    child.stdout.take()?.read_to_string(&mut said).ok()?;
    built(&said)
}

/// The player downloaded for the next start, while the one running can't be replaced.
fn next_exe(data_dir: &Path) -> PathBuf {
    dir(data_dir).join(if cfg!(windows) { "next.exe" } else { "next" })
}

/// Soloist there, and a build that still works. Not to be called while it runs.
async fn install(data_dir: &Path) -> Result<()> {
    let (exe, next) = (exe(data_dir), next_exe(data_dir));
    if next.is_file() {
        std::fs::rename(&next, &exe).context("the new Soloist couldn't be put in place")?;
    }
    let made = {
        let exe = exe.clone();
        tokio::task::spawn_blocking(move || exe.is_file().then(|| built_of(&exe)).flatten()).await?
    };
    let now = unix_now();
    match made {
        Some(made) if now < made + LIFE => {
            if now >= made + RENEW {
                renew(data_dir, made);
            }
            Ok(())
        }
        _ => {
            download(data_dir).await?;
            std::fs::rename(&next, &exe).context("Soloist couldn't be put in place")
        }
    }
}

/// Looks for a build newer than the one `made` then, once a day, for the next start.
fn renew(data_dir: &Path, made: u64) {
    let asked = dir(data_dir).join("asked");
    let lately = std::fs::metadata(&asked).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < DAY));
    if lately {
        return;
    }
    let data_dir = data_dir.to_path_buf();
    tokio::spawn(async move {
        match download(&data_dir).await {
            Ok(new) => {
                let _ = std::fs::write(&asked, "");
                if new <= made {
                    let _ = std::fs::remove_file(next_exe(&data_dir));
                }
            }
            Err(e) => log::warn!("soloist: no newer one: {e:#}"),
        }
    });
}

/// Spotify's current build, from Spotify, checked to run here and left as `next_exe`: when
/// it was made.
async fn download(data_dir: &Path) -> Result<u64> {
    let artifact = artifact().context("Spotify has no Soloist for this computer")?;
    log::info!("soloist: downloading {artifact}");
    let mut answer = crate::update::client()?.get(format!("https://{SERVER}/{artifact}")).timeout(Duration::from_secs(300)).send().await?.error_for_status()?;
    ensure!(answer.url().scheme() == "https" && answer.url().host_str() == Some(SERVER), "the download left Spotify's server");
    let mut archive = Vec::new();
    while let Some(chunk) = answer.chunk().await? {
        ensure!(archive.len() + chunk.len() <= MOST, "the download is too large");
        archive.extend_from_slice(&chunk);
    }
    let (folder, next) = (dir(data_dir), next_exe(data_dir));
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&folder)?;
        // Under another name until it's known to run.
        let part = folder.join(if cfg!(windows) { "part.exe" } else { "part" });
        let made = unpack(&archive, &part, &folder).and_then(|()| {
            let made = built_of(&part).context("the Soloist downloaded doesn't run here")?;
            ensure!(unix_now() < made + LIFE, "the Soloist Spotify offers has expired");
            Ok(made)
        });
        match made {
            Ok(made) => {
                std::fs::rename(&part, &next)?;
                log::info!("soloist: downloaded the build of {made}");
                Ok(made)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                Err(e)
            }
        }
    })
    .await?
}

/// The player out of its archive to `exe`, and its licences beside it.
fn unpack(archive: &[u8], exe: &Path, folder: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive))?;
    let mut found = false;
    for i in 0..zip.len().min(64) {
        let mut entry = zip.by_index(i)?;
        let name = entry.name().map(|n| n.rsplit(['/', '\\']).next().unwrap_or_default().to_owned())?;
        let to = match name.as_str() {
            "soloist.exe" => exe.to_path_buf(),
            "THIRD_PARTY_LICENSES.txt" => folder.join(&name),
            _ => continue,
        };
        let mut bytes = Vec::new();
        entry.by_ref().take(MOST as u64 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MOST, "{name} is too large");
        std::fs::write(&to, bytes)?;
        found |= to == exe;
    }
    ensure!(found, "there's no player in the download");
    Ok(())
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        #[cfg(windows)]
        crate::classic::loopback::set_child(0);
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn run(data_dir: &Path) -> Result<()> {
    let state = state_dir(data_dir);
    std::fs::create_dir_all(&state)?;
    let port_file = state.join("ws.port");
    let _ = std::fs::remove_file(&port_file);
    let mut c = command(data_dir);
    c.args(["--device-name", DEVICE, "--ws", "127.0.0.1:0", "--cache-size", "512"]);
    c.arg("--data-dir").arg(&state).arg("--cache-dir").arg(state.join("cache"));
    if let Ok(log) = std::fs::File::create(dir(data_dir).join("soloist.log")) {
        if let Ok(both) = log.try_clone() {
            c.stderr(both);
        }
        c.stdout(log);
    }
    let child = c.spawn().context("Soloist couldn't be started")?;
    #[cfg(windows)]
    crate::sing::client::end_with_app(&child);
    #[cfg(windows)]
    crate::classic::loopback::set_child(child.id());
    let mut child = Running(child);
    let since = Instant::now();
    let port: u16 = loop {
        if let Some(exit) = child.0.try_wait()? {
            // Its own code for a build that's past its 90 days.
            if exit.code() == Some(10) {
                bail!("{}", crate::tr!("spotify-setup-expired"));
            }
            bail!("{}", crate::tr!("spotify-setup-refused"));
        }
        if let Some(port) = std::fs::read_to_string(&port_file).ok().and_then(|p| p.trim().parse().ok()).filter(|p| *p != 0) {
            break port;
        }
        ensure!(since.elapsed() < STALL, "Soloist took too long to start");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}"))).await.context("Soloist didn't answer")??;
    send(&mut socket, json!({"command": "get_auth_state"})).await?;
    let mut wanted = WANTED.subscribe();
    wanted.mark_changed();
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let up = Instant::now();
    let mut logged_in = false;
    let mut now: Option<Song> = None;
    // What Soloist last said it has on.
    let mut last: Option<String> = None;
    let mut n = 0u32;
    loop {
        tokio::select! {
            changed = wanted.changed(), if logged_in => {
                changed?;
                let w = wanted.borrow_and_update().clone();
                for c in step(&mut now, w, last.as_deref(), Instant::now()) {
                    send(&mut socket, c).await?;
                }
            }
            message = socket.next() => {
                let text = match message.context("Soloist hung up")?? {
                    Message::Text(t) => t,
                    Message::Close(_) => bail!("Soloist hung up"),
                    _ => continue,
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                match v["type"].as_str().unwrap_or_default() {
                    "auth_state" => {
                        let on = v["logged_in"] == true;
                        if on && !logged_in {
                            for c in [json!({"command": "set_repeat_track", "enabled": false}), json!({"command": "set_repeat_context", "enabled": false}), json!({"command": "get_state"})] {
                                send(&mut socket, c).await?;
                            }
                            set_status(Status::Ready);
                        } else if !on && (logged_in || up.elapsed() > Duration::from_secs(6)) {
                            set_status(Status::Pairing);
                        }
                        logged_in = on;
                    }
                    "playback_state" => {
                        last = v["item"]["uri"].as_str().map(str::to_owned).or(last);
                        if let Some(song) = &mut now {
                            for c in song.take(&v, Instant::now()) {
                                send(&mut socket, c).await?;
                            }
                        }
                    }
                    "track_changed" | "playback_changed" | "position_sync" | "volume_changed" if logged_in => send(&mut socket, json!({"command": "get_state"})).await?,
                    "error" => log::warn!("soloist: refused a command: {}", v["message"].as_str().unwrap_or("no reason given")),
                    _ => {}
                }
            }
            _ = tick.tick() => {
                n = n.wrapping_add(1);
                if STOP.load(Relaxed) {
                    return Ok(());
                }
                if let Some(exit) = child.0.try_wait()? {
                    if exit.code() == Some(10) {
                        bail!("{}", crate::tr!("spotify-setup-expired"));
                    }
                    bail!("Soloist stopped ({exit})");
                }
                if n.is_multiple_of(10) {
                    // Being picked in Spotify, or signed out there, shows here.
                    if !logged_in || n.is_multiple_of(300) {
                        send(&mut socket, json!({"command": "get_auth_state"})).await?;
                    }
                    if logged_in && now.as_ref().is_some_and(|s| !s.over) {
                        send(&mut socket, json!({"command": "get_state"})).await?;
                    }
                }
                if let Some(song) = &mut now {
                    for c in song.check(Instant::now()) {
                        send(&mut socket, c).await?;
                    }
                }
            }
        }
        *HEARD.lock().unwrap() = now.as_ref().filter(|s| s.on.is_some()).map(|s| Heard { generation: s.wanted.generation, seek: s.wanted.seek, at: s.at, since: s.since, moving: s.moving });
    }
}

async fn send(socket: &mut Socket, mut command: Value) -> Result<()> {
    command["type"] = json!("command");
    socket.send(Message::Text(command.to_string().into())).await?;
    Ok(())
}

// ---------------------------------------------------------------------------- one song

/// The song Soloist was asked to play, and what it said of it.
struct Song {
    wanted: Wanted,
    asked: Instant,
    /// What it had on before.
    before: Option<String>,
    /// What it plays for it, once it does: Spotify may put another edition's id in its place.
    on: Option<String>,
    at: Duration,
    since: Instant,
    moving: bool,
    length: Option<Duration>,
    /// Until when its own account doesn't count (`SETTLE`).
    settling: Instant,
    over: bool,
}

/// What to send Soloist so it plays `wanted`.
fn step(now: &mut Option<Song>, wanted: Option<Wanted>, last: Option<&str>, t: Instant) -> Vec<Value> {
    let Some(w) = wanted else {
        // One that's over was paused then.
        return now.take().filter(|s| !s.over).map(|_| json!({"command": "pause"})).into_iter().collect();
    };
    let Some(song) = now.as_mut().filter(|s| s.wanted.generation == w.generation) else {
        let out = vec![json!({"command": "set_volume", "volume": w.volume}), json!({"command": "play", "uri": w.uri})];
        *now = Some(Song { at: w.from, wanted: w, asked: t, before: last.map(str::to_owned), on: None, since: t, moving: false, length: None, settling: t, over: false });
        return out;
    };
    let old = std::mem::replace(&mut song.wanted, w);
    let w = &song.wanted;
    let mut out = Vec::new();
    if w.volume != old.volume {
        out.push(json!({"command": "set_volume", "volume": w.volume}));
    }
    // Before it plays, it's put right once it does (`take`).
    if song.on.is_none() || song.over {
        return out;
    }
    if w.seek != old.seek {
        out.push(json!({"command": "seek", "position_ms": w.from.as_millis() as u64}));
        (song.at, song.since, song.settling) = (w.from, t, t + SETTLE);
    }
    if w.playing != old.playing {
        out.push(json!({"command": if w.playing { "play" } else { "pause" }}));
        song.at = if song.moving { song.at + t.saturating_duration_since(song.since) } else { song.at };
        (song.since, song.moving, song.settling) = (t, w.playing, t + SETTLE);
    }
    out
}

impl Song {
    /// Takes in Soloist's account of what it has on.
    fn take(&mut self, v: &Value, t: Instant) -> Vec<Value> {
        let status = v["status"].as_str().unwrap_or_default();
        let Some(uri) = v["item"]["uri"].as_str().filter(|_| !self.over) else { return Vec::new() };
        let p = &v["position"];
        let speed = p["speed"].as_f64().unwrap_or(0.0).clamp(0.0, 4.0);
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let late = p["timestamp_ms"].as_u64().filter(|at| *at > 0).map_or(0, |at| unix.saturating_sub(at));
        let at = Duration::from_millis(p["position_ms"].as_u64().unwrap_or(0) + (late as f64 * speed) as u64);
        let moving = status == "playing" && speed > 0.0;
        let length = v["item"]["decorations"]["playback"]["duration_ms"].as_u64().filter(|ms| *ms > 0).map(Duration::from_millis);
        if self.on.is_none() {
            // The song before can still be the answer: this one starts at its start.
            let waited = t.saturating_duration_since(self.asked);
            let another = self.before.as_deref() != Some(uri);
            let fresh = if uri == self.wanted.uri { another || at <= waited + Duration::from_millis(500) } else { another || waited > Duration::from_secs(4) };
            if status != "playing" || !fresh {
                return Vec::new();
            }
            (self.on, self.length) = (Some(uri.to_owned()), length);
            (self.at, self.since, self.moving) = (at, t, moving);
            let mut out = vec![json!({"command": "set_volume", "volume": self.wanted.volume})];
            if !self.wanted.from.is_zero() || self.wanted.seek_after(waited, at) {
                out.push(json!({"command": "seek", "position_ms": self.wanted.from.as_millis() as u64}));
                (self.at, self.settling) = (self.wanted.from, t + SETTLE);
            }
            if !self.wanted.playing {
                out.push(json!({"command": "pause"}));
                (self.moving, self.settling) = (false, t + SETTLE);
            }
            return out;
        }
        if self.on.as_deref() != Some(uri) {
            // On to a song of its own choosing.
            return self.finish();
        }
        if t < self.settling {
            return Vec::new();
        }
        self.length = length.or(self.length);
        (self.at, self.since, self.moving) = (at, t, moving);
        // A stream it opens can start at a volume of its own.
        match v["volume"].as_u64() {
            Some(is) if is.abs_diff(self.wanted.volume.into()) > 1 => {
                self.settling = t + SETTLE;
                vec![json!({"command": "set_volume", "volume": self.wanted.volume})]
            }
            _ => Vec::new(),
        }
    }

    /// Ends it at its end, or if it never starts.
    fn check(&mut self, t: Instant) -> Vec<Value> {
        if self.over {
            return Vec::new();
        }
        if self.on.is_none() {
            if self.wanted.playing && t.saturating_duration_since(self.asked) > STALL {
                self.wanted.shared.give_up("Spotify can't play this song");
                return self.finish();
            }
            return Vec::new();
        }
        let at = if self.moving { self.at + t.saturating_duration_since(self.since) } else { self.at };
        if self.moving && self.wanted.playing && self.length.is_some_and(|l| at + END >= l) { self.finish() } else { Vec::new() }
    }

    fn finish(&mut self) -> Vec<Value> {
        self.at = self.length.unwrap_or(self.at);
        (self.over, self.moving) = (true, false);
        self.wanted.play.end();
        vec![json!({"command": "pause"})]
    }
}

impl Wanted {
    /// Whether it was sought back to its start before it played, and is past that.
    fn seek_after(&self, waited: Duration, at: Duration) -> bool {
        self.from.is_zero() && at > waited + Duration::from_secs(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "spotify:track:4PTG3Z6ehGkBFwjybzWkR8";
    const B: &str = "spotify:track:0pDm4yIa48J2C8pEP7XWJO";

    fn wanted(generation: u64, uri: &str) -> Wanted {
        Wanted { generation, uri: uri.into(), play: Arc::default(), shared: crate::stream::Shared::new(1, 0, None, false, false), seek: 0, from: Duration::ZERO, playing: true, volume: 50 }
    }

    fn state(uri: &str, ms: u64) -> Value {
        json!({"type": "playback_state", "status": "playing", "volume": 50, "position": {"position_ms": ms, "speed": 1.0}, "item": {"uri": uri, "decorations": {"playback": {"duration_ms": 200_000}}}})
    }

    fn names(commands: &[Value]) -> Vec<&str> {
        commands.iter().map(|c| c["command"].as_str().unwrap()).collect()
    }

    #[test]
    fn a_song_plays_pauses_seeks_and_ends() {
        let t = Instant::now();
        let mut now = None;
        let mut w = wanted(1, A);
        assert_eq!(names(&step(&mut now, Some(w.clone()), Some(B), t)), ["set_volume", "play"]);
        // The song before, still.
        assert!(now.as_mut().unwrap().take(&state(B, 90_000), t).is_empty());
        assert!(now.as_ref().unwrap().on.is_none());
        assert_eq!(names(&now.as_mut().unwrap().take(&state(A, 100), t)), ["set_volume"]);
        w.playing = false;
        assert_eq!(names(&step(&mut now, Some(w.clone()), Some(A), t)), ["pause"]);
        w.playing = true;
        (w.seek, w.from) = (1, Duration::from_secs(199));
        assert_eq!(names(&step(&mut now, Some(w.clone()), Some(A), t)), ["seek", "play"]);
        // From before the seek: it doesn't count.
        now.as_mut().unwrap().take(&state(A, 100), t);
        assert_eq!(now.as_ref().unwrap().at, Duration::from_secs(199));
        assert!(now.as_mut().unwrap().check(t).is_empty());
        assert_eq!(names(&now.as_mut().unwrap().check(t + Duration::from_millis(800))), ["pause"]);
        assert!(w.play.ended());
        // Stopping after that has nothing more to pause.
        assert!(step(&mut now, None, Some(A), t).is_empty());
    }

    #[test]
    fn a_song_of_soloists_own_choosing_ends_it() {
        let t = Instant::now();
        let mut now = None;
        let w = wanted(1, A);
        step(&mut now, Some(w.clone()), None, t);
        now.as_mut().unwrap().take(&state(A, 0), t);
        assert_eq!(names(&now.as_mut().unwrap().take(&state(B, 0), t)), ["pause"]);
        assert!(w.play.ended());
    }

    #[test]
    fn the_same_song_again_waits_for_its_start() {
        let t = Instant::now();
        let mut now = None;
        step(&mut now, Some(wanted(2, A)), Some(A), t);
        let song = now.as_mut().unwrap();
        assert!(song.take(&state(A, 199_800), t).is_empty() && song.on.is_none());
        song.take(&state(A, 50), t);
        assert_eq!(song.on.as_deref(), Some(A));
    }

    #[test]
    fn put_on_paused_and_partway_through() {
        let t = Instant::now();
        let mut now = None;
        let w = Wanted { from: Duration::from_secs(60), playing: false, ..wanted(1, A) };
        step(&mut now, Some(w), None, t);
        assert_eq!(names(&now.as_mut().unwrap().take(&state(A, 0), t)), ["set_volume", "seek", "pause"]);
        assert_eq!(now.unwrap().at, Duration::from_secs(60));
    }

    /// With Soloist itself, in `SOLOIST_TEST_DIR`'s `soloist` folder: not signed in, it waits
    /// to be picked, and makes way for another key.
    #[tokio::test]
    #[ignore = "runs Spotify's player"]
    async fn live_it_starts_and_waits_to_be_picked() {
        let dir = PathBuf::from(std::env::var_os("SOLOIST_TEST_DIR").expect("SOLOIST_TEST_DIR"));
        assert_eq!(start(&dir).await, Status::NeedsKey);
        for key in ["made-up-key", "another-made-up-key"] {
            stop().await;
            let d = dir.clone();
            tokio::task::spawn_blocking(move || set_key(&d, key)).await.unwrap().unwrap();
            assert_eq!(start(&dir).await, Status::Pairing);
        }
        assert!(ready(&dir).await.is_err() && take_ask());
        stop().await;
        assert!(matches!(status(), Status::Failed(_)));
    }

    #[test]
    fn a_builds_date_is_read_from_its_version() {
        assert_eq!(built("soloist 2.1.1.6 build 1797984082 (20261223) (gf827bc67b2) (windows/x86_64)"), Some(1_797_984_082));
        assert_eq!(built("something else build 12"), None);
        assert_eq!(built("soloist 2.1.1.6"), None);
    }

    #[test]
    fn only_the_player_and_its_licences_leave_the_archive() {
        let dir = std::env::temp_dir().join(format!("ytm-soloist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pack = |names: &[&str]| {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for n in names {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(b"x").unwrap();
            }
            z.finish().unwrap().into_inner()
        };
        let exe = dir.join("part.exe");
        unpack(&pack(&["a/soloist.exe", "a/THIRD_PARTY_LICENSES.txt", "../other.dll"]), &exe, &dir).unwrap();
        assert!(exe.is_file() && dir.join("THIRD_PARTY_LICENSES.txt").is_file() && !dir.join("other.dll").exists());
        assert!(unpack(&pack(&["a/readme.txt"]), &exe, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// From Spotify's server into an empty folder.
    #[tokio::test]
    #[ignore = "downloads Spotify's player"]
    async fn live_it_is_downloaded_and_replaced() {
        let dir = std::env::temp_dir().join(format!("ytm-soloist-live-{}", std::process::id()));
        install(&dir).await.unwrap();
        let made = built_of(&exe(&dir)).unwrap();
        assert!(unix_now() < made + LIFE && !next_exe(&dir).exists());
        // As old as it gets: the same build isn't kept as a newer one, a newer one is.
        assert_eq!(download(&dir).await.unwrap(), made);
        install(&dir).await.unwrap();
        assert!(exe(&dir).is_file() && !next_exe(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_that_never_starts_is_given_up() {
        let t = Instant::now();
        let mut now = None;
        let w = wanted(1, A);
        step(&mut now, Some(w.clone()), None, t);
        assert!(now.as_mut().unwrap().check(t + Duration::from_secs(5)).is_empty());
        now.as_mut().unwrap().check(t + STALL * 2);
        assert!(w.play.ended() && w.shared.error().is_some());
    }
}
