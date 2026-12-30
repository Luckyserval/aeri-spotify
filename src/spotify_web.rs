//! Spotify's home, library, playlists and search, for the YouTube | Spotify
//! switch beside the logo.
//!
//! They're read the way Spotify's own web player reads them, over the connection that also
//! plays its songs (`spotify`), so there's one sign-in for both. The answers become the
//! same pages and cards YouTube Music's do, and everything of Spotify's is told apart by
//! its id (`spotify:album:…`). What the switch is on only decides whose home, library and
//! search are shown: a Spotify playlist stays one whichever is on.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::Method;
use serde_json::{Value, json};

use crate::backend::{ArtistPage, ArtistReleaseLoad, ArtistReleasePage, ArtistReleaseShelf, ArtistReleaseSource, Collection, Explore, Library, SearchResults};
use crate::model::{Card, Chip, Link, Shelf, ShelfKind, Target, Thumb, Track};
use crate::ytm::{self, HomePage, Mood, MoodGroup, MoodPage, Scope, Suggestion};

const PATHFINDER: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
/// Liked Songs' id here, the one Liked Music has: the app has one place for either.
pub const LIKED: &str = "LM";
/// Songs asked for at a time.
const PAGE: usize = 50;
/// Songs of one list at most.
const MOST: usize = 10_000;

static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The playlists the account can add to, as last listed.
static EDITABLE: RwLock<Option<HashSet<String>>> = RwLock::new(None);

/// Whether the switch is on Spotify.
pub fn active() -> bool {
    ACTIVE.load(Relaxed)
}

pub fn set_active(on: bool) {
    ACTIVE.store(on, Relaxed);
}

/// Whether `id` (a page's, a list's or a song's) is Spotify's.
pub fn ours(id: &str) -> bool {
    id.starts_with("spotify:")
}

/// Whether list `id` is Spotify's: Liked Songs only is while the switch is on it.
pub fn list(id: &str) -> bool {
    ours(id) || (active() && (id == LIKED || id == ytm::LIBRARY_SONGS))
}

pub fn target(t: &Target) -> bool {
    match t {
        Target::Song(t) => ours(&t.id),
        Target::Album(id) | Target::Artist(id) => ours(id),
        Target::Playlist(id) => list(id),
    }
}

/// Whether playlist `id`, of either service, is one of the account's own to add songs to.
pub fn editable(id: &str) -> bool {
    id.starts_with("PL") || EDITABLE.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|e| e.contains(id))
}

fn set_editable(id: &str, on: bool) {
    let mut e = EDITABLE.write().unwrap_or_else(|e| e.into_inner());
    let e = e.get_or_insert_default();
    if on {
        e.insert(id.to_owned());
    } else {
        e.remove(id);
    }
}

// ---------------------------------------------------------------------------- requests

/// The web player's saved queries (its build of December 2026).
fn hash(op: &str) -> &'static str {
    match op {
        "home" => "b15801631eddd11480e2ffff75f2e7e68678c3f2fa4e9893829ee6b7dff1ff0b",
        "homeSection" => "b15801631eddd11480e2ffff75f2e7e68678c3f2fa4e9893829ee6b7dff1ff0b",
        "libraryV3" => "83c39c86ce0bd2f045ba068154ef1bf7a75483951fa1c7f1bf28a77b9540f38c",
        "fetchLibraryTracks" => "087278b20b743578a6262c2b0b4bcd20d879c503cc359a2285baf083ef944240",
        "fetchPlaylist" => "5c94045b048151be305a86df3e5c339309cbe07082e2f7975dbf14b055b06e6b",
        "fetchPlaylistContents" => "5c94045b048151be305a86df3e5c339309cbe07082e2f7975dbf14b055b06e6b",
        "getAlbum" => "0b6ce3511e1b02e4a40fa95440f992acbe85080eb308af9194322d708fc1914f",
        "queryArtistOverview" => "eafb1620d783ece118e72fbfede2b0064483e029d3c1aafafa1c2de0e25a89e7",
        "queryArtistDiscographyAlbums" => "5e07d323febb57b4a56a42abbf781490e58764aa45feb6e3dc0591564fc56599",
        "queryArtistDiscographySingles" => "5e07d323febb57b4a56a42abbf781490e58764aa45feb6e3dc0591564fc56599",
        "queryArtistDiscographyCompilations" => "5e07d323febb57b4a56a42abbf781490e58764aa45feb6e3dc0591564fc56599",
        "searchDesktop" => "dd4baf2c2759133c5422531bda654eadd8363589991778e0496abb8b9d9a40bc",
        "searchTracks" => "b02683192a98dde7966b5e6655a79eeb62713eab703eda9902c932818dd52751",
        "searchSuggestions" => "384b40abf8539c17d0627bc004f87b92b98bead65ff7173f68895633c66b1c06",
        "browseAll" => "dbd8b55e09a58afc52eab438bc228ba28fd72ac2f2148c6c26354980e4579001",
        "browsePage" => "b59fec47e2f28e739e0932e3213132c4feea2d7b0c931872d7d636e83f9d4796",
        "recents" => "94be830be40f0f3759ef83a4ea6e4dd1bef1f6108f7502c11ee1fa7fb1bb1658",
        "decorateContextTracks" => "383de00240775c39a6afe0b1055dc562b2a3930894201f9762f3fc32a74971c7",
        "areEntitiesInLibrary" => "134337999233cc6fdd6b1e6dbf94841409f04a946c5c7b744b09ba0dfe5a85ed",
        "fetchEntitiesForRecentlyPlayed" => "cf5d2e94ffd82788470788ae1f6090cc3e9e774fb8fd383580634c6e6f50f7be",
        "profileAttributes" => "08ffb4730af3746e04a8301396f20875dbbce10c75243803091a9274eacc8ac0",
        "addToLibrary" => "896ebcb47815681340860d121cb5d494e157e2a78d3950385cd54e0393c67148",
        "removeFromLibrary" => "896ebcb47815681340860d121cb5d494e157e2a78d3950385cd54e0393c67148",
        "addToPlaylist" => "b907ad6b088d5bf7680fa81198996d58398c2d55dfcdf59fcc959e0be98a418a",
        "removeFromPlaylist" => "b907ad6b088d5bf7680fa81198996d58398c2d55dfcdf59fcc959e0be98a418a",
        "moveItemsInPlaylist" => "b907ad6b088d5bf7680fa81198996d58398c2d55dfcdf59fcc959e0be98a418a",
        _ => "",
    }
}

pub struct Client {
    session: librespot_core::Session,
    http: reqwest::Client,
    /// The language names and titles come in.
    lang: String,
}

