//! The playlist window, joined to the bottom of the main one.
//!
//! Uses `pledit.bmp` for the frame and `pledit.txt` for list colors. It shows
//! the app's queue; double-clicking plays a row. The panel shares the mini-player window so the
//! two parts stay attached.

use egui::{Color32, Sense};

use crate::classic::skin::layout::{self, Area};
use crate::classic::skin::sprites;

use super::deck::{Action, Deck, NowPlaying, Row, clock};
use super::{View, drag};

/// The whole panel, `height` skin pixels tall, drawn into a view whose
/// origin is the panel's top left.
pub(super) fn show(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>, focused: bool) {
    if app.settings.playlist_shaded {
        shade(app, view, now, focused);
        return;
    }
    let height = app
        .settings
        .playlist_height
        .max(layout::PLAYLIST_MIN_HEIGHT);
    frame(view, height, focused);

    let title = view.interact(
        Area::new(0, 0, layout::WINDOW_WIDTH, layout::PLAYLIST_TITLE_HEIGHT),
        "playlist-title",
        Sense::click_and_drag(),
    );
    if title.drag_started() {
        drag(view.ui);
    }
    if view
        .lamp_button(
            layout::PLAYLIST_CLOSE,
            sprites::PLAYLIST_CLOSE_PRESSED,
            false,
            "playlist-close",
        )
        .clicked()
    {
        app.settings.playlist_open ^= true;
    }
    if view
        .lamp_button(
            layout::PLAYLIST_SHADE,
            sprites::PLAYLIST_SHADE_PRESSED,
            false,
            "playlist-shade",
        )
        .clicked()
    {
        app.settings.playlist_shaded ^= true;
    }

    // Out of the deck while its menus change the rest of it.
    let rows = std::mem::take(&mut app.rows);
    list(app, view, &rows, height);
    scrollbar(app, view, rows.len(), height);
    grip(app, view, height);
    times(app, view, now, &rows, height);
    mini_transport(app, view, now, height);
    menus(app, view, &rows, height);
    app.rows = rows;
}

/// The little transport in the bottom right: the same as the big one,
/// painted into the skin, so these are only places to click.
fn mini_transport(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>, height: u32) {
    let (x, dy) = layout::PLAYLIST_MINI_TRANSPORT;
    let y = height - layout::PLAYLIST_BOTTOM_HEIGHT + dy;
    let playing = now.is_some_and(|now| now.playing);
    for (index, name) in ["previous", "play", "pause", "stop", "next", "eject"]
        .into_iter()
        .enumerate()
    {
        let cell = Area::new(x + 10 * index as u32, y, 10, 10);
        let response = view.interact(cell, &format!("playlist-{name}"), Sense::click());
        if !response.clicked() {
            continue;
        }
        match name {
            "previous" => app.actions.push(Action::Previous),
            "play" => app.actions.push(if playing {
                Action::Seek(0)
            } else {
                Action::TogglePlay
            }),
            "pause" if now.is_some() => app.actions.push(Action::TogglePlay),
            "stop" if now.is_some() => {
                if playing {
                    app.actions.push(Action::TogglePlay);
                }
                app.actions.push(Action::Seek(0));
            }
            "next" => app.actions.push(Action::Next),
            "eject" => app.actions.push(Action::BigWindow),
            _ => {}
        }
    }
}

