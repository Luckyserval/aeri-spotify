//! Choosing who walks about Aeri's window (`roam`) and in the mini player's Walk theme: the
//! ponies of Desktop Ponies, each fetched from its repository when it's first shown and kept,
//! and the listener's own GIFs. One of those that's taken out is only set aside.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui::{self, Align, Align2, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};

use super::classic::Theme;
use super::classic::walkers::{self, Look, Walker};
use super::{App, notes, widgets};
use crate::theme;

/// Each pony's folder in the repository and the GIF of its walk to the right.
const LIST: &str = include_str!("ponies.tsv");
/// The files as they were when the list was made.
const FILES: &str = "https://raw.githubusercontent.com/RoosterDragon/Desktop-Ponies/3dbfd54cdcabdebabc61df995c9f84b60d1735c4/Content/Ponies/";
const PROJECT: &str = "https://github.com/RoosterDragon/Desktop-Ponies";
/// Where the ones taken out wait, inside the walkers' folder.
const ASIDE: &str = "quitadas";
/// Where those fetched are kept, in the data folder.
const KEPT: &str = "ponies";
/// How many are fetched at once.
const AT_ONCE: usize = 6;
const ROW: f32 = 56.0;

/// Where they walk.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) enum Place {
    #[default]
    Screen,
    Mini,
}

impl Place {
    const ALL: [Self; 2] = [Self::Screen, Self::Mini];

    /// The folder with the GIFs of those walking there.
    pub(super) fn folder(self, data: &Path) -> PathBuf {
        let folder = data.join(walkers::FOLDER);
        match self {
            Self::Screen => folder.join("pantalla"),
            Self::Mini => folder,
        }
    }

    fn most(self) -> usize {
        match self {
            Self::Screen => super::roam::MOST,
            Self::Mini => walkers::MOST,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Screen => crate::tr!("ponies-screen"),
            Self::Mini => crate::tr!("ponies-mini"),
        }
    }
}

/// How they walk.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Options {
    pub screen: Look,
    pub mini: Look,
    /// Those about the window are out.
    pub shown: bool,
    /// Only along the window's bottom, over the player bar.
    pub along_the_bottom: bool,
    pub over_now_playing: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { screen: Look::default(), mini: Look::default(), shown: true, along_the_bottom: false, over_now_playing: true }
    }
}

const SIZE: (f32, f32, f32) = (0.5, 3.0, 0.1);
const MINI_SIZE: (f32, f32, f32) = (0.5, 2.0, 0.1);
const SPEED: (f32, f32, f32) = (0.2, 4.0, 0.1);
const OPACITY: (f32, f32, f32) = (0.1, 1.0, 0.05);

impl Options {
    pub(super) fn load(saved: Option<String>) -> Self {
        let mut options: Self = saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        for (look, size) in [(&mut options.screen, SIZE), (&mut options.mini, MINI_SIZE)] {
            for (v, (lo, hi, _)) in [(&mut look.size, size), (&mut look.speed, SPEED), (&mut look.opacity, OPACITY)] {
                *v = v.clamp(lo, hi);
            }
        }
        options
    }