impl Client {
    pub async fn new(data_dir: &Path, http: reqwest::Client, lang: &str) -> Result<Self> {
        Ok(Self { session: crate::spotify::session(data_dir).await?, http, lang: lang.to_owned() })
    }

    async fn tokens(&self) -> Result<(String, String)> {
        let login = self.session.login5().auth_token().await.map_err(|e| anyhow!("Spotify: {e}"))?;
        let client = self.session.spclient().client_token().await.map_err(|e| anyhow!("Spotify: {e}"))?;
        Ok((login.access_token, client))
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Value> {
        let (login, client) = self.tokens().await?;
        let r = request
            .bearer_auth(login)
            .header("client-token", client)
            .header("app-platform", "WebPlayer")
            .header("Accept", "application/json")
            .header("Accept-Language", &self.lang)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        let status = r.status();
        ensure!(status != reqwest::StatusCode::TOO_MANY_REQUESTS, "Spotify is getting too many requests. Try again in a while");
        ensure!(status.is_success(), "Spotify answered {status}");
        let body = r.bytes().await.map_err(reqwest::Error::without_url)?;
        // A change can be answered with nothing.
        if body.is_empty() { Ok(Value::Null) } else { serde_json::from_slice(&body).context("Spotify's answer couldn't be read") }
    }

    async fn query(&self, op: &str, variables: Value) -> Result<Value> {
        let body = json!({
            "operationName": op,
            "variables": variables,
            "extensions": { "persistedQuery": { "version": 1, "sha256Hash": hash(op) } },
        });
        let mut v = self.send(self.http.post(PATHFINDER).json(&body)).await.with_context(|| op.to_owned())?;
        let data = v["data"].take();
        // Part of an answer can fail while the rest is there.
        if data.is_null() || data.as_object().is_some_and(|d| d.values().all(Value::is_null)) {
            bail!("Spotify: {}", v["errors"][0]["message"].as_str().unwrap_or("no answer"));
        }
        Ok(data)
    }

    /// A change. Sent once: again after its answer was lost, it'd be made twice.
    async fn change(&self, op: &str, variables: Value) -> Result<Value> {
        let v = self.query(op, variables).await?;
        let failed = v.as_object().into_iter().flat_map(|o| o.values()).find_map(|v| {
            let kind = v["__typename"].as_str()?;
            (kind.ends_with("Error") || kind == "NotFound").then(|| v["message"].as_str().unwrap_or(kind).to_owned())
        });
        match failed {
            Some(e) => bail!("Spotify: {e}"),
            None => Ok(v),
        }
    }

    /// Playlist service calls the web player makes outside its queries.
    async fn lists(&self, path: &str, body: &Value) -> Result<Value> {
        let base = self.session.spclient().base_url().await.map_err(|e| anyhow!("Spotify: {e}"))?;
        self.send(self.http.request(Method::POST, format!("{base}/playlist/v2{path}")).json(body)).await
    }

    // ------------------------------------------------------------------------ pages

    pub async fn home(&self, facet: Option<&str>, videos: bool) -> Result<HomePage> {
        let v = self
            .query("home", json!({
                "includeHomeChapterVideoCards": false,
                "homeEndUserIntegration": "INTEGRATION_WEB_PLAYER",
                "timeZone": iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into()),
                "sp_t": "",
                "facet": facet.unwrap_or_default(),
                "sectionItemsLimit": 20,
                "includeEpisodeContentRatingsV2": false,
            }))
            .await?;
        let home = &v["home"];
        let sections = &home["sectionContainer"]["sections"]["items"];
        // Recently played comes as bare ids, looked up apart.
        let bare: Vec<&str> = arr(sections).iter().flat_map(|s| arr(&s["sectionItems"]["items"])).filter(|i| item(i).is_none()).filter_map(|i| i["uri"].as_str()).filter(|u| shown(u)).collect();
        let named = if bare.is_empty() { HashMap::new() } else { self.named(&bare).await };
        Ok(HomePage { chips: chips(&home["homeChips"], facet), shelves: shelves(sections, &named, &home["greeting"]), continuation: None, videos })
    }

    async fn named(&self, uris: &[&str]) -> HashMap<String, Card> {
        match self.query("fetchEntitiesForRecentlyPlayed", json!({ "uris": uris })).await {
            Ok(v) => arr(&v["lookup"]).iter().zip(uris).filter_map(|(e, uri)| Some(((*uri).to_owned(), card(&e["data"])?))).collect(),
            Err(e) => {
                log::warn!("spotify: recently played: {e:#}");
                HashMap::new()
            }
        }
    }

    /// `asked`: the charts' country, which it has none of, but the answer is told by.
    pub async fn explore(&self, asked: Option<String>) -> Result<Explore> {
        let v = self
            .query("browseAll", json!({
                "pagePagination": { "offset": 0, "limit": 10 },
                "sectionPagination": { "offset": 0, "limit": 99 },
                "browseEndUserIntegration": "INTEGRATION_WEB_PLAYER",
            }))
            .await?;
        Ok(Explore { new_albums: Vec::new(), new_all: Vec::new(), charts: Vec::new(), top: Vec::new(), countries: Vec::new(), asked, moods: moods(&v["browseStart"]) })
    }

    pub async fn mood(&self, uri: &str) -> Result<MoodPage> {
        let v = self
            .query("browsePage", json!({
                "uri": uri,
                "pagePagination": { "offset": 0, "limit": 20 },
                "sectionPagination": { "offset": 0, "limit": 20 },
                "browseEndUserIntegration": "INTEGRATION_WEB_PLAYER",
            }))
            .await?;
        let page = &v["browse"];
        ensure!(page["sections"].is_object(), "Spotify has no page for this");
        Ok(MoodPage {
            params: uri.to_owned(),
            title: text(&page["header"]["title"]).unwrap_or_default(),
            shelves: shelves(&page["sections"]["items"], &HashMap::new(), &Value::Null),
        })
    }

    pub async fn library(&self) -> Result<Library> {
        let me = self.session.username();
        let mut l = Library { playlists: Vec::new(), albums: Vec::new(), podcasts: Vec::new(), artists: Vec::new(), playlists_failed: false, albums_failed: false, artists_failed: false };
        let mut own = HashSet::new();
        let mut offset = 0;
        loop {
            let v = self.library_page("", offset).await?;
            let page = &v["me"]["libraryV3"];
            let items = arr(&page["items"]);
            library_cards(items, &me, &mut l, &mut own);
            offset += items.len();
            if items.is_empty() || offset >= count(&page["totalCount"]) {
                break;
            }
        }
        l.playlists.insert(0, Card { title: crate::tr!("nav-liked-songs").to_owned(), subtitle: "Spotify".into(), thumbs: vec![thumb("https://misc.scdn.co/liked-songs/liked-songs-300.jpg", 300)], target: Target::Playlist(LIKED.into()), round: false, links: Vec::new(), album: None });
        *EDITABLE.write().unwrap_or_else(|e| e.into_inner()) = Some(own);
        Ok(l)
    }