/// The playlist rolled up: a bar with the song's name and time, the
/// button to roll it down again, and its X.
fn shade(app: &mut Deck, view: &mut View, now: Option<&NowPlaying>, focused: bool) {
    use sprites::*;
    let width = layout::WINDOW_WIDTH;
    let height = layout::PLAYLIST_SHADE_HEIGHT;
    view.sprite_at(PLAYLIST_SHADE_LEFT, 0, 0);
    let mut x = 25;
    while x < width - 50 {
        view.sprite_clipped(
            PLAYLIST_SHADE_TILE,
            x,
            0,
            Area::new(25, 0, width - 75, height),
        );
        x += 25;
    }
    let right = if focused {
        PLAYLIST_SHADE_RIGHT_ACTIVE
    } else {
        PLAYLIST_SHADE_RIGHT
    };
    view.sprite_at(right, width - 50, 0);
    let title = view.interact(
        Area::new(0, 0, width, height),
        "playlist-shade-title",
        Sense::click_and_drag(),
    );
    if title.drag_started() {
        drag(view.ui);
    }
    if let Some(now) = now {
        let time = clock(now.position_ms);
        let time_width = 5 * time.len() as u32;
        let time_x = width - 30 - time_width;
        view.text(&time, Area::new(time_x, 4, time_width, 6));
        let name = label(now.number, &now.subtitle, &now.title);
        let name_area = Area::new(5, 4, time_x - 5 - 5, 6);
        if name.chars().all(crate::classic::skin::font::covered) {
            view.text(&name, name_area);
        } else {
            super::pixel_line(app, view, &name, name_area);
        }
    }
    if view
        .lamp_button(
            layout::PLAYLIST_SHADE,
            sprites::PLAYLIST_UNSHADE_PRESSED,
            false,
            "playlist-unshade",
        )
        .clicked()
    {
        app.settings.playlist_shaded ^= true;
    }
    if view
        .lamp_button(
            layout::PLAYLIST_CLOSE,
            sprites::PLAYLIST_CLOSE_PRESSED,
            false,
            "playlist-shade-close",
        )
        .clicked()
    {
        app.settings.playlist_open ^= true;
    }
}

/// The frame: corners and tiles across the top, tiles down the sides
/// however tall the list is, and the two halves of the bottom.
fn frame(view: &mut View, height: u32, focused: bool) {
    use sprites::*;
    let (top_left, title, top_tile, top_right) = if focused {
        (
            PLAYLIST_TOP_LEFT_ACTIVE,
            PLAYLIST_TITLE_ACTIVE,
            PLAYLIST_TOP_TILE_ACTIVE,
            PLAYLIST_TOP_RIGHT_ACTIVE,
        )
    } else {
        (
            PLAYLIST_TOP_LEFT,
            PLAYLIST_TITLE,
            PLAYLIST_TOP_TILE,
            PLAYLIST_TOP_RIGHT,
        )
    };
    // The title sits centred; the tiles either side of it run out to the
    // corners, the last on each side cut to fit, as Winamp cut them.
    let tile = layout::PLAYLIST_TILE_WIDTH;
    let width = layout::WINDOW_WIDTH;
    let inner = width - 2 * tile - 100;
    let left = inner / 2;
    let right = inner - left;
    view.sprite_at(top_left, 0, 0);
    let left_run = Area::new(tile, 0, left, layout::PLAYLIST_TITLE_HEIGHT);
    let mut x = tile;
    while x < tile + left {
        view.sprite_clipped(top_tile, x, 0, left_run);
        x += tile;
    }
    view.sprite_at(title, tile + left, 0);
    let right_run = Area::new(tile + left + 100, 0, right, layout::PLAYLIST_TITLE_HEIGHT);
    let mut x = tile + left + 100;
    while x < width - tile {
        view.sprite_clipped(top_tile, x, 0, right_run);
        x += tile;
    }
    view.sprite_at(top_right, width - tile, 0);

    let middle = Area::new(
        0,
        layout::PLAYLIST_TITLE_HEIGHT,
        layout::WINDOW_WIDTH,
        height - layout::PLAYLIST_TITLE_HEIGHT - layout::PLAYLIST_BOTTOM_HEIGHT,
    );
    let mut y = middle.y;
    while y < middle.y + middle.height {
        view.sprite_clipped(PLAYLIST_LEFT_TILE, 0, y, middle);
        view.sprite_clipped(
            PLAYLIST_RIGHT_TILE,
            layout::WINDOW_WIDTH - layout::PLAYLIST_RIGHT_WIDTH,
            y,
            middle,
        );
        y += layout::PLAYLIST_TILE_HEIGHT;
    }
    let bottom = height - layout::PLAYLIST_BOTTOM_HEIGHT;
    view.sprite_at(PLAYLIST_BOTTOM_LEFT, 0, bottom);
    view.sprite_at(PLAYLIST_BOTTOM_RIGHT, 125, bottom);
}

/// The list's own area, between the tiles.
fn list_area(height: u32) -> Area {
    Area::new(
        layout::PLAYLIST_LEFT_WIDTH,
        layout::PLAYLIST_TITLE_HEIGHT,
        layout::WINDOW_WIDTH - layout::PLAYLIST_LEFT_WIDTH - layout::PLAYLIST_RIGHT_WIDTH,
        height - layout::PLAYLIST_TITLE_HEIGHT - layout::PLAYLIST_BOTTOM_HEIGHT,
    )
}