    pub(super) fn saved(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Every folder one may be in, those where it walks first.
fn folders(data: &Path) -> [PathBuf; 4] {
    [Place::Screen.folder(data), Place::Mini.folder(data), data.join(walkers::FOLDER).join(ASIDE), data.join(KEPT)]
}

struct Row {
    name: String,
    /// Its name in the walkers' folders.
    file: String,
    /// Where it's fetched from; none for the listener's own.
    gif: Option<&'static str>,
}

enum Shot {
    Coming,
    Failed,
    Here { walker: Box<Walker>, gif: Vec<u8> },
}

type Arrived = (String, Result<(Box<Walker>, Vec<u8>), String>);

struct Fetcher {
    ask: tokio::sync::mpsc::UnboundedSender<(String, Source)>,
    arrived: mpsc::Receiver<Arrived>,
}

enum Source {
    /// Fetched, and kept as this file.
    Net(reqwest::Url, PathBuf),
    File(PathBuf),
}

#[derive(Default)]
pub(super) struct Ponies {
    open: bool,
    place: Place,
    /// The options show, rather than a place's ponies.
    options: bool,
    filter: String,
    rows: Vec<Row>,
    /// The files in each place's folder, in lower case.
    walking: [HashSet<String>; 2],
    shots: HashMap<String, Shot>,
    /// To be put to walk as soon as they arrive.
    wanted: HashSet<(String, Place)>,
    fetcher: Option<Fetcher>,
}

fn catalogue() -> impl Iterator<Item = (&'static str, &'static str)> {
    LIST.lines().filter_map(|l| l.split_once('\t'))
}

fn address(folder: &str, gif: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse(FILES).ok()?;
    url.path_segments_mut().ok()?.pop_if_empty().extend([folder, gif]);
    Some(url)
}

pub(super) fn gifs(folder: &Path) -> Vec<String> {
    let Ok(files) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut names: Vec<_> = files.flatten().filter_map(|f| f.file_name().into_string().ok()).filter(|n| n.to_lowercase().ends_with(".gif")).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// Everyone there is to choose from: who's walking, the listener's others, and the rest.
fn rows(data: &Path) -> Vec<Row> {
    let known: HashMap<String, (&str, &str)> = catalogue().map(|(name, gif)| (format!("{name}.gif").to_lowercase(), (name, gif))).collect();
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    let [screen, mini, aside, _] = folders(data);
    for (aside, file) in [(false, screen), (false, mini), (true, aside)].into_iter().flat_map(|(aside, folder)| gifs(&folder).into_iter().map(move |f| (aside, f))) {
        let key = file.to_lowercase();
        match known.get(&key) {
            // Set aside, it's one of the list again.
            Some(_) if aside => {}
            _ if !seen.insert(key.clone()) => {}
            Some((name, gif)) => rows.push(Row { name: (*name).to_owned(), file, gif: Some(gif) }),
            None => rows.push(Row { name: file[..file.len() - 4].to_owned(), file, gif: None }),
        }
    }
    rows.extend(catalogue().filter(|(name, _)| !seen.contains(&format!("{name}.gif").to_lowercase())).map(|(name, gif)| Row { name: name.to_owned(), file: format!("{name}.gif"), gif: Some(gif) }));
    rows
}

/// Put `file` in `folder`, whole or not at all.
fn put_in(folder: &Path, file: &str, gif: &[u8]) -> std::io::Result<()> {
    let to = folder.join(file);
    if to.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(folder)?;
    let part = folder.join(format!("{file}.part"));
    std::fs::write(&part, gif)?;
    std::fs::rename(part, to)
}

/// Take `file` out of `place`. The only copy of one of the listener's own is set aside.
fn take_out(data: &Path, place: Place, file: &str) -> std::io::Result<()> {
    let from = place.folder(data).join(file);
    let gif = std::fs::read(&from)?;
    if folders(data).iter().map(|f| f.join(file)).any(|p| p != from && std::fs::read(p).is_ok_and(|other| other == gif)) {
        return std::fs::remove_file(from);
    }
    let aside = data.join(walkers::FOLDER).join(ASIDE);
    std::fs::create_dir_all(&aside)?;
    // Another already there under that name isn't written over.
    let (stem, end) = file.split_at(file.len().saturating_sub(4));
    let to = (1..).map(|n| aside.join(if n == 1 { file.to_owned() } else { format!("{stem} ({n}){end}") })).find(|p| !p.exists());
    std::fs::rename(from, to.unwrap_or_else(|| aside.join(file)))
}

fn fetcher(ctx: egui::Context) -> Option<Fetcher> {
    let (ask, mut asked) = tokio::sync::mpsc::unbounded_channel::<(String, Source)>();
    let (tell, arrived) = mpsc::channel();
    let run = move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(e) => return log::warn!("ponies: {e}"),
        };
        runtime.block_on(async move {
            let http = crate::proxy::http_alone();
            // Until the window is closed, which lets go of `ask`.
            while let Some((file, source)) = asked.recv().await {
                let (http, tell, ctx) = (http.clone(), tell.clone(), ctx.clone());
                tokio::spawn(async move {
                    let got = fetch(&http, source).await.map_err(|e| format!("{e:#}"));
                    let _ = tell.send((file, got));
                    ctx.request_repaint();
                });
            }
        });
    };
    match std::thread::Builder::new().name("ponies".into()).spawn(run) {
        Ok(_) => Some(Fetcher { ask, arrived }),
        Err(e) => {
            log::warn!("ponies: {e}");
            None
        }
    }
}

async fn fetch(http: &reqwest::Client, source: Source) -> anyhow::Result<(Box<Walker>, Vec<u8>)> {
    let gif = match source {
        Source::File(path) => walkers::bytes(&path)?,
        Source::Net(url, keep) => {
            let answer = http.get(url).timeout(Duration::from_secs(30)).send().await?.error_for_status()?;
            let gif = answer.bytes().await?.to_vec();
            let walker = walkers::read(&gif)?;
            if let (Some(folder), Some(file)) = (keep.parent(), keep.file_name().and_then(|f| f.to_str()))
                && let Err(e) = put_in(folder, file, &gif)
            {
                log::warn!("ponies: keeping {file}: {e}");
            }
            return Ok((Box::new(walker), gif));
        }
    };
    Ok((Box::new(walkers::read(&gif)?), gif))
}

impl Ponies {
    fn start(data: &Path, ctx: &egui::Context) -> Self {
        let walking = Place::ALL.map(|p| gifs(&p.folder(data)).iter().map(|f| f.to_lowercase()).collect());
        Self { open: true, rows: rows(data), walking, fetcher: fetcher(ctx.clone()), ..Default::default() }
    }