    async fn library_page(&self, find: &str, offset: usize) -> Result<Value> {
        let find = if find.is_empty() { Value::Null } else { json!(find) };
        self.query("libraryV3", json!({
            "filters": [], "order": null, "textFilter": find, "features": [], "limit": PAGE, "offset": offset,
            "flatten": true, "expandedFolders": null, "folderUri": null, "includeFoldersWhenFlattening": false,
        }))
        .await
    }

    pub async fn account(&self) -> Result<(Option<String>, Option<String>)> {
        let v = self.query("profileAttributes", json!({})).await?;
        let me = &v["me"]["profile"];
        Ok((string(&me["name"]), thumbs(&me["avatar"]).pop().map(|t| t.url)))
    }

    /// Songs played lately. What was played from (a playlist, an album) is left out: the
    /// page lists songs.
    pub async fn history(&self) -> Result<Vec<Track>> {
        let v = self.query("recents", json!({ "uris": ["spotify:list:recents:page"], "offset": 0, "limit": 100 })).await?;
        let mut seen = HashSet::new();
        let uris: Vec<String> = arr(&v["lists"][0]["items"]["items"])
            .iter()
            .filter_map(|i| i["entity"]["_uri"].as_str().or(i["entity"]["data"]["uri"].as_str()))
            .filter(|u| crate::spotify::is(u) && seen.insert((*u).to_owned()))
            .map(str::to_owned)
            .collect();
        self.tracks(&uris).await
    }

    /// The songs with these ids, in order. One Spotify doesn't know is left out.
    pub async fn tracks(&self, uris: &[String]) -> Result<Vec<Track>> {
        let mut found = Vec::new();
        for some in uris.chunks(PAGE) {
            let v = self.query("decorateContextTracks", json!({ "uris": some })).await?;
            found.extend(arr(&v["tracks"]).iter().filter_map(track));
        }
        Ok(found)
    }

    // ------------------------------------------------------------------------ lists

    pub async fn album(&self, uri: &str) -> Result<Collection> {
        let mut c: Option<Collection> = None;
        let mut offset = 0;
        loop {
            let v = self.query("getAlbum", json!({ "uri": uri, "locale": "", "offset": offset, "limit": PAGE })).await?;
            let a = &v["albumUnion"];
            ensure!(a["name"].is_string(), "Spotify has no such album");
            let rows = arr(&a["tracksV2"]["items"]);
            let c = c.get_or_insert_with(|| album_page(uri, a));
            c.tracks.extend(album_tracks(rows, a));
            offset += rows.len();
            if rows.is_empty() || offset >= count(&a["tracksV2"]["totalCount"]).min(MOST) {
                break;
            }
        }
        c.context("Spotify has no such album")
    }

    /// A playlist (or Liked Songs) with its first songs, and how many of its rows were read
    /// of how many.
    pub async fn playlist(&self, id: &str) -> Result<(Collection, usize, usize)> {
        if !ours(id) {
            let mut c = blank(id, crate::tr!("nav-liked-songs"));
            c.thumbs = vec![thumb("https://misc.scdn.co/liked-songs/liked-songs-300.jpg", 300)];
            let page = self.rows(id, 0).await?;
            (c.tracks, c.set_ids, c.count) = (page.tracks, page.uids, Some(page.total as u64));
            return Ok((c, page.read, page.total));
        }
        let v = self
            .query("fetchPlaylist", json!({ "uri": id, "offset": 0, "limit": PAGE, "enableWatchFeedEntrypoint": false, "includeEpisodeContentRatingsV2": false }))
            .await?;
        let p = &v["playlistV2"];
        ensure!(p["name"].is_string(), "Spotify has no such playlist, or it's private");
        let page = rows(&p["content"]);
        let mut c = playlist_page(id, p);
        set_editable(id, c.owned);
        (c.tracks, c.set_ids, c.count) = (page.tracks, page.uids, Some(page.total as u64));
        Ok((c, page.read, page.total))
    }

    /// The songs of playlist `id` from row `offset`.
    pub async fn rows(&self, id: &str, offset: usize) -> Result<Rows> {
        if !ours(id) {
            let v = self.query("fetchLibraryTracks", json!({ "offset": offset, "limit": PAGE })).await?;
            let page = &v["me"]["library"]["tracks"];
            ensure!(page["items"].is_array(), "Spotify didn't list your liked songs");
            return Ok(rows(page));
        }
        let v = self.query("fetchPlaylistContents", json!({ "uri": id, "offset": offset, "limit": PAGE, "includeEpisodeContentRatingsV2": false })).await?;
        Ok(rows(&v["playlistV2"]["content"]))
    }

    pub async fn whole_playlist(&self, id: &str) -> Result<Collection> {
        let (mut c, mut read, total) = self.playlist(id).await?;
        while read < total.min(MOST) {
            let page = self.rows(id, read).await?;
            if page.read == 0 {
                break;
            }
            read += page.read;
            c.tracks.extend(page.tracks);
            c.set_ids.extend(page.uids);
        }
        Ok(c)
    }

    pub async fn tracks_of(&self, target: &Target) -> Result<(String, Vec<Track>)> {
        Ok(match target {
            Target::Album(id) => self.album(id).await.map(|c| (c.title, c.tracks))?,
            Target::Playlist(id) => self.whole_playlist(id).await.map(|c| (c.title, c.tracks))?,
            Target::Artist(id) => self.artist(id).await.map(|a| (a.name, a.top))?,
            Target::Song(t) => (t.title.clone(), vec![t.clone()]),
        })
    }

    // ------------------------------------------------------------------------ artists

    pub async fn artist(&self, uri: &str) -> Result<ArtistPage> {
        let v = self.query("queryArtistOverview", json!({ "uri": uri, "locale": "", "includePrerelease": false, "preReleaseV2": false })).await?;
        artist_page(uri, &v["artistUnion"]).context("Spotify has no such artist")
    }