fn rows_visible(height: u32) -> usize {
    (list_area(height).height / layout::PLAYLIST_TRACK_HEIGHT) as usize
}

fn label(number: usize, subtitle: &str, title: &str) -> String {
    if subtitle.is_empty() {
        format!("{number}. {title}")
    } else {
        format!("{number}. {subtitle} - {title}")
    }
}

/// The rows, in the skin's colours and a font the size Winamp's was.
fn list(app: &mut Deck, view: &mut View, rows: &[Row], height: u32) {
    let style = view.skin.playlist.clone();
    let rgb = |color: [u8; 3]| Color32::from_rgb(color[0], color[1], color[2]);
    let area = list_area(height);
    view.fill(
        area.x,
        area.y,
        area.width,
        area.height,
        rgb(style.normal_background),
    );

    let visible = rows_visible(height);
    let most = rows.len().saturating_sub(visible);
    // The wheel, over the list.
    // `contains_pointer`, not `hovered`: the rows drawn on top of the list
    // would take the hover and the wheel with it.
    let hovered = view
        .interact(area, "playlist-list", Sense::hover())
        .contains_pointer();
    if hovered {
        let row_points = layout::PLAYLIST_TRACK_HEIGHT as f32 * view.unit;
        let (lines, points, pages) = view.ui.ctx().input(|input| {
            input
                .events
                .iter()
                .fold((0.0, 0.0, 0.0), |sum, event| match event {
                    egui::Event::MouseWheel { unit, delta, .. } => match unit {
                        // One detent is one event however many lines the
                        // system says it is worth; a free-spinning wheel's
                        // fractions still add up.
                        egui::MouseWheelUnit::Line => {
                            let notch = if delta.y.abs() >= 1.0 {
                                delta.y.signum()
                            } else {
                                delta.y
                            };
                            (sum.0 + notch, sum.1, sum.2)
                        }
                        egui::MouseWheelUnit::Point => (sum.0, sum.1 + delta.y, sum.2),
                        egui::MouseWheelUnit::Page => (sum.0, sum.1, sum.2 + delta.y),
                    },
                    _ => sum,
                })
        });
        app.state.playlist_wheel += rows_for_wheel(lines, points, pages, row_points, visible);
        let rows_moved = app.state.playlist_wheel.trunc();
        if rows_moved != 0.0 {
            app.state.playlist_wheel -= rows_moved;
            let scroll = app.state.playlist_scroll as i64 + rows_moved as i64;
            app.state.playlist_scroll = scroll.clamp(0, most as i64) as usize;
        }
    }
    // A new song, or a new queue, comes into view; between them the list stays as scrolled.
    let playing = rows.iter().position(|row| row.current);
    if let Some(at) = playing
        && app.state.followed != Some((at, rows.len()))
    {
        app.state.followed = Some((at, rows.len()));
        let scroll = &mut app.state.playlist_scroll;
        if !(*scroll..*scroll + visible).contains(&at) {
            *scroll = at.saturating_sub(visible / 3);
        }
    }
    app.state.playlist_scroll = app.state.playlist_scroll.min(most);
    let scroll = app.state.playlist_scroll;

    let ctx = view.ui.ctx().clone();
    let clip = view.rect(area).intersect(view.ui.clip_rect());
    let painter = view.ui.painter().with_clip_rect(clip);
    let pad = 3;
    for (offset, row) in rows.iter().skip(scroll).take(visible).enumerate() {
        let line = Area::new(
            area.x,
            area.y + offset as u32 * layout::PLAYLIST_TRACK_HEIGHT,
            area.width,
            layout::PLAYLIST_TRACK_HEIGHT,
        );
        let rect = view.rect(line);
        let response = view.ui.interact(
            rect,
            egui::Id::unique(("classic-playlist-row", scroll + offset)),
            Sense::click(),
        );
        if response.clicked() {
            let adding = view.ui.ctx().input(|input| input.modifiers.command);
            // Selection is by row, not by song: the same song can sit in
            // the list more than once and one click means one row.
            let index = scroll + offset;
            let selection = &mut app.state.playlist_selection;
            if adding {
                if !selection.remove(&index) {
                    selection.insert(index);
                }
            } else {
                selection.clear();
                selection.insert(index);
            }
        }
        if response.double_clicked() {
            app.actions.push(Action::PlayRow(scroll + offset));
        }
        if app.state.playlist_selection.contains(&(scroll + offset)) {
            painter.rect_filled(rect, 0.0, rgb(style.selected_background));
        }
        let color = rgb(if row.current {
            style.current
        } else {
            style.normal
        });
        let text = &mut app.state.playlist_text;
        let duration = clock(row.duration_ms);
        let duration_width = text.width(&duration).ceil() as u32;
        let title_room = line.width.saturating_sub(3 * pad + duration_width);
        let title = text.fitted(&label(scroll + offset + 1, &row.subtitle, &row.title), title_room as f32);
        let duration_line = text.line(&ctx, &duration);
        let duration_at = Area::new(
            line.x + line.width - pad - duration_line.width,
            line.y + (line.height.saturating_sub(duration_line.height)) / 2,
            duration_line.width,
            duration_line.height,
        );
        painter.image(
            duration_line.texture.id(),
            view.rect(duration_at),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            color,
        );
        let title_line = text.line(&ctx, &title);
        // A title that reads right to left hugs the right edge of its room,
        // the way every other view places one, rather than starting at the
        // left and leaving the gap a left-to-right title fills. The row's
        // direction is the title's own: the number and a Latin artist in
        // front of an Arabic or Hebrew title must not place it on the left.
        let title_at = Area::new(
            title_x(line.x, pad, title_room, title_line.width, &row.title),
            line.y + (line.height.saturating_sub(title_line.height)) / 2,
            title_line.width.min(title_room),
            title_line.height,
        );
        let uv_right = title_at.width as f32 / title_line.width.max(1) as f32;
        painter.image(
            title_line.texture.id(),
            view.rect(title_at),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(uv_right, 1.0)),
            color,
        );
    }
}