    fn ask(&mut self, data: &Path, row: usize) {
        let Row { name, file, gif } = &self.rows[row];
        let local = folders(data).into_iter().map(|f| f.join(file)).find(|p| p.exists());
        let source = local.map(Source::File).or_else(|| address(name, gif.as_ref()?).map(|url| Source::Net(url, data.join(KEPT).join(file))));
        let sent = source.zip(self.fetcher.as_ref()).is_some_and(|(source, f)| f.ask.send((file.clone(), source)).is_ok());
        self.shots.insert(file.clone(), if sent { Shot::Coming } else { Shot::Failed });
    }

    fn coming(&self) -> usize {
        self.shots.values().filter(|s| matches!(s, Shot::Coming)).count()
    }

    /// Take in what has arrived; whether one that was wanted couldn't be had.
    fn receive(&mut self) -> bool {
        let mut failed = false;
        while let Some((file, got)) = self.fetcher.as_ref().and_then(|f| f.arrived.try_recv().ok()) {
            let shot = match got {
                Ok((walker, gif)) => Shot::Here { walker, gif },
                Err(e) => {
                    log::warn!("ponies: {file}: {e}");
                    let wanted = self.wanted.len();
                    self.wanted.retain(|(f, _)| *f != file);
                    failed |= self.wanted.len() < wanted;
                    Shot::Failed
                }
            };
            self.shots.insert(file, shot);
        }
        failed
    }
}

/// What was clicked.
#[derive(Default)]
struct Asked {
    toggle: Option<usize>,
    none: bool,
    walk: bool,
    close: bool,
}

impl App {
    pub(super) fn open_ponies(&mut self, ctx: &egui::Context) {
        self.ponies = Ponies::start(self.backend.data_dir(), ctx);
    }