    pub async fn releases(&self, source: &ArtistReleaseSource) -> Result<ArtistReleasePage> {
        let op = match source.params.as_str() {
            "albums" => "queryArtistDiscographyAlbums",
            "singles" => "queryArtistDiscographySingles",
            _ => "queryArtistDiscographyCompilations",
        };
        let offset = source.continuation.as_deref().and_then(|c| c.parse().ok()).unwrap_or(0);
        let v = self.query(op, json!({ "uri": source.browse_id, "offset": offset, "limit": PAGE, "order": "DATE_DESC" })).await?;
        let page = &v["artistUnion"]["discography"][&source.params];
        let read = arr(&page["items"]).len();
        let more = read > 0 && offset + read < count(&page["totalCount"]);
        Ok((release_cards(page), more.then(|| (offset + read).to_string())))
    }

    // ------------------------------------------------------------------------ search

    pub async fn search(&self, query: &str) -> Result<SearchResults> {
        let v = self
            .query("searchDesktop", json!({
                "searchTerm": query, "offset": 0, "limit": 30, "numberOfTopResults": 5, "includeAudiobooks": false,
                "includeArtistHasConcertsField": false, "includePreReleases": false, "includeAuthors": false,
                "includeEpisodeContentRatingsV2": false, "includeAlbumPreReleases": false,
            }))
            .await?;
        Ok(found(query, &v["searchV2"]))
    }

    /// The account's own playlists, albums and artists that `query` finds.
    pub async fn search_in(&self, query: &str, scope: Scope) -> Result<SearchResults> {
        let mut r = found(query, &Value::Null);
        r.scope = scope;
        if scope == Scope::Library {
            let v = self.library_page(query, 0).await?;
            let mut l = Library { playlists: Vec::new(), albums: Vec::new(), podcasts: Vec::new(), artists: Vec::new(), playlists_failed: false, albums_failed: false, artists_failed: false };
            library_cards(arr(&v["me"]["libraryV3"]["items"]), "", &mut l, &mut HashSet::new());
            (r.playlists, r.albums, r.artists) = (l.playlists, l.albums, l.artists);
        }
        Ok(r)
    }

    /// The songs after the first `offset` a search found, and the offset after them.
    pub async fn search_more(&self, query: &str, offset: usize) -> Result<(Vec<Track>, Option<String>)> {
        let v = self
            .query("searchTracks", json!({
                "searchTerm": query, "offset": offset, "limit": PAGE, "numberOfTopResults": 5, "includeAudiobooks": false,
                "includePreReleases": false, "includeAuthors": false, "includeEpisodeContentRatingsV2": false, "includeAlbumPreReleases": false,
            }))
            .await?;
        let page = &v["searchV2"]["tracksV2"];
        let read = arr(&page["items"]).len();
        let more = read > 0 && offset + read < count(&page["totalCount"]);
        Ok((found_tracks(page), more.then(|| (offset + read).to_string())))
    }

    pub async fn suggest(&self, query: &str) -> Result<(Vec<Suggestion>, Vec<Card>)> {
        if query.trim().is_empty() {
            return Ok(Default::default());
        }
        let v = self
            .query("searchSuggestions", json!({
                "query": query, "limit": 10, "numberOfTopResults": 10, "offset": 0, "includeAuthors": false,
                "includeAlbumPreReleases": false, "includeEpisodeContentRatingsV2": false,
            }))
            .await?;
        let hits = arr(&v["searchV2"]["topResultsV2"]["itemsV2"]);
        let terms = hits.iter().filter(|h| h["item"]["__typename"] == "SearchAutoCompleteEntity").filter_map(|h| string(&h["item"]["data"]["text"]));
        Ok((terms.map(|text| Suggestion { text, forget: None }).collect(), hits.iter().filter_map(|h| card(&h["item"]["data"])).collect()))
    }

    /// Spotify's own radio of a song, an album, an artist or a playlist.
    pub async fn radio(&self, seed: &str) -> Result<Vec<Track>> {
        let station = format!("spotify:station:{}", seed.strip_prefix("spotify:").context("not Spotify's")?);
        let context = self.session.spclient().get_context(&station).await.map_err(|e| anyhow!("Spotify: {e}"))?;
        let mut seen = HashSet::from([seed.to_owned()]);
        let uris: Vec<String> = context.pages.iter().flat_map(|p| &p.tracks).filter_map(|t| t.uri.clone()).filter(|u| crate::spotify::is(u) && seen.insert(u.clone())).collect();
        self.tracks(&uris).await
    }

    // ------------------------------------------------------------------------ changes

    /// Whether each is in the library (a song: liked).
    pub async fn saved(&self, uris: &[&str]) -> Result<Vec<bool>> {
        let v = self.query("areEntitiesInLibrary", json!({ "uris": uris })).await?;
        Ok(arr(&v["lookup"]).iter().map(|e| e["data"]["saved"] == true).collect())
    }

    /// Songs, albums and artists into the library, or out of it.
    pub async fn save(&self, uris: &[String], on: bool) -> Result<()> {
        ensure!(uris.iter().all(|u| ours(u)), "only Spotify's own songs can be liked there");
        let (op, extra) = if on { ("addToLibrary", Some(Value::Null)) } else { ("removeFromLibrary", None) };
        let mut variables = json!({ "libraryItemUris": uris });
        if let Some(none) = extra {
            variables["interactionId"] = none;
        }
        self.change(op, variables).await.map(drop)
    }

    /// Adds songs at the end. `false`: nothing went in, as some are there already.
    pub async fn add(&self, playlist: &str, uris: &[String], duplicates: ytm::Duplicates) -> Result<bool> {
        ensure!(uris.iter().all(|u| crate::spotify::is(u)), "only Spotify's own songs can go in a Spotify playlist");
        let mut uris = uris.to_vec();
        if !matches!(duplicates, ytm::Duplicates::Add) {
            let has: HashSet<String> = self.whole_playlist(playlist).await?.tracks.into_iter().map(|t| t.id).collect();
            if matches!(duplicates, ytm::Duplicates::Ask) && uris.iter().any(|u| has.contains(u)) {
                return Ok(false);
            }
            uris.retain(|u| !has.contains(u));
        }
        for some in uris.chunks(100) {
            self.change("addToPlaylist", json!({ "playlistUri": playlist, "playlistItemUris": some, "newPosition": { "moveType": "BOTTOM_OF_PLAYLIST", "fromUid": null }, "interactionId": null })).await?;
        }
        Ok(true)
    }

    /// Takes `(song, entry)` rows out; one whose entry isn't known goes wherever it is.
    pub async fn remove(&self, playlist: &str, items: &[(String, String)]) -> Result<()> {
        let mut uids: Vec<String> = items.iter().map(|(_, uid)| uid.clone()).filter(|u| !u.is_empty()).collect();
        let loose: HashSet<&str> = items.iter().filter(|(_, uid)| uid.is_empty()).map(|(id, _)| id.as_str()).collect();
        if !loose.is_empty() {
            let c = self.whole_playlist(playlist).await?;
            uids.extend(c.tracks.iter().zip(&c.set_ids).filter(|(t, _)| loose.contains(t.id.as_str())).filter_map(|(_, uid)| uid.clone()));
        }
        ensure!(!uids.is_empty(), "the playlist doesn't have it");
        self.change("removeFromPlaylist", json!({ "playlistUri": playlist, "uids": uids })).await.map(drop)
    }