/// How many rows a frame's wheel moves the list, positive downwards. A
/// notch scrolls three rows, the Windows default Winamp's list followed;
/// a trackpad's points scroll a row per row's height; a page is the rows
/// in view. egui's deltas are positive when the content moves down, which
/// is scrolling up.
fn rows_for_wheel(lines: f32, points: f32, pages: f32, row_points: f32, visible: usize) -> f32 {
    -(lines * 3.0 + points / row_points + pages * visible as f32)
}

/// Where a row's title starts: against the right edge of its room when the
/// title reads right to left, at the left otherwise. The number and the
/// artist in front of the title do not decide this; the title does.
fn title_x(x: u32, pad: u32, room: u32, drawn: u32, title: &str) -> u32 {
    if crate::bidi::rtl_base(title) {
        x + pad + room - drawn.min(room)
    } else {
        x + pad
    }
}

/// The handle in the right-hand tiles, dragged to scroll.
fn scrollbar(app: &mut Deck, view: &mut View, rows: usize, height: u32) {
    let visible = rows_visible(height);
    let most = rows.saturating_sub(visible);
    let top = layout::PLAYLIST_TITLE_HEIGHT;
    let travel = height
        .saturating_sub(layout::PLAYLIST_TITLE_HEIGHT + layout::PLAYLIST_BOTTOM_HEIGHT)
        .saturating_sub(layout::PLAYLIST_SCROLL_HANDLE_HEIGHT);
    let fraction = if most == 0 {
        0.0
    } else {
        app.state.playlist_scroll as f32 / most as f32
    };
    let y = top + (fraction * travel as f32).round() as u32;
    let handle = Area::new(
        layout::PLAYLIST_SCROLL_X,
        y,
        8,
        layout::PLAYLIST_SCROLL_HANDLE_HEIGHT,
    );
    let response = view.interact(handle, "playlist-scroll", Sense::click_and_drag());
    if response.dragged()
        && most > 0
        && let Some(pos) = response.interact_pointer_pos()
    {
        let pointer = (pos.y - view.origin.y) / view.unit
            - top as f32
            - layout::PLAYLIST_SCROLL_HANDLE_HEIGHT as f32 / 2.0;
        let fraction = (pointer / travel as f32).clamp(0.0, 1.0);
        app.state.playlist_scroll = (fraction * most as f32).round() as usize;
    }
    let sprite = if response.dragged() || response.is_pointer_button_down_on() {
        sprites::PLAYLIST_SCROLL_HANDLE_PRESSED
    } else {
        sprites::PLAYLIST_SCROLL_HANDLE
    };
    view.sprite(sprite, handle);
}