    /// The window to choose them in, while it's open.
    pub(super) fn ponies_window(&mut self, ctx: &egui::Context) {
        if !self.ponies.open {
            return;
        }
        let data = self.backend.data_dir().to_owned();
        let mut ponies = std::mem::take(&mut self.ponies);
        let mut failed = ponies.receive();
        let mut changed = [false; 2];
        let ready: Vec<_> = ponies.wanted.iter().filter(|(f, _)| matches!(ponies.shots.get(f), Some(Shot::Here { .. }))).cloned().collect();
        for (file, place) in ready {
            ponies.wanted.remove(&(file.clone(), place));
            let Some(Shot::Here { gif, .. }) = ponies.shots.get(&file) else { continue };
            match put_in(&place.folder(&data), &file, gif) {
                Ok(()) => changed[place as usize] |= ponies.walking[place as usize].insert(file.to_lowercase()),
                Err(e) => {
                    log::warn!("ponies: {file}: {e}");
                    failed = true;
                }
            }
        }
        let walks = self.classic.settings.on && self.classic.settings.theme == Theme::Walk;
        let id = egui::Id::unique("ponies");
        widgets::modal_extras(ctx, id);
        let modal = egui::Modal::new(id).frame(notes::surface()).backdrop_color(theme::shade(0.55)).show(ctx, |ui| {
            ui.set_width(520.0_f32.min(ctx.content_rect().width() - 48.0));
            egui::Frame::new().inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 22 }).show(ui, |ui| window(ui, &mut ponies, &mut self.pony_options, &data, walks)).inner
        });
        let dismissed = super::dialogs::dismissed(&modal);
        let asked = modal.inner;
        if asked.walk {
            self.classic.settings.on = true;
            self.classic.settings.theme = Theme::Walk;
        }
        let place = ponies.place;
        let at = place as usize;
        let mut out = Vec::new();
        if asked.none {
            ponies.wanted.retain(|(_, p)| *p != place);
            out = gifs(&place.folder(&data));
        }
        if let Some(row) = asked.toggle {
            let file = ponies.rows[row].file.clone();
            let wanted = (file.clone(), place);
            if ponies.walking[at].contains(&file.to_lowercase()) {
                out.push(file);
            } else if !ponies.wanted.remove(&wanted) {
                if ponies.walking[at].len() + ponies.wanted.iter().filter(|(_, p)| *p == place).count() >= place.most() {
                    self.toast(crate::tr!("ponies-full", count = place.most()));
                } else {
                    if !matches!(ponies.shots.get(&file), Some(Shot::Coming | Shot::Here { .. })) {
                        ponies.ask(&data, row);
                    }
                    ponies.wanted.insert(wanted);
                    ctx.request_repaint();
                }
            }
        }
        for file in out {
            match take_out(&data, place, &file) {
                Ok(()) => changed[at] |= ponies.walking[at].remove(&file.to_lowercase()),
                Err(e) => {
                    log::warn!("ponies: {file}: {e}");
                    failed = true;
                }
            }
        }
        if changed[Place::Screen as usize] {
            self.roam.reload();
        }
        if changed[Place::Mini as usize] {
            self.classic.walkers.reload();
        }
        if failed {
            self.toast(crate::tr!("ponies-failed"));
        }
        self.ponies = if asked.close || dismissed { Ponies::default() } else { ponies };
    }
}

fn window(ui: &mut Ui, ponies: &mut Ponies, options: &mut Options, data: &Path, walks: bool) -> Asked {
    let mut asked = Asked::default();
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ui.label(egui::RichText::new(crate::tr!("ponies-title")).font(theme::bold(22.0)).color(theme::text()));
    ui.add_space(8.0);
    widgets::note(ui, crate::tr!("ponies-desc"), theme::regular(14.0), theme::text_dim());
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for place in Place::ALL {
            let label = format!("{} · {}", place.label(), ponies.walking[place as usize].len());
            if widgets::chip(ui, &label, !ponies.options && ponies.place == place).clicked() {
                ponies.place = place;
                ponies.options = false;
            }
        }
        ponies.options |= widgets::chip(ui, crate::tr!("ponies-options"), ponies.options).clicked();
    });
    let height = (ui.ctx().content_rect().height() - 440.0).clamp(ROW * 2.0, ROW * 7.0);
    if ponies.options {
        ui.add_space(14.0);
        egui::ScrollArea::vertical().id_salt("pony-options").max_height(height + 80.0).auto_shrink([false, true]).show(ui, |ui| choose(ui, options));
        ui.add_space(20.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            asked.close = widgets::pill(ui, crate::tr!("ponies-done"), None, false).clicked();
            if *options != Options::default() && widgets::pill(ui, crate::tr!("ponies-reset"), None, false).clicked() {
                *options = Options::default();
            }
        });
        return asked;
    }
    let walking = ponies.walking[ponies.place as usize].len();
    if ponies.place == Place::Mini && !walks && walking > 0 {
        ui.add_space(12.0);
        asked.walk = widgets::pill(ui, crate::tr!("ponies-use-walk"), None, true).clicked();
    }
    ui.add_space(14.0);
    let count = crate::tr!("ponies-count", count = walking, most = ponies.place.most());
    super::dialogs::text_field(ui, &count, &mut ponies.filter, false, crate::tr!("ponies-search"));
    ui.add_space(10.0);
    let filter = ponies.filter.trim().to_lowercase();
    let shown: Vec<usize> = (0..ponies.rows.len()).filter(|i| ponies.rows[*i].name.to_lowercase().contains(&filter)).collect();
    if shown.is_empty() {
        ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
            ui.add_space(14.0);
            widgets::note(ui, crate::tr!("ponies-none"), theme::regular(14.0), theme::text_dim());
        });
    } else {
        egui::ScrollArea::vertical().id_salt("ponies").max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show_rows(ui, ROW, shown.len(), |ui, range| {
            for i in &shown[range] {
                if !ponies.shots.contains_key(&ponies.rows[*i].file) && ponies.coming() < AT_ONCE {
                    ponies.ask(data, *i);
                }
                if row(ui, ponies, *i) {
                    asked.toggle = Some(*i);
                }
            }
        });
    }
    ui.add_space(12.0);
    let credit = ui.add(egui::Label::new(egui::RichText::new(crate::tr!("ponies-credit")).font(theme::regular(12.0)).color(theme::text_faint())).sense(Sense::click()));
    if credit.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(PROJECT).clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(PROJECT));
    }
    ui.add_space(12.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        asked.close = widgets::pill(ui, crate::tr!("ponies-done"), None, false).clicked();
        asked.none = walking > 1 && widgets::pill(ui, crate::tr!("ponies-remove-all"), None, false).clicked();
    });
    asked
}