    pub async fn move_row(&self, playlist: &str, uid: &str, before: Option<&str>) -> Result<()> {
        let to = match before {
            Some(uid) => json!({ "moveType": "BEFORE_UID", "fromUid": uid }),
            None => json!({ "moveType": "BOTTOM_OF_PLAYLIST", "fromUid": null }),
        };
        self.change("moveItemsInPlaylist", json!({ "playlistUri": playlist, "uids": [uid], "newPosition": to })).await.map(drop)
    }

    pub async fn create(&self, title: &str, uris: &[String]) -> Result<String> {
        ensure!(uris.iter().all(|u| crate::spotify::is(u)), "only Spotify's own songs can go in a Spotify playlist");
        let v = self.lists("/playlist", &named_list(title, None)).await?;
        let uri = string(&v["uri"]).context("Spotify didn't say which playlist it made")?;
        self.follow(&uri, true).await?;
        set_editable(&uri, true);
        if !uris.is_empty() {
            self.add(&uri, uris, ytm::Duplicates::Add).await?;
        }
        Ok(uri)
    }

    pub async fn rename(&self, playlist: &str, title: &str, description: &str) -> Result<()> {
        let id = playlist.rsplit(':').next().unwrap_or_default();
        self.lists(&format!("/playlist/{id}/changes"), &changes(named_list(title, Some(description)))).await.map(drop)
    }