/// The corner that stretches the list, a tile row at a time.
fn grip(app: &mut Deck, view: &mut View, height: u32) {
    let corner = Area::new(
        layout::WINDOW_WIDTH - layout::PLAYLIST_GRIP,
        height - layout::PLAYLIST_GRIP,
        layout::PLAYLIST_GRIP,
        layout::PLAYLIST_GRIP,
    );
    let response = view
        .interact(corner, "playlist-grip", Sense::drag())
        .on_hover_cursor(egui::CursorIcon::ResizeVertical);
    if response.dragged() {
        app.state.playlist_resize += response.drag_delta().y / view.unit;
        let step = layout::PLAYLIST_RESIZE_STEP as f32;
        let steps = (app.state.playlist_resize / step).trunc();
        if steps != 0.0 {
            app.state.playlist_resize -= steps * step;
            let wanted = (height as i64 + steps as i64 * step as i64).clamp(
                layout::PLAYLIST_MIN_HEIGHT as i64,
                layout::PLAYLIST_MAX_HEIGHT as i64,
            ) as u32;
            if wanted != height {
                app.settings.playlist_height = wanted;
            }
        }
    }
    if response.drag_stopped() {
        app.state.playlist_resize = 0.0;
    }
}

/// The selected songs' time over the queue's total, as Winamp's list
/// showed them, and the song's own time where Winamp kept it, in the
/// skin's small font.
fn times(app: &Deck, view: &mut View, now: Option<&NowPlaying>, rows: &[Row], height: u32) {
    let bottom = height - layout::PLAYLIST_BOTTOM_HEIGHT;
    let total: u32 = rows.iter().map(|row| row.duration_ms).sum();
    let selected: u32 = rows
        .iter()
        .enumerate()
        .filter(|(index, _)| app.state.playlist_selection.contains(index))
        .map(|(_, row)| row.duration_ms)
        .sum();
    let running = format!(
        "{}/{}",
        clock(selected),
        clock(total)
    );
    let (x, dy) = layout::PLAYLIST_RUNNING_TIME;
    view.text(
        &running,
        Area::new(x, bottom + dy, 5 * running.len() as u32, 6),
    );
    if let Some(now) = now {
        let (x, dy) = layout::PLAYLIST_TRACK_TIME;
        let elapsed = clock(now.position_ms);
        view.text(
            &elapsed,
            Area::new(x, bottom + dy, 5 * elapsed.len() as u32, 6),
        );
    }
}

/// The menus along the bottom, with what the app can do of them.
fn menus(app: &mut Deck, view: &mut View, rows: &[Row], height: u32) {
    let bottom = height - layout::PLAYLIST_BOTTOM_HEIGHT;
    let unit = view.unit;
    for (name, x) in layout::PLAYLIST_MENUS {
        let area = Area::new(x, bottom + 8, 22, 18);
        let button = view.interact(area, &format!("playlist-menu-{name}"), Sense::click());
        super::menu(
            egui::Popup::menu(&button),
            view.skin,
            unit,
            |ui| match name {
                "add" => add_menu(app, ui),
                "rem" => rem_menu(app, ui, rows),
                "sel" => sel_menu(app, ui, rows),
                "misc" => misc_menu(app, ui, rows),
                _ => list_menu(app, ui, rows),
            },
        );
    }
}

/// Where songs come from: the big window's search, or the liked songs.
fn add_menu(app: &mut Deck, ui: &mut egui::Ui) {
    if ui.button(tr!("classic-search")).clicked() {
        app.actions.push(Action::Search);
    }
    if ui.button(tr!("nav-liked-songs")).clicked() {
        app.actions.push(Action::Liked);
    }
}

fn rem_menu(app: &mut Deck, ui: &mut egui::Ui, rows: &[Row]) {
    let mut picked: Vec<usize> = app.state.playlist_selection.iter().copied().filter(|row| *row < rows.len()).collect();
    picked.sort_unstable();
    if ui.add_enabled(!picked.is_empty(), egui::Button::new(tr!("classic-remove-selected"))).clicked() {
        // The rows below move up: the same places would name other songs.
        app.state.playlist_selection.clear();
        app.actions.push(Action::RemoveRows(picked));
    }
    if ui.add_enabled(!rows.is_empty(), egui::Button::new(tr!("classic-remove-all"))).clicked() {
        app.state.playlist_selection.clear();
        app.actions.push(Action::ClearQueue);
    }
}