fn choose(ui: &mut Ui, options: &mut Options) {
    let line = |ui: &mut Ui, label: &str, put: &mut dyn FnMut(&mut Ui)| {
        ui.allocate_ui_with_layout(vec2(ui.available_width() - 14.0, 36.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_height(36.0);
            ui.label(egui::RichText::new(label).font(theme::regular(14.0)).color(theme::text()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| put(ui));
        });
    };
    let heading = |ui: &mut Ui, text: &str| {
        ui.label(egui::RichText::new(text).font(theme::semibold(13.0)).color(theme::text_dim()));
        ui.add_space(4.0);
    };
    let looks = |ui: &mut Ui, look: &mut Look, size: (f32, f32, f32)| {
        for (v, range, name) in [
            (&mut look.size, size, crate::tr!("ponies-size")),
            (&mut look.speed, SPEED, crate::tr!("ponies-speed")),
            (&mut look.opacity, OPACITY, crate::tr!("ponies-opacity")),
        ] {
            line(ui, name, &mut |ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(52.0, 26.0), Sense::hover());
                ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, format!("{} %", (*v * 100.0).round()), theme::semibold(13.0), theme::text());
                let width = (ui.available_width() - 8.0).clamp(60.0, 220.0);
                super::pages::slider_track_home(ui, v, range, None, Some(1.0), width, name);
            });
        }
    };
    heading(ui, Place::Screen.label());
    for (on, name) in [
        (&mut options.shown, crate::tr!("ponies-shown")),
        (&mut options.along_the_bottom, crate::tr!("ponies-bottom")),
        (&mut options.over_now_playing, crate::tr!("ponies-over-now-playing")),
    ] {
        line(ui, name, &mut |ui| drop(super::pages::toggle(ui, on, name)));
    }
    looks(ui, &mut options.screen, SIZE);
    ui.add_space(14.0);
    heading(ui, Place::Mini.label());
    looks(ui, &mut options.mini, MINI_SIZE);
}