    /// Puts a playlist in the library, or takes it out: for one's own, that's deleting it.
    pub async fn follow(&self, playlist: &str, on: bool) -> Result<()> {
        let op = if on {
            json!({ "kind": "ADD", "add": { "addFirst": true, "items": [{ "uri": playlist, "attributes": { "timestamp": now_ms().to_string(), "formatAttributes": [], "availableSignals": [] } }] } })
        } else {
            json!({ "kind": "REM", "rem": { "itemsAsKey": true, "items": [{ "uri": playlist }] } })
        };
        let user = self.session.username();
        self.lists(&format!("/user/{user}/rootlist/changes"), &changes(delta(op))).await.map(drop)
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

fn delta(op: Value) -> Value {
    json!({ "ops": [op], "info": { "source": { "client": "WEBPLAYER" } } })
}

fn changes(delta: Value) -> Value {
    json!({ "deltas": [delta], "wantResultingRevisions": false, "wantSyncResult": false, "nonces": [] })
}

fn named_list(title: &str, description: Option<&str>) -> Value {
    let mut values = json!({ "name": title, "formatAttributes": [], "pictureSize": [] });
    if let Some(d) = description {
        values["description"] = json!(d);
    }
    delta(json!({ "kind": "UPDATE_LIST_ATTRIBUTES", "updateListAttributes": { "newAttributes": { "values": values, "noValue": [] } } }))
}

// ---------------------------------------------------------------------------- answers

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn string(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// Text that comes bare or in one of its translated forms.
fn text(v: &Value) -> Option<String> {
    string(v).or_else(|| string(&v["transformedLabel"])).or_else(|| string(&v["text"]))
}

fn count(v: &Value) -> usize {
    v.as_u64().unwrap_or(0) as usize
}

/// A kind of thing the app has a page for, or plays.
fn shown(uri: &str) -> bool {
    ["spotify:track:", "spotify:album:", "spotify:artist:", "spotify:playlist:"].iter().any(|p| uri.starts_with(p))
}

fn thumb(url: &str, side: u32) -> Thumb {
    Thumb { url: url.to_owned(), width: side, height: side }
}

/// An image's sizes, smallest first. Playlists' own pictures don't say theirs.
fn thumbs(image: &Value) -> Vec<Thumb> {
    let side = |s: &Value, k: &str, max: &str| s[k].as_u64().or(s[max].as_u64()).unwrap_or(300) as u32;
    let mut t: Vec<Thumb> = arr(&image["sources"])
        .iter()
        .filter_map(|s| Some(Thumb { url: string(&s["url"])?, width: side(s, "width", "maxWidth"), height: side(s, "height", "maxHeight") }))
        .collect();
    t.sort_by_key(|t| t.width);
    t
}

/// An artist's picture, which each query has in a place of its own.
fn portrait(a: &Value) -> Vec<Thumb> {
    [&a["visuals"]["avatarImage"], &a["visualIdentity"]["squareCoverImage"]["image"]["data"], &a["visualIdentity"]["squareCoverImage"]["image"]]
        .into_iter()
        .map(thumbs)
        .find(|t| !t.is_empty())
        .unwrap_or_default()
}

fn artists(v: &Value) -> Vec<Link> {
    arr(&v["items"]).iter().filter_map(|a| Some(Link { name: string(&a["profile"]["name"])?, id: string(&a["uri"]) })).collect()
}

fn names(links: &[Link]) -> String {
    links.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")
}

fn dotted(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" • ")
}

/// A song. `None` for anything else (an episode, a file on someone's computer), and for
/// one Spotify doesn't play here.
fn track(t: &Value) -> Option<Track> {
    let id = string(&t["uri"]).filter(|u| crate::spotify::is(u))?;
    if t["playability"]["playable"] == false {
        return None;
    }
    let ms = ["duration", "trackDuration"].iter().find_map(|k| t[*k]["totalMilliseconds"].as_u64());
    let album = &t["albumOfTrack"];
    Some(Track {
        id,
        title: string(&t["name"])?,
        artists: artists(&t["artists"]),
        album: string(&album["name"]).map(|name| Link { name, id: string(&album["uri"]) }),
        duration: ms.map(|ms| (ms as f64 / 1000.0).round() as u32),
        thumbs: thumbs(&album["coverArt"]),
        track_nr: None,
        plays: t["playcount"].as_str().and_then(|n| n.parse().ok()).filter(|&n| n > 0),
        explicit: t["contentRating"]["label"] == "EXPLICIT",
        ..Default::default()
    })
}

fn year(date: &Value) -> String {
    date["year"].as_u64().map(|y| y.to_string()).or_else(|| date["isoString"].as_str().map(|s| s.chars().take(4).collect())).unwrap_or_default()
}

fn release_kind(kind: &Value) -> &'static str {
    match kind.as_str() {
        Some("SINGLE") => "Single",
        Some("EP") => "EP",
        _ => crate::tr!("ui-album"),
    }
}

/// A card for a song, album, artist or playlist; `None` for what the app has no page for.
fn card(d: &Value) -> Option<Card> {
    let uri = string(&d["uri"])?;
    let blank = Card { title: String::new(), subtitle: String::new(), thumbs: Vec::new(), target: Target::Artist(String::new()), round: false, links: Vec::new(), album: None };
    if uri.starts_with("spotify:track:") {
        let t = track(d)?;
        return Some(Card { title: t.title.clone(), subtitle: dotted(&[crate::tr!("ui-song"), &names(&t.artists)]), thumbs: t.thumbs.clone(), links: t.artists.clone(), album: t.album.as_ref().and_then(|a| a.id.clone()), target: Target::Song(t), ..blank });
    }
    if uri.starts_with("spotify:album:") {
        let links = artists(&d["artists"]);
        let subtitle = dotted(&[release_kind(&d["type"]), &names(&links), &year(&d["date"])]);
        return Some(Card { title: string(&d["name"])?, subtitle, thumbs: thumbs(&d["coverArt"]), target: Target::Album(uri), links, ..blank });
    }
    if uri.starts_with("spotify:artist:") {
        return Some(Card { title: string(&d["profile"]["name"])?, subtitle: crate::tr!("ui-artist").to_owned(), thumbs: portrait(d), target: Target::Artist(uri), round: true, ..blank });
    }
    if uri.starts_with("spotify:playlist:") {
        let owner = string(&d["ownerV2"]["data"]["name"]).unwrap_or_default();
        return Some(Card { title: string(&d["name"])?, subtitle: dotted(&[crate::tr!("transfer-playlist"), &owner]), thumbs: thumbs(&d["images"]["items"][0]), target: Target::Playlist(uri), ..blank });
    }
    None
}

/// What a home or browse section's item is, when it says.
fn item(i: &Value) -> Option<Card> {
    card(&i["content"]["data"])
}

fn chips(v: &Value, facet: Option<&str>) -> Vec<Chip> {
    let mut chips: Vec<Chip> = arr(v)
        .iter()
        .filter_map(|c| Some(Chip { title: text(&c["label"])?, params: Some(string(&c["id"])?), selected: false }))
        .collect();
    for c in &mut chips {
        c.selected = facet.is_some() && c.params.as_deref() == facet;
        // Picking the one that's on goes back to everything.
        if c.selected {
            c.params = None;
        }
    }
    chips
}

fn shelves(sections: &Value, named: &HashMap<String, Card>, greeting: &Value) -> Vec<Shelf> {
    let mut shelves = Vec::new();
    for s in arr(sections) {
        let mut seen = HashSet::new();
        let cards: Vec<Card> = arr(&s["sectionItems"]["items"])
            .iter()
            .filter_map(|i| item(i).or_else(|| named.get(i["uri"].as_str()?).cloned()))
            .filter(|c| match &c.target {
                Target::Song(t) => seen.insert(t.id.clone()),
                Target::Album(id) | Target::Playlist(id) | Target::Artist(id) => seen.insert(id.clone()),
            })
            .collect();
        if cards.is_empty() {
            continue;
        }
        // The shortcuts at the top have no title: Spotify greets there.
        let title = text(&s["data"]["title"]).or_else(|| text(greeting).filter(|_| shelves.is_empty())).unwrap_or_default();
        let songs: Vec<Track> = cards.iter().filter_map(|c| if let Target::Song(t) = &c.target { Some(t.clone()) } else { None }).collect();
        let kind = if songs.len() == cards.len() && songs.len() >= 4 { ShelfKind::Songs { tracks: songs, rows: 4, episodes: false } } else { ShelfKind::Cards(cards) };
        shelves.push(Shelf { title, strapline: None, strap_thumb: None, own: false, speed_dial: false, more: None, not_interested: Default::default(), kind });
    }
    shelves
}

fn moods(v: &Value) -> Vec<MoodGroup> {
    arr(&v["sections"]["items"])
        .iter()
        .map(|s| MoodGroup {
            title: text(&s["data"]["title"]).unwrap_or_default(),
            moods: arr(&s["sectionItems"]["items"])
                .iter()
                .filter_map(|i| {
                    let look = &i["content"]["data"]["data"]["cardRepresentation"];
                    let hex = look["backgroundColor"]["hex"].as_str().and_then(|h| u32::from_str_radix(h.trim_start_matches('#'), 16).ok());
                    let params = string(&i["uri"]).filter(|u| u.starts_with("spotify:page:"))?;
                    Some(Mood { title: text(&look["title"])?, params, color: 0xff00_0000 | hex.unwrap_or(0x80_8080) })
                })
                .collect(),
        })
        .filter(|g| !g.moods.is_empty())
        .collect()
}

/// `me`: the account's username, whose playlists are `own`.
fn library_cards(items: &[Value], me: &str, l: &mut Library, own: &mut HashSet<String>) {
    for i in items {
        let d = &i["item"]["data"];
        let Some(mut c) = card(d) else { continue };
        match &c.target {
            Target::Playlist(uri) => {
                let owner = &d["ownerV2"]["data"];
                let mine = !me.is_empty() && (owner["username"] == me || owner["uri"].as_str().and_then(|u| u.strip_prefix("spotify:user:")) == Some(me));
                if mine || d["currentUserCapabilities"]["canEditItems"] == true {
                    own.insert(uri.clone());
                }
                c.subtitle = string(&owner["name"]).unwrap_or(c.subtitle);
                l.playlists.push(c);
            }
            Target::Album(_) => l.albums.push(c),
            Target::Artist(_) => l.artists.push(c),
            Target::Song(_) => {}
        }
    }
}

/// Rows of a list: `read` counts the ones left out too.
pub struct Rows {
    pub tracks: Vec<Track>,
    pub uids: Vec<Option<String>>,
    pub read: usize,
    pub total: usize,
}

fn rows(page: &Value) -> Rows {
    let items = arr(&page["items"]);
    let (tracks, uids) = items
        .iter()
        .filter_map(|i| {
            // A playlist's row, or a liked song's, whose id stands beside it.
            let mut t = if i["itemV2"].is_object() { i["itemV2"]["data"].clone() } else { i["track"]["data"].clone() };
            if t["uri"].is_null() {
                t["uri"] = i["track"]["_uri"].clone();
            }
            Some((track(&t)?, string(&i["uid"])))
        })
        .unzip();
    Rows { tracks, uids, read: items.len(), total: count(&page["totalCount"]) }
}

fn blank(id: &str, title: &str) -> Collection {
    Collection {
        id: id.to_owned(),
        is_album: false,
        save_id: None,
        mix: None,
        title: title.to_owned(),
        subtitle: String::new(),
        artists: Vec::new(),
        description: None,
        thumbs: Vec::new(),
        tracks: Vec::new(),
        album_credit_videos: Vec::new(),
        set_ids: Vec::new(),
        count: None,
        owned: false,
        sorts: Vec::new(),
        suggestions_token: None,
    }
}

fn album_page(uri: &str, a: &Value) -> Collection {
    let artists = artists(&a["artists"]);
    Collection {
        is_album: true,
        save_id: Some(uri.to_owned()),
        subtitle: dotted(&[release_kind(&a["type"]), &names(&artists), &year(&a["date"])]),
        artists,
        thumbs: thumbs(&a["coverArt"]),
        ..blank(uri, a["name"].as_str().unwrap_or_default())
    }
}

/// An album's rows, which don't repeat what the album says.
fn album_tracks(rows: &[Value], a: &Value) -> Vec<Track> {
    let album = string(&a["name"]).map(|name| Link { name, id: string(&a["uri"]) });
    rows.iter()
        .filter_map(|r| {
            let t = track(&r["track"])?;
            Some(Track { album: album.clone(), thumbs: thumbs(&a["coverArt"]), track_nr: r["track"]["trackNumber"].as_u64().map(|n| n as u16), ..t })
        })
        .collect()
}

fn playlist_page(uri: &str, p: &Value) -> Collection {
    let owner = &p["ownerV2"]["data"];
    let name = string(&owner["name"]).unwrap_or_default();
    Collection {
        subtitle: name,
        description: string(&p["description"]).map(|d| plain(&d)),
        thumbs: thumbs(&p["images"]["items"][0]),
        owned: p["currentUserCapabilities"]["canEditItems"] == true,
        ..blank(uri, p["name"].as_str().unwrap_or_default())
    }
}

/// A description without its links' markup.
fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    for (from, to) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#x27;", "'"), ("&#39;", "'"), ("&#x2F;", "/"), ("&amp;", "&")] {
        out = out.replace(from, to);
    }
    out
}