fn sel_menu(app: &mut Deck, ui: &mut egui::Ui, rows: &[Row]) {
    let selection = &mut app.state.playlist_selection;
    if ui.button(tr!("classic-select-all")).clicked() {
        selection.extend(0..rows.len());
    }
    if ui.button(tr!("classic-select-none")).clicked() {
        selection.clear();
    }
    if ui.button(tr!("classic-select-invert")).clicked() {
        *selection = (0..rows.len()).filter(|row| !selection.contains(row)).collect();
    }
}

/// The pages of the first song picked, or of the one playing.
fn misc_menu(app: &mut Deck, ui: &mut egui::Ui, rows: &[Row]) {
    let picked = app.state.playlist_selection.iter().min().and_then(|row| rows.get(*row));
    let row = picked.or_else(|| rows.iter().find(|row| row.current));
    let album = row.and_then(|row| row.album.clone());
    let artist = row.and_then(|row| row.artist.clone());
    if ui.add_enabled(album.is_some(), egui::Button::new(tr!("classic-go-album"))).clicked()
        && let Some(album) = album
    {
        app.actions.push(Action::Album(album));
    }
    if ui.add_enabled(artist.is_some(), egui::Button::new(tr!("classic-go-artist"))).clicked()
        && let Some(artist) = artist
    {
        app.actions.push(Action::Artist(artist));
    }
}

/// The playlists there are to play, and the queue kept as a new one.
fn list_menu(app: &mut Deck, ui: &mut egui::Ui, rows: &[Row]) {
    ui.menu_button(tr!("classic-play-list"), |ui| {
        egui::ScrollArea::vertical().max_height(super::menu_limit(ui)).show(ui, |ui| {
            if app.playlists.is_empty() {
                ui.add_enabled(false, egui::Button::new(tr!("classic-no-lists")));
            }
            for (index, name) in app.playlists.iter().enumerate() {
                if ui.button(name).clicked() {
                    app.actions.push(Action::PlayPlaylist(index));
                    ui.close();
                }
            }
        });
    });
    if ui.add_enabled(!rows.is_empty(), egui::Button::new(tr!("classic-save-list"))).clicked() {
        app.actions.push(Action::SaveQueue);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_numbered_the_way_winamp_did() {
        assert_eq!(label(1, "Bonobo", "Rosewood"), "1. Bonobo - Rosewood");
        assert_eq!(label(12, "", "Episode 12"), "12. Episode 12");
    }

    #[test]
    fn a_notch_scrolls_three_rows_as_windows_did() {
        assert_eq!(rows_for_wheel(-1.0, 0.0, 0.0, 20.0, 8), 3.0);
        assert_eq!(rows_for_wheel(2.0, 0.0, 0.0, 20.0, 8), -6.0);
        assert_eq!(rows_for_wheel(0.0, -40.0, 0.0, 20.0, 8), 2.0);
        assert_eq!(rows_for_wheel(0.0, 0.0, -1.0, 20.0, 8), 8.0);
    }

    #[test]
    fn the_list_holds_whole_rows_only() {
        assert_eq!(rows_visible(116), 4);
        assert_eq!(rows_visible(174), 8);
        assert_eq!(list_area(174), Area::new(12, 20, 243, 116));
    }

    /// A title that reads right to left goes against the right edge even
    /// when the number and the artist in front of it read left to right.
    #[test]
    fn a_right_to_left_title_is_placed_by_its_own_direction() {
        let title = "\u{644}\u{64a}\u{644} \u{637}\u{648}\u{64a}\u{644}";
        let label = format!("3. Kasia & Noa - {title}");
        assert!(
            !crate::bidi::rtl_base(&label),
            "the label reads left to right"
        );
        assert!(crate::bidi::rtl_base(title));
        assert_eq!(title_x(10, 4, 100, 60, title), 10 + 4 + 100 - 60);
        assert_eq!(title_x(10, 4, 100, 60, "Tel Aviv Nights"), 14);
        // A title wider than its room starts at the room's left edge.
        assert_eq!(title_x(10, 4, 100, 160, title), 14);
    }
}