/// One of them, walking on the spot; whether its button was clicked.
fn row(ui: &mut Ui, ponies: &mut Ponies, i: usize) -> bool {
    let Row { name, file, gif } = &ponies.rows[i];
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width() - 14.0, ROW), Sense::hover());
    let art = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), vec2(48.0, 48.0));
    match ponies.shots.get_mut(file) {
        Some(Shot::Here { walker, .. }) => walker.stand(ui, art, file),
        Some(Shot::Failed) => widgets::icon_at(ui, art.center(), theme::icon::X, 16.0, theme::text_faint()),
        _ => drop(ui.painter().circle_filled(art.center(), 3.0, theme::text_faint())),
    }
    let walking = ponies.walking[ponies.place as usize].contains(&file.to_lowercase());
    let label = if ponies.wanted.iter().any(|(f, p)| f == file && *p == ponies.place) {
        crate::tr!("ponies-coming")
    } else if walking {
        crate::tr!("ponies-remove")
    } else {
        crate::tr!("ponies-add")
    };
    let mut right = ui.new_child(UiBuilder::new().id_salt(("pony", file)).max_rect(rect).layout(Layout::right_to_left(Align::Center)));
    let button = widgets::pill(&mut right, label, None, !walking);
    let x = art.right() + 14.0;
    let room = button.rect.left() - 12.0 - x;
    if gif.is_none() {
        widgets::text_at(ui, pos2(x, rect.center().y - 18.0), name, theme::semibold(14.0), theme::text(), room);
        ui.painter().text(pos2(x, rect.center().y + 10.0), Align2::LEFT_CENTER, crate::tr!("ponies-yours"), theme::regular(12.0), theme::text_faint());
    } else {
        widgets::text_at(ui, pos2(x, rect.center().y - 9.0), name, theme::semibold(14.0), theme::text(), room);
    }
    button.on_hover_text(name).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pony_has_a_file_of_its_own_and_an_address() {
        let all: Vec<_> = catalogue().collect();
        assert!(all.len() > 300);
        let names: HashSet<_> = all.iter().map(|(name, _)| name.to_lowercase()).collect();
        assert_eq!(names.len(), all.len());
        for (name, gif) in all {
            assert!(gif.to_lowercase().ends_with(".gif"), "{gif}");
            assert!(!name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']), "{name}");
            let url = address(name, gif).unwrap();
            assert!(url.as_str().starts_with(FILES) && url.fragment().is_none() && url.query().is_none(), "{url}");
        }
        assert!(address("Changeling (Lv2) #1", "a b.gif").unwrap().as_str().ends_with("/Changeling%20(Lv2)%20%231/a%20b.gif"));
    }

    #[test]
    fn options_come_back_as_they_were_and_within_reach() {
        let options = Options { along_the_bottom: true, mini: Look { size: 1.5, ..Look::default() }, ..Options::default() };
        assert_eq!(Options::load(Some(options.saved())), options);
        assert_eq!(Options::load(None), Options::default());
        let far = Options::load(Some(r#"{"screen":{"size":99.0,"opacity":0.0}}"#.into()));
        assert_eq!((far.screen.size, far.screen.speed, far.screen.opacity, far.shown), (3.0, 1.0, 0.1, true));
    }

    #[test]
    fn one_taken_out_is_set_aside_unless_there_is_another_copy() {
        let data = std::env::temp_dir().join(format!("aeri-ponies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let [screen, mini, aside, kept] = folders(&data);
        put_in(&kept, "Applejack.gif", b"net").unwrap();
        put_in(&screen, "Applejack.gif", b"net").unwrap();
        put_in(&mini, "mine.gif", b"mine").unwrap();
        put_in(&screen, "mine.gif", b"mine").unwrap();
        let first: Vec<_> = rows(&data).into_iter().take(3).map(|r| (r.name, r.gif.is_some())).collect();
        assert_eq!(first, [("Applejack".into(), true), ("mine".into(), false), ("A.K. Yearling".into(), true)]);

        // Still in the mini player: nothing to set aside.
        take_out(&data, Place::Screen, "mine.gif").unwrap();
        assert!(gifs(&aside).is_empty());
        take_out(&data, Place::Mini, "mine.gif").unwrap();
        assert_eq!(std::fs::read(aside.join("mine.gif")).unwrap(), b"mine");
        assert!(rows(&data).iter().any(|r| r.name == "mine" && r.gif.is_none()));
        // Another of the same name doesn't replace it.
        put_in(&mini, "mine.gif", b"another").unwrap();
        take_out(&data, Place::Mini, "mine.gif").unwrap();
        assert_eq!(gifs(&aside), ["mine (2).gif", "mine.gif"]);
        assert_eq!(std::fs::read(aside.join("mine.gif")).unwrap(), b"mine");

        // One of the list is kept already, and is in it once.
        take_out(&data, Place::Screen, "Applejack.gif").unwrap();
        assert!(gifs(&screen).is_empty() && !aside.join("Applejack.gif").exists());
        assert_eq!(rows(&data).iter().filter(|r| r.name == "Applejack").count(), 1);
        std::fs::remove_dir_all(&data).unwrap();
    }
}