fn release_cards(page: &Value) -> Vec<Card> {
    arr(&page["items"])
        .iter()
        .filter_map(|i| {
            let r = &i["releases"]["items"][0];
            let mut c = card(r)?;
            c.subtitle = dotted(&[release_kind(&r["type"]), &year(&r["date"])]);
            Some(c)
        })
        .collect()
}

fn artist_page(uri: &str, a: &Value) -> Option<ArtistPage> {
    let name = string(&a["profile"]["name"])?;
    let d = &a["discography"];
    let me = Link { name: name.clone(), id: Some(uri.to_owned()) };
    let releases = [("albums", crate::tr!("nav-albums"), false), ("singles", crate::tr!("spotify-singles"), true), ("compilations", crate::tr!("spotify-compilations"), false)]
        .into_iter()
        .filter_map(|(kind, title, single)| {
            let page = &d[kind];
            let read = arr(&page["items"]).len();
            let cards: Vec<Card> = release_cards(page).into_iter().map(|c| ytm::artist_release_card(c, &me, single)).collect();
            let source = ArtistReleaseSource { browse_id: uri.to_owned(), params: kind.to_owned(), continuation: Some(read.to_string()), single };
            let load = if read < count(&page["totalCount"]) { ArtistReleaseLoad::Ready(source) } else { ArtistReleaseLoad::Exhausted };
            (!cards.is_empty()).then(|| ArtistReleaseShelf { title: title.to_owned(), cards, load })
        })
        .collect();
    let cards = |v: &Value| -> Vec<Card> { arr(&v["items"]).iter().filter_map(|i| card(if i["data"].is_object() { &i["data"] } else { i })).collect() };
    let mut playlists = cards(&a["profile"]["playlistsV2"]);
    playlists.extend(cards(&a["relatedContent"]["featuringV2"]));
    let mut banner = thumbs(&a["headerImage"]["data"]);
    if banner.is_empty() {
        banner = portrait(a);
    }
    Some(ArtistPage {
        id: uri.to_owned(),
        name,
        banner,
        subscribers: a["stats"]["followers"].as_u64(),
        monthly_audience: a["stats"]["monthlyListeners"].as_u64(),
        subscribed: a["saved"] == true,
        channel_id: Some(uri.to_owned()),
        mix: None,
        asked: Instant::now(),
        description: string(&a["profile"]["biography"]["text"]).map(|d| plain(&d)),
        top: arr(&d["topTracks"]["items"]).iter().filter_map(|i| track(&i["track"])).collect(),
        top_playlist: None,
        releases,
        videos: Vec::new(),
        library: Vec::new(),
        library_list: None,
        playlists,
        similar: cards(&a["relatedContent"]["relatedArtists"]),
    })
}

fn found_tracks(page: &Value) -> Vec<Track> {
    arr(&page["items"]).iter().filter_map(|i| track(&i["item"]["data"])).collect()
}

fn found(query: &str, v: &Value) -> SearchResults {
    let cards = |k: &str| -> Vec<Card> { arr(&v[k]["items"]).iter().filter_map(|i| card(&i["data"])).collect() };
    let tracks = found_tracks(&v["tracksV2"]);
    let read = arr(&v["tracksV2"]["items"]).len();
    let (albums, artists, playlists) = (cards("albumsV2"), cards("artists"), cards("playlists"));
    SearchResults {
        query: query.to_owned(),
        scope: Scope::Everywhere,
        top: arr(&v["topResultsV2"]["itemsV2"]).iter().find_map(|i| card(&i["item"]["data"])),
        spelling: None,
        tracks,
        tracks_more: (read > 0 && read < count(&v["tracksV2"]["totalCount"])).then(|| read.to_string()),
        tracks_more_loading: false,
        videos: Vec::new(),
        videos_more: None,
        videos_more_loading: false,
        all_albums: albums.clone(),
        all_artists: artists.clone(),
        all_playlists: playlists.clone(),
        albums,
        artists,
        playlists,
        community: Vec::new(),
        podcasts: Vec::new(),
        episodes: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spotify's own answers (signed out, shortened) to each of the queries read here.
    fn answer(op: &str) -> Value {
        serde_json::from_str::<Value>(include_str!("spotify_web_test.json")).unwrap()[op].take()
    }

    #[test]
    fn home_has_its_shelves() {
        let v = answer("home");
        let s = shelves(&v["home"]["sectionContainer"]["sections"]["items"], &HashMap::new(), &v["home"]["greeting"]);
        assert_eq!(s.len(), 4);
        assert!(matches!(&s[0].kind, ShelfKind::Songs { tracks, .. } if tracks.len() == 4 && tracks.iter().all(|t| !t.artists.is_empty() && !t.thumbs.is_empty())));
        assert!(matches!(&s[1].kind, ShelfKind::Cards(c) if c.iter().all(|c| c.round && !c.thumbs.is_empty() && matches!(c.target, Target::Artist(_)))));
        assert!(matches!(&s[2].kind, ShelfKind::Cards(c) if c.iter().all(|c| !c.links.is_empty() && matches!(c.target, Target::Album(_)))));
        assert!(matches!(&s[3].kind, ShelfKind::Cards(c) if c.iter().all(|c| !c.thumbs.is_empty() && matches!(c.target, Target::Playlist(_)))));
        assert!(s.iter().all(|s| !s.title.is_empty()));
    }

    #[test]
    fn a_search_finds_each_kind_and_says_where_its_songs_go_on() {
        let r = found("rick astley", &answer("searchDesktop")["searchV2"]);
        assert_eq!(r.tracks[0].duration.map(|d| d > 60), Some(true));
        assert!(!r.albums.is_empty() && !r.artists.is_empty() && !r.playlists.is_empty() && r.top.is_some());
        assert_eq!(r.tracks_more.as_deref(), Some("4"));
    }

    #[test]
    fn an_albums_songs_are_its_own() {
        let a = answer("getAlbum")["albumUnion"].take();
        let c = album_page("spotify:album:6eUW0wxWtzkFdaEFsTJto6", &a);
        assert_eq!((c.title.as_str(), c.is_album, c.artists[0].name.as_str()), ("Whenever You Need Somebody", true, "Rick Astley"));
        assert!(c.subtitle.ends_with("1987"));
        let t = album_tracks(arr(&a["tracksV2"]["items"]), &a);
        assert_eq!((t[0].title.as_str(), t[0].duration, t[0].track_nr), ("Never Gonna Give You Up", Some(214), Some(1)));
        assert_eq!(t[0].album.as_ref().and_then(|a| a.id.as_deref()), Some("spotify:album:6eUW0wxWtzkFdaEFsTJto6"));
        assert!(!t[0].thumbs.is_empty() && t[0].plays > Some(1_000_000_000));
    }

    #[test]
    fn an_artists_releases_go_on_after_the_ones_shown() {
        let a = artist_page("spotify:artist:0gxyHStUsqpMadRV0Di1Qt", &answer("queryArtistOverview")["artistUnion"]).unwrap();
        assert_eq!(a.name, "Rick Astley");
        assert!(!a.top.is_empty() && !a.similar.is_empty() && !a.playlists.is_empty() && !a.banner.is_empty());
        assert_eq!(a.releases.len(), 3);
        assert!(matches!(&a.releases[0].load, ArtistReleaseLoad::Ready(s) if s.params == "albums" && s.continuation.as_deref() == Some("4")));
    }

    #[test]
    fn a_playlists_rows_keep_their_entries() {
        let p = answer("fetchPlaylist")["playlistV2"].take();
        let c = playlist_page("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M", &p);
        assert!(!c.owned && c.subtitle == "Spotify");
        let r = rows(&p["content"]);
        assert_eq!((r.tracks.len(), r.uids.len(), r.read, r.total), (3, 3, 3, 50));
        assert!(r.uids.iter().all(Option::is_some) && r.tracks.iter().all(|t| t.duration.is_some()));
    }

    #[test]
    fn a_liked_songs_id_stands_beside_it() {
        let page = json!({ "totalCount": 2, "items": [
            { "track": { "_uri": "spotify:track:4PTG3Z6ehGkBFwjybzWkR8", "data": { "name": "Never Gonna Give You Up" } } },
            { "track": { "_uri": "spotify:local:a:b:c:1", "data": { "name": "A file" } } },
        ] });
        let r = rows(&page);
        assert_eq!((r.tracks.len(), r.read, r.total), (1, 2, 2));
        assert_eq!(r.tracks[0].id, "spotify:track:4PTG3Z6ehGkBFwjybzWkR8");
    }

    #[test]
    fn the_librarys_own_playlists_can_be_added_to() {
        let list = |id: &str, owner: &str| json!({ "item": { "data": { "uri": format!("spotify:playlist:{id}"), "name": id, "ownerV2": { "data": { "name": owner, "username": owner } } } } });
        let mut l = Library { playlists: vec![], albums: vec![], podcasts: vec![], artists: vec![], playlists_failed: false, albums_failed: false, artists_failed: false };
        let mut own = HashSet::new();
        library_cards(&[list("mine", "me"), list("theirs", "you")], "me", &mut l, &mut own);
        assert_eq!(l.playlists.len(), 2);
        assert_eq!(own, HashSet::from(["spotify:playlist:mine".to_owned()]));
    }

    #[test]
    fn descriptions_lose_their_markup() {
        assert_eq!(plain("Cover: <a href=\"spotify:artist:1\">Tom &amp; Ann</a>"), "Cover: Tom & Ann");
    }

    /// With the sign-in kept for `SPOTIFY_TEST_DIR`: only reads.
    #[tokio::test]
    #[ignore = "asks Spotify, signed in"]
    async fn live_a_playlist_has_its_own_radio() {
        let dir = std::path::PathBuf::from(std::env::var("SPOTIFY_TEST_DIR").unwrap());
        let sp = Client::new(&dir, reqwest::Client::new(), "es").await.unwrap();
        let home = sp.home(None, false).await.unwrap();
        let cards = home.shelves.iter().flat_map(|s| match &s.kind {
            crate::model::ShelfKind::Cards(cards) => cards.as_slice(),
            _ => &[],
        });
        let mut lists: Vec<String> = sp.library().await.unwrap().playlists.iter().chain(cards).filter_map(|c| match &c.target { Target::Playlist(id) if ours(id) => Some(id.clone()), _ => None }).collect();
        lists.truncate(4);
        assert!(!lists.is_empty());
        let liked = sp.playlist(LIKED).await.unwrap().0.tracks;
        println!("{} liked, radio of the first {:?}", liked.len(), match liked.first() { Some(t) => Some(sp.radio(&t.id).await.unwrap().len()), None => None });
        for id in &lists {
            let own: HashSet<String> = sp.whole_playlist(id).await.unwrap().tracks.into_iter().map(|t| t.id).collect();
            match sp.radio(id).await {
                Ok(r) => println!("{} songs, radio {}, new {}", own.len(), r.len(), r.iter().filter(|t| !own.contains(&t.id)).count()),
                Err(e) => println!("{} songs, no radio: {e:#}", own.len()),
            }
        }
    }
}
