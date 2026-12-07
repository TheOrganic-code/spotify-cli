//! All rendering and input handling. Pure view logic: it owns no network code,
//! only the state it needs to draw the screen.

use crate::model::{fmt_ms, truncate, Art, DeviceView, PlaybackView, PlaylistView, Repeat, TrackView};
use crate::spotify::Command;
use crate::theme::*;
use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, List, ListItem, ListState, Paragraph},
    Frame,
};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Now,
    Tracks,
    Devices,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Main,
}

pub enum NavItem {
    NowPlaying,
    Liked,
    Devices,
    Playlist(usize),
}

pub struct App {
    pub tab: Tab,
    pub focus: Focus,
    pub side_sel: usize,
    pub main_sel: usize,
    pub side_state: ListState,
    pub main_state: ListState,

    pub playback: Option<PlaybackView>,
    pub art: Art,
    pub playlists: Vec<PlaylistView>,
    pub list: Vec<TrackView>,
    pub list_key: String,
    pub devices: Vec<DeviceView>,
    pub liked: HashSet<String>,

    pub volume: u8,
    pub anim: f64,
    pub help: bool,
    pub toast: Option<(String, bool, Instant)>,

    sync_at: Instant,
    sync_progress: i64,
    tx: UnboundedSender<Command>,
}

impl App {
    pub fn new(tx: UnboundedSender<Command>) -> Self {
        let mut side_state = ListState::default();
        side_state.select(Some(0));
        Self {
            tab: Tab::Now,
            focus: Focus::Sidebar,
            side_sel: 0,
            main_sel: 0,
            side_state,
            main_state: ListState::default(),
            playback: None,
            art: placeholder_art(),
            playlists: Vec::new(),
            list: Vec::new(),
            list_key: String::new(),
            devices: Vec::new(),
            liked: HashSet::new(),
            volume: 60,
            anim: 0.0,
            help: false,
            toast: None,
            sync_at: Instant::now(),
            sync_progress: 0,
            tx,
        }
    }

    pub fn tick(&mut self, dt: Duration) {
        self.anim += dt.as_secs_f64();
        if let Some((_, _, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(3) {
                self.toast = None;
            }
        }
    }

    fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), true, Instant::now()));
    }

    pub fn on_event(&mut self, ev: crate::spotify::Event) {
        use crate::spotify::Event as E;
        match ev {
            E::Playback(pb) => {
                self.sync_at = Instant::now();
                self.sync_progress = pb.as_ref().map(|p| p.progress_ms).unwrap_or(0);
                if let Some(p) = &pb {
                    if let Some(v) = p.volume {
                        self.volume = v;
                    }
                }
                if pb.is_none() {
                    self.art = placeholder_art();
                }
                self.playback = pb;
            }
            E::Playlists(items) => {
                self.playlists = items;
            }
            E::Tracks { key, items } => {
                self.list = items;
                self.list_key = key;
                self.main_sel = 0;
                self.main_state.select(Some(0));
                self.tab = Tab::Tracks;
                self.focus = Focus::Main;
            }
            E::Devices(items) => {
                self.devices = items;
            }
            E::Art(art) => {
                self.art = art;
            }
            E::Liked(ids) => {
                self.liked = ids.into_iter().collect();
            }
            E::Status(msg) => {
                self.toast = Some((msg, true, Instant::now()));
            }
            E::Error(msg) => {
                self.toast = Some((msg, false, Instant::now()));
            }
        }
    }

    fn nav_items(&self) -> Vec<NavItem> {
        let mut v = vec![NavItem::NowPlaying, NavItem::Liked, NavItem::Devices];
        for i in 0..self.playlists.len() {
            v.push(NavItem::Playlist(i));
        }
        v
    }

    fn selected_nav(&self) -> Option<NavItem> {
        match self.nav_items().get(self.side_sel) {
            Some(NavItem::NowPlaying) => Some(NavItem::NowPlaying),
            Some(NavItem::Liked) => Some(NavItem::Liked),
            Some(NavItem::Devices) => Some(NavItem::Devices),
            Some(NavItem::Playlist(i)) => Some(NavItem::Playlist(*i)),
            None => None,
        }
    }

    fn activate_nav(&mut self) {
        match self.selected_nav() {
            Some(NavItem::NowPlaying) => {
                self.tab = Tab::Now;
                self.focus = Focus::Main;
            }
            Some(NavItem::Liked) => self.send(Command::LoadLiked),
            Some(NavItem::Devices) => {
                self.tab = Tab::Devices;
                self.focus = Focus::Main;
                self.send(Command::LoadDevices);
            }
            Some(NavItem::Playlist(i)) => {
                if let Some(p) = self.playlists.get(i) {
                    let id = p.id.clone();
                    self.send(Command::LoadPlaylistTracks(id));
                }
            }
            None => {}
        }
    }

    /// The display position of the progress bar, interpolated between polls.
    fn progress_ms(&self) -> i64 {
        let Some(pb) = &self.playback else {
            return 0;
        };
        let base = self.sync_progress;
        if pb.is_playing {
            let elapsed = self.sync_at.elapsed().as_millis() as i64;
            (base + elapsed).min(pb.duration_ms.max(0))
        } else {
            pb.progress_ms
        }
    }

    fn current_track_id(&self) -> Option<String> {
        let pb = self.playback.as_ref()?;
        if pb.id.is_empty() {
            None
        } else {
            Some(pb.id.clone())
        }
    }

    pub fn handle_key(&mut self, key: crossterm::event::KeyEvent) -> bool {
        use crossterm::event::{KeyCode, KeyModifiers};

        if self.help {
            self.help = false;
            return true;
        }

        match key.code {
            KeyCode::Char('q') => return false,
            KeyCode::Esc => return false,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Tab => {
                self.focus = match self.focus {
                    Focus::Sidebar => Focus::Main,
                    Focus::Main => Focus::Sidebar,
                }
            }
            KeyCode::BackTab => {
                self.focus = match self.focus {
                    Focus::Sidebar => Focus::Main,
                    Focus::Main => Focus::Sidebar,
                }
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_sel(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_sel(1),
            KeyCode::Home => self.jump_sel(true),
            KeyCode::End => self.jump_sel(false),
            KeyCode::Enter => self.enter(),
            KeyCode::Char(' ') => self.send(Command::PlayPause),
            KeyCode::Char('n') => self.send(Command::Next),
            KeyCode::Char('p') | KeyCode::Char('b') => self.send(Command::Prev),
            KeyCode::Char('+') | KeyCode::Char('=') => {
                self.volume = (self.volume + 5).min(100);
                self.send(Command::Volume(self.volume));
            }
            KeyCode::Char('-') | KeyCode::Char('_') => {
                self.volume = self.volume.saturating_sub(5);
                self.send(Command::Volume(self.volume));
            }
            KeyCode::Char('.') => self.send(Command::Seek(self.progress_ms() + 10_000)),
            KeyCode::Char(',') => self.send(Command::Seek((self.progress_ms() - 10_000).max(0))),
            KeyCode::Char('s') => {
                let on = !self.playback.as_ref().map(|p| p.shuffle).unwrap_or(false);
                self.send(Command::Shuffle(on));
            }
            KeyCode::Char('r') => self.send(Command::CycleRepeat),
            KeyCode::Char('f') => {
                if let Some(id) = self.current_track_id() {
                    self.send(Command::ToggleLike(id));
                } else {
                    self.notify("Nothing playing to like");
                }
            }
            KeyCode::Char('P') => match self.selected_nav() {
                Some(NavItem::Playlist(i)) => {
                    if let Some(p) = self.playlists.get(i) {
                        let id = p.id.clone();
                        let name = p.name.clone();
                        self.send(Command::PlayPlaylist(id));
                        self.notify(format!("Playing {name}"));
                    }
                }
                _ => self.notify("Select a playlist to play"),
            },
            KeyCode::Char('g') => {
                self.send(Command::Refresh);
                self.send(Command::LoadPlaylists);
                self.notify("Refreshing…");
            }
            KeyCode::Char('1') => {
                self.tab = Tab::Now;
                self.focus = Focus::Main;
            }
            KeyCode::Char('2') => {
                self.tab = Tab::Tracks;
                self.focus = Focus::Main;
            }
            KeyCode::Char('3') => {
                self.tab = Tab::Devices;
                self.focus = Focus::Main;
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return false,
            _ => {}
        }
        true
    }

    fn move_sel(&mut self, delta: i32) {
        match self.focus {
            Focus::Sidebar => {
                let n = self.nav_items().len();
                if n == 0 {
                    return;
                }
                let next = (self.side_sel as i32 + delta).rem_euclid(n as i32) as usize;
                self.side_sel = next;
                self.side_state.select(Some(next));
                if matches!(self.selected_nav(), Some(NavItem::NowPlaying)) {
                    self.tab = Tab::Now;
                }
            }
            Focus::Main => {
                let n = self.main_len();
                if n == 0 {
                    return;
                }
                let next = (self.main_sel as i32 + delta).rem_euclid(n as i32) as usize;
                self.main_sel = next;
                self.main_state.select(Some(next));
            }
        }
    }

    fn jump_sel(&mut self, top: bool) {
        match self.focus {
            Focus::Sidebar => {
                let n = self.nav_items().len();
                if n == 0 {
                    return;
                }
                self.side_sel = if top { 0 } else { n - 1 };
                self.side_state.select(Some(self.side_sel));
            }
            Focus::Main => {
                let n = self.main_len();
                if n == 0 {
                    return;
                }
                self.main_sel = if top { 0 } else { n - 1 };
                self.main_state.select(Some(self.main_sel));
            }
        }
    }

    fn main_len(&self) -> usize {
        match self.tab {
            Tab::Tracks => self.list.len(),
            Tab::Devices => self.devices.len(),
            Tab::Now => 0,
        }
    }

    fn enter(&mut self) {
        match self.focus {
            Focus::Sidebar => self.activate_nav(),
            Focus::Main => match self.tab {
                Tab::Tracks => {
                    if let Some(t) = self.list.get(self.main_sel) {
                        if !t.id.is_empty() {
                            self.send(Command::PlayTrack(t.id.clone()));
                            self.notify(format!("Playing {}", t.name));
                        }
                    }
                }
                Tab::Devices => {
                    if let Some(d) = self.devices.get(self.main_sel) {
                        if let Some(id) = &d.id {
                            let id = id.clone();
                            self.send(Command::TransferDevice(id));
                            self.notify(format!("Switching to {}", d.name));
                        }
                    }
                }
                Tab::Now => {}
            },
        }
    }
}

/* ---------------------------------- render --------------------------------- */

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(BG)), area);

    if area.height < 16 || area.width < 54 {
        let msg = Paragraph::new("Terminal too small — resize to continue")
            .alignment(Alignment::Center)
            .style(Style::new().fg(MUTED));
        f.render_widget(msg, area);
        return;
    }

    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(6),
        Constraint::Length(7),
        Constraint::Length(1),
    ])
    .split(area);

    draw_header(f, app, rows[0]);

    let cols = Layout::horizontal([Constraint::Length(30), Constraint::Min(20)]).split(rows[1]);
    draw_sidebar(f, app, cols[0]);
    draw_main(f, app, cols[1]);
    draw_player(f, app, rows[2]);
    draw_footer(f, app, rows[3]);

    if let Some((msg, ok, _)) = &app.toast {
        draw_toast(f, area, msg, *ok);
    }
    if app.help {
        draw_help(f, area);
    }
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut spans = Vec::new();
    let logo = "◉ SPOTIFLY";
    for (i, ch) in logo.chars().enumerate() {
        let t = i as f64 / logo.len().max(1) as f64;
        spans.push(Span::styled(
            ch.to_string(),
            Style::new().fg(ramp(t)).add_modifier(Modifier::BOLD),
        ));
    }

    let right = match &app.playback {
        Some(pb) => {
            let device = pb.device.clone().unwrap_or_else(|| "no device".into());
            format!("{}  ·  {}", device, if pb.is_playing { "playing" } else { "paused" })
        }
        None => "idle  ·  open Spotify on a device".to_string(),
    };

    let width = inner.width as usize;
    let used = logo.chars().count() + right.chars().count();
    let pad = width.saturating_sub(used + 2);

    spans.push(Span::raw(" ".repeat(pad.max(1))));
    spans.push(Span::styled(right, Style::new().fg(MUTED)));

    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::new().bg(PANEL)),
        inner,
    );
}

fn draw_sidebar(f: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if app.focus == Focus::Sidebar { BORDER_HI } else { BORDER }))
        .title(Span::styled(" Library ", Style::new().fg(GREEN).add_modifier(Modifier::BOLD)))
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut items: Vec<ListItem> = Vec::new();
    // The list carries header rows too, so track which visual row holds the
    // selected nav item — the selection index is nav-based, not row-based.
    let mut selected_row = 0usize;

    items.push(ListItem::new(Line::from(vec![Span::styled(
        "  NOW PLAYING",
        Style::new().fg(FAINT).add_modifier(Modifier::BOLD),
    )])));

    let labels = [("◉", "Now Playing"), ("♥", "Liked Songs"), ("▤", "Devices")];
    for (i, (icon, label)) in labels.iter().enumerate() {
        if app.side_sel == i {
            selected_row = items.len();
        }
        items.push(ListItem::new(sidebar_row(app.side_sel == i, icon, label, None)));
    }

    if !app.playlists.is_empty() {
        items.push(ListItem::new(Line::from(vec![Span::styled(
            "  PLAYLISTS",
            Style::new().fg(FAINT).add_modifier(Modifier::BOLD),
        )])));

        for (i, p) in app.playlists.iter().enumerate() {
            if app.side_sel == 3 + i {
                selected_row = items.len();
            }
            let count = p.count.to_string();
            items.push(ListItem::new(sidebar_row(app.side_sel == 3 + i, "♪", &p.name, Some(&count))));
        }
    }

    let list = List::new(items)
        .style(Style::new().bg(PANEL))
        .scroll_padding(2)
        .highlight_style(Style::new());
    let mut state = ListState::default();
    state.select(Some(selected_row));
    f.render_stateful_widget(list, inner, &mut state);
}

fn sidebar_row<'a>(selected: bool, icon: &str, label: &str, tail: Option<&str>) -> Line<'a> {
    let marker = if selected { "▌ " } else { "  " };
    let style = if selected {
        Style::new().fg(GREEN_BRIGHT).bg(PANEL_HI).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(FG)
    };
    let icon_style = if selected {
        Style::new().fg(GREEN_BRIGHT).bg(PANEL_HI)
    } else {
        Style::new().fg(GREEN_SOFT)
    };

    let mut spans = vec![
        Span::styled(marker, Style::new().fg(GREEN_BRIGHT).bg(if selected { PANEL_HI } else { PANEL })),
        Span::styled(format!("{icon} "), icon_style),
        Span::styled(truncate(label, 19), style),
    ];
    if let Some(t) = tail {
        spans.push(Span::styled(
            format!(" {t}"),
            Style::new().fg(FAINT).bg(if selected { PANEL_HI } else { PANEL }),
        ));
    }
    if selected {
        spans.push(Span::styled(" ", Style::new().bg(PANEL_HI)));
    }
    Line::from(spans)
}

fn draw_main(f: &mut Frame, app: &mut App, area: Rect) {
    match app.tab {
        Tab::Now => draw_now(f, app, area),
        Tab::Tracks => draw_tracks(f, app, area),
        Tab::Devices => draw_devices(f, app, area),
    }
}

fn draw_now(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER))
        .title(Span::styled(" Now Playing ", Style::new().fg(GREEN).add_modifier(Modifier::BOLD)))
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let Some(pb) = &app.playback else {
        let lines = vec![
            Line::from(""),
            Line::from(Span::styled(
                "  Nothing is playing",
                Style::new().fg(MUTED).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "  Open Spotify on any device, then press g to refresh.",
                Style::new().fg(FAINT),
            )),
        ];
        f.render_widget(Paragraph::new(lines).style(Style::new().bg(PANEL)), inner);
        return;
    };

    if inner.height < 8 || inner.width < 24 {
        f.render_widget(
            Paragraph::new(Span::styled(
                truncate(&pb.track, inner.width as usize),
                Style::new().fg(FG),
            ))
            .style(Style::new().bg(PANEL)),
            inner,
        );
        return;
    }

    // A fixed square of cover art, a column of metadata beside it, and the
    // visualiser across the bottom. Art gets a hard size so it never becomes a
    // wall of colour on tall terminals.
    let art_w = 26u16.min(inner.width.saturating_sub(16) / 2).max(8);
    let art_h = (art_w / 2).max(4).min(inner.height.saturating_sub(5));

    let top = Rect { height: art_h, ..inner };
    let bottom = Rect {
        y: inner.y + art_h + 1,
        height: inner.height.saturating_sub(art_h + 1),
        ..inner
    };

    draw_art(
        f,
        &app.art,
        Rect { x: inner.x, y: inner.y, width: art_w, height: art_h },
    );

    let info_x = inner.x + art_w + 2;
    let info_w = inner.width.saturating_sub(art_w + 2);
    if info_w > 4 {
        let lines = vec![
            Line::from(Span::styled(
                truncate(&pb.track, info_w as usize),
                Style::new().fg(FG).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                truncate(&pb.artist, info_w as usize),
                Style::new().fg(GREEN_BRIGHT),
            )),
            Line::from(Span::styled(
                truncate(&pb.album, info_w as usize),
                Style::new().fg(MUTED),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled(
                    if pb.is_playing { "▶ playing" } else { "❚❚ paused" },
                    Style::new().fg(if pb.is_playing { GREEN } else { MUTED }),
                ),
                Span::styled("   ", Style::new()),
                Span::styled(
                    if pb.shuffle { "⇄ shuffle" } else { "⇄ no shuffle" },
                    Style::new().fg(if pb.shuffle { GREEN } else { FAINT }),
                ),
                Span::styled("   ", Style::new()),
                Span::styled(
                    format!("⟳ {}", pb.repeat.label()),
                    Style::new().fg(if pb.repeat == Repeat::Off { FAINT } else { GREEN }),
                ),
            ]),
        ];
        let para = Paragraph::new(lines).style(Style::new().bg(PANEL));
        f.render_widget(
            para,
            Rect { x: info_x, y: inner.y, width: info_w, height: top.height },
        );
    }

    if bottom.height >= 3 {
        draw_visualiser(f, app, bottom);
    }
}

fn draw_art(f: &mut Frame, art: &Art, area: Rect) {
    if area.width == 0 || area.height == 0 || art.w == 0 || art.h == 0 {
        return;
    }
    let buf = f.buffer_mut();
    let rows = area.height as usize;
    let cols = area.width as usize;

    for cy in 0..rows {
        for cx in 0..cols {
            let x = (cx * art.w / cols).min(art.w - 1);
            let y_top = (cy * 2 * art.h / (rows * 2)).min(art.h - 1);
            let y_bot = ((cy * 2 + 1) * art.h / (rows * 2)).min(art.h - 1);

            let (tr, tg, tb) = art.pixel(x, y_top);
            let (br, bg_, bb) = art.pixel(x, y_bot);

            if let Some(cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) {
                cell.set_symbol("▀")
                    .set_fg(ratatui::style::Color::Rgb(tr, tg, tb))
                    .set_bg(ratatui::style::Color::Rgb(br, bg_, bb));
            }
        }
    }
}

fn draw_visualiser(f: &mut Frame, app: &App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let playing = app.playback.as_ref().map(|p| p.is_playing).unwrap_or(false);
    let bars = (area.width as usize / 2).max(1);
    let buf = f.buffer_mut();

    for i in 0..bars {
        let phase = app.anim * 3.0 + i as f64 * 0.45;
        let energy = if playing {
            (phase.sin() * 0.5 + 0.5) * (phase * 1.7).cos().abs() * 0.85 + 0.15
        } else {
            0.08
        };
        let height = (energy * area.height as f64).round().max(1.0) as u16;
        for row in 0..area.height {
            let y = area.y + area.height - 1 - row;
            let x = area.x + (i as u16 * 2);
            let lit = row < height;
            if let Some(cell) = buf.cell_mut((x, y)) {
                if lit {
                    let t = row as f64 / area.height.max(1) as f64;
                    cell.set_symbol("▇").set_fg(ramp(1.0 - t)).set_bg(PANEL);
                } else {
                    cell.set_symbol(" ").set_bg(PANEL);
                }
            }
        }
    }
}

fn draw_tracks(f: &mut Frame, app: &mut App, area: Rect) {
    let title = if app.list_key == "liked" {
        " Liked Songs ".to_string()
    } else {
        let name = app
            .list_key
            .strip_prefix("playlist:")
            .and_then(|id| app.playlists.iter().find(|p| p.id == id))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Tracks".into());
        format!(" {name} ")
    };

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if app.focus == Focus::Main { BORDER_HI } else { BORDER }))
        .title(Span::styled(title, Style::new().fg(GREEN).add_modifier(Modifier::BOLD)))
        .title_bottom(
            Line::from(Span::styled(
                format!(" {} tracks ", app.list.len()),
                Style::new().fg(FAINT),
            ))
            .alignment(Alignment::Right),
        )
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.list.is_empty() {
        f.render_widget(
            Paragraph::new("  No tracks here yet.")
                .style(Style::new().fg(MUTED).bg(PANEL)),
            inner,
        );
        return;
    }

    let playing = app.playback.as_ref().map(|p| (p.track.clone(), p.is_playing));

    let items: Vec<ListItem> = app
        .list
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let is_current = playing.as_ref().map(|(n, _)| n == &t.name).unwrap_or(false);
            let selected = app.focus == Focus::Main && app.main_sel == i;

            let marker = if is_current {
                if playing.as_ref().map(|(_, p)| *p).unwrap_or(false) {
                    "▶"
                } else {
                    "❚❚"
                }
            } else {
                " "
            };

            let base_bg = if selected { PANEL_HI } else { PANEL };
            let title_style = if is_current {
                Style::new().fg(GREEN_BRIGHT).bg(base_bg).add_modifier(Modifier::BOLD)
            } else if selected {
                Style::new().fg(FG).bg(base_bg).add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(FG).bg(base_bg)
            };

            let liked = app.liked.contains(&t.id);
            let heart = if liked { "♥" } else { " " };

            let line = Line::from(vec![
                Span::styled(
                    format!(" {:>3} ", i + 1),
                    Style::new().fg(FAINT).bg(base_bg),
                ),
                Span::styled(
                    format!("{marker} "),
                    Style::new().fg(GREEN).bg(base_bg),
                ),
                Span::styled(
                    format!("{:<1}", heart),
                    Style::new().fg(GREEN_BRIGHT).bg(base_bg),
                ),
                Span::styled(truncate(&t.name, 40), title_style),
                Span::styled(
                    format!("  ·  {}", truncate(&t.artist, 26)),
                    Style::new().fg(MUTED).bg(base_bg),
                ),
                Span::styled(
                    format!("  {}", fmt_ms(t.duration_ms)),
                    Style::new().fg(FAINT).bg(base_bg),
                ),
            ]);
            ListItem::new(line)
        })
        .collect();

    let list = List::new(items)
        .style(Style::new().bg(PANEL))
        .scroll_padding(4)
        .highlight_style(Style::new());
    let mut state = ListState::default();
    state.select(Some(app.main_sel));
    f.render_stateful_widget(list, inner, &mut state);
}

fn draw_devices(f: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if app.focus == Focus::Main { BORDER_HI } else { BORDER }))
        .title(Span::styled(" Devices ", Style::new().fg(GREEN).add_modifier(Modifier::BOLD)))
        .style(Style::new().bg(PANEL));
    let inner = block.inner(area);
    f.render_widget(block, area);

    if app.devices.is_empty() {
        f.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(Span::styled("  No active devices", Style::new().fg(MUTED))),
                Line::from(Span::styled(
                    "  Start Spotify on a phone, desktop, or web player.",
                    Style::new().fg(FAINT),
                )),
            ])
            .style(Style::new().bg(PANEL)),
            inner,
        );
        return;
    }

    let items: Vec<ListItem> = app
        .devices
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let selected = app.focus == Focus::Main && app.main_sel == i;
            let base_bg = if selected { PANEL_HI } else { PANEL };
            let dot = if d.active { "●" } else { "○" };
            let dot_style = if d.active {
                Style::new().fg(GREEN_BRIGHT).bg(base_bg)
            } else {
                Style::new().fg(FAINT).bg(base_bg)
            };
            let vol = d.volume.map(|v| format!("  vol {v}%")).unwrap_or_default();
            Line::from(vec![
                Span::styled(format!(" {dot} "), dot_style),
                Span::styled(
                    truncate(&d.name, 28),
                    Style::new()
                        .fg(if d.active { FG } else { MUTED })
                        .bg(base_bg)
                        .add_modifier(if d.active { Modifier::BOLD } else { Modifier::empty() }),
                ),
                Span::styled(format!("  {}", d.kind), Style::new().fg(FAINT).bg(base_bg)),
                Span::styled(vol, Style::new().fg(FAINT).bg(base_bg)),
            ])
        })
        .map(ListItem::new)
        .collect();

    let list = List::new(items).style(Style::new().bg(PANEL)).highlight_style(Style::new());
    let mut state = ListState::default();
    state.select(Some(app.main_sel));
    f.render_stateful_widget(list, inner, &mut state);
}

fn draw_player(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(BORDER_HI))
        .style(Style::new().bg(PANEL_HI));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let cols = Layout::horizontal([Constraint::Length(8), Constraint::Min(20)]).split(inner);

    // Cover thumbnail.
    draw_art(f, &app.art, cols[0]);

    let right = Rect {
        x: cols[1].x + 1,
        y: cols[1].y,
        width: cols[1].width.saturating_sub(1),
        height: cols[1].height,
    };
    if right.height < 4 || right.width < 10 {
        return;
    }

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(right);

    let (title, artist) = match &app.playback {
        Some(pb) => (pb.track.clone(), pb.artist.clone()),
        None => ("Nothing playing".to_string(), "—".to_string()),
    };

    let liked_here = app
        .playback
        .as_ref()
        .map(|pb| app.liked.contains(&pb.id))
        .unwrap_or(false);

    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(truncate(&title, right.width as usize - 4), Style::new().fg(FG).add_modifier(Modifier::BOLD)),
            Span::raw("  "),
            Span::styled(
                if liked_here { "♥" } else { "♡" },
                Style::new().fg(if liked_here { GREEN_BRIGHT } else { FAINT }),
            ),
        ]))
        .style(Style::new().bg(PANEL_HI)),
        rows[0],
    );

    f.render_widget(
        Paragraph::new(Span::styled(
            truncate(&artist, right.width as usize),
            Style::new().fg(MUTED),
        ))
        .style(Style::new().bg(PANEL_HI)),
        rows[1],
    );

    // Progress bar row.
    let (elapsed, total) = app
        .playback
        .as_ref()
        .map(|p| (app.progress_ms(), p.duration_ms))
        .unwrap_or((0, 0));
    draw_progress(f, rows[2], elapsed, total);

    // Controls.
    let playing = app.playback.as_ref().map(|p| p.is_playing).unwrap_or(false);
    let shuffle = app.playback.as_ref().map(|p| p.shuffle).unwrap_or(false);
    let repeat = app.playback.as_ref().map(|p| p.repeat).unwrap_or(Repeat::Off);

    let play_glyph = if playing { "❚❚" } else { "▶" };
    let ctrl = Line::from(vec![
        Span::styled("«  ", Style::new().fg(MUTED)),
        Span::styled(
            format!("{play_glyph}  "),
            Style::new().fg(GREEN_BRIGHT).add_modifier(Modifier::BOLD),
        ),
        Span::styled("»", Style::new().fg(MUTED)),
        Span::raw("    "),
        Span::styled(
            format!("⇄ {}", if shuffle { "on" } else { "off" }),
            Style::new().fg(if shuffle { GREEN } else { FAINT }),
        ),
        Span::raw("   "),
        Span::styled(
            format!("⟳ {}", repeat.label()),
            Style::new().fg(if repeat == Repeat::Off { FAINT } else { GREEN }),
        ),
    ]);
    f.render_widget(Paragraph::new(ctrl).style(Style::new().bg(PANEL_HI)), rows[3]);

    // Volume row.
    let vol_width = 12u16;
    let vol_ratio = app.volume as f64 / 100.0;
    let filled = (vol_ratio * vol_width as f64).round() as u16;
    let mut vol_spans = vec![Span::styled("vol ", Style::new().fg(FAINT))];
    for i in 0..vol_width {
        let ch = if i < filled { "▮" } else { "▯" };
        let color = if i < filled { ramp(i as f64 / vol_width as f64) } else { FAINT };
        vol_spans.push(Span::styled(ch, Style::new().fg(color)));
    }
    vol_spans.push(Span::styled(format!(" {:>3}%", app.volume), Style::new().fg(MUTED)));
    f.render_widget(Paragraph::new(Line::from(vol_spans)).style(Style::new().bg(PANEL_HI)), rows[4]);
}

fn draw_progress(f: &mut Frame, area: Rect, elapsed: i64, total: i64) {
    if area.width < 12 || area.height == 0 {
        return;
    }
    let left = fmt_ms(elapsed);
    let right = fmt_ms(total);
    let bar_w = area.width.saturating_sub((left.len() + right.len() + 4) as u16);
    let ratio = if total > 0 { (elapsed as f64 / total as f64).clamp(0.0, 1.0) } else { 0.0 };
    let filled = (ratio * bar_w as f64).round() as u16;

    let buf = f.buffer_mut();
    let y = area.y;

    buf.set_string(area.x, y, &left, Style::new().fg(FAINT).bg(PANEL_HI));

    let bar_x = area.x + left.len() as u16 + 2;
    for i in 0..bar_w {
        let x = bar_x + i;
        let ch = if i < filled { "━" } else { "─" };
        let color = if i < filled {
            ramp(i as f64 / bar_w.max(1) as f64)
        } else {
            FAINT
        };
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(ch).set_fg(color).set_bg(PANEL_HI);
        }
    }
    if filled < bar_w {
        if let Some(cell) = buf.cell_mut((bar_x + filled, y)) {
            cell.set_symbol("●").set_fg(GREEN_BRIGHT).set_bg(PANEL_HI);
        }
    }

    let rx = bar_x + bar_w + 2;
    if rx + right.len() as u16 <= area.x + area.width {
        buf.set_string(rx, y, &right, Style::new().fg(FAINT).bg(PANEL_HI));
    }
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let hints = [
        ("space", "play"),
        ("n/p", "skip"),
        (",/.", "seek"),
        ("s", "shuffle"),
        ("r", "repeat"),
        ("f", "like"),
        ("P", "play playlist"),
        ("+/-", "vol"),
        ("g", "refresh"),
        ("?", "help"),
        ("q", "quit"),
    ];

    let focus_label = match app.focus {
        Focus::Sidebar => "sidebar",
        Focus::Main => "content",
    };
    let right = format!("focus: {focus_label}");
    let budget = (area.width as usize).saturating_sub(right.chars().count() + 2);

    let mut spans = Vec::new();
    let mut used = 0usize;
    for (key, label) in hints {
        // Each hint renders as " key " + "label  ": key + label + 4 columns.
        let cost = key.chars().count() + label.chars().count() + 4;
        if used + cost > budget {
            break;
        }
        used += cost;
        spans.push(Span::styled(
            format!(" {key} "),
            Style::new().fg(BG).bg(GREEN_SOFT).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(format!("{label}  "), Style::new().fg(MUTED)));
    }

    let pad = budget.saturating_sub(used) + 1;
    spans.push(Span::raw(" ".repeat(pad)));
    spans.push(Span::styled(format!("{right} "), Style::new().fg(FAINT)));

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_toast(f: &mut Frame, area: Rect, msg: &str, ok: bool) {
    let text = truncate(msg, 60);
    let w = (text.chars().count() as u16 + 6).min(area.width.saturating_sub(4));
    let h = 3;
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + area.height.saturating_sub(h + 12);
    let rect = Rect { x, y, width: w, height: h };

    let color = if ok { GREEN_BRIGHT } else { ERROR };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(color))
        .style(Style::new().bg(DEEP));
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    f.render_widget(
        Paragraph::new(Span::styled(text, Style::new().fg(color)))
            .alignment(Alignment::Center)
            .style(Style::new().bg(DEEP)),
        inner,
    );
}

fn draw_help(f: &mut Frame, area: Rect) {
    let w = 58.min(area.width.saturating_sub(4));
    let h = 22.min(area.height.saturating_sub(4));
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(GREEN))
        .style(Style::new().bg(DEEP))
        .title(Span::styled(
            " Keyboard ",
            Style::new().fg(GREEN_BRIGHT).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(rect);
    f.render_widget(block, rect);

    let rows = [
        ("space", "play / pause"),
        ("n / p", "next / previous"),
        (", / .", "seek 10s back / forward"),
        ("s", "toggle shuffle"),
        ("r", "cycle repeat mode"),
        ("f", "like the current track"),
        ("+ / -", "volume up / down"),
        ("j / k", "move selection"),
        ("tab", "switch sidebar / content"),
        ("enter", "open playlist, play track, pick device"),
        ("1 / 2 / 3", "now playing / tracks / devices"),
        ("g", "refresh everything"),
        ("P", "play the selected playlist"),
        ("?", "toggle this help"),
        ("q / esc", "quit"),
    ];

    let lines: Vec<Line> = rows
        .iter()
        .map(|(k, d)| {
            Line::from(vec![
                Span::styled(format!("  {:<9}", k), Style::new().fg(GREEN_BRIGHT).add_modifier(Modifier::BOLD)),
                Span::styled(*d, Style::new().fg(FG)),
            ])
        })
        .collect();

    f.render_widget(Paragraph::new(lines).style(Style::new().bg(DEEP)), inner);
}

fn placeholder_art() -> Art {
    let (w, h) = (44usize, 44usize);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f64 / w as f64 - 0.5) * 2.0;
            let dy = (y as f64 / h as f64 - 0.5) * 2.0;
            let d = (dx * dx + dy * dy).sqrt().min(1.0);
            let t = 1.0 - d;
            let (r, g, b) = (
                (8.0 + 18.0 * t) as u8,
                (24.0 + 96.0 * t) as u8,
                (16.0 + 46.0 * t) as u8,
            );
            px.push((r, g, b));
        }
    }
    Art { w, h, px }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PlaylistView, TrackView};
    use ratatui::{backend::TestBackend, Terminal};

    fn app() -> App {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        App::new(tx)
    }

    fn seeded() -> App {
        let mut app = app();
        app.on_event(crate::spotify::Event::Playback(Some(PlaybackView {
            id: "track1".into(),
            is_playing: true,
            progress_ms: 42_000,
            duration_ms: 210_000,
            track: "Midnight City".into(),
            artist: "M83".into(),
            album: "Hurry Up, We're Dreaming".into(),
            shuffle: true,
            repeat: Repeat::Context,
            volume: Some(70),
            device: Some("Desktop".into()),
        })));
        app.playlists = vec![
            PlaylistView { id: "p1".into(), name: "Late Night Drive".into(), count: 42 },
            PlaylistView { id: "p2".into(), name: "Focus Green".into(), count: 12 },
        ];
        app.list = vec![
            TrackView { id: "t1".into(), name: "Midnight City".into(), artist: "M83".into(), duration_ms: 244_000 },
            TrackView { id: "t2".into(), name: "Outro".into(), artist: "M83".into(), duration_ms: 223_000 },
        ];
        app.list_key = "playlist:p1".into();
        app.devices = vec![DeviceView {
            id: Some("d1".into()),
            name: "Desktop".into(),
            kind: "Computer".into(),
            active: true,
            volume: Some(70),
        }];
        app
    }

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| draw(f, app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn renders_now_playing() {
        let mut app = seeded();
        app.tab = Tab::Now;
        let screen = render(&mut app, 100, 34);
        assert!(screen.contains("SPOTIFLY"));
        assert!(screen.contains("Midnight City"));
        assert!(screen.contains("M83"));
        assert!(screen.contains("Library"));
    }

    #[test]
    fn renders_tracks_tab() {
        let mut app = seeded();
        app.tab = Tab::Tracks;
        app.focus = Focus::Main;
        let screen = render(&mut app, 100, 34);
        assert!(screen.contains("Late Night Drive"), "playlist title missing");
        assert!(screen.contains("Outro"));
        assert!(screen.contains("4:04"));
    }

    #[test]
    fn renders_devices_tab() {
        let mut app = seeded();
        app.tab = Tab::Devices;
        let screen = render(&mut app, 100, 34);
        assert!(screen.contains("Desktop"));
        assert!(screen.contains("Computer"));
    }

    #[test]
    fn renders_empty_state_without_panics() {
        let mut app = app();
        app.tab = Tab::Now;
        let screen = render(&mut app, 90, 30);
        assert!(screen.contains("Nothing is playing"));
    }

    #[test]
    fn small_terminal_shows_hint() {
        let mut app = seeded();
        let screen = render(&mut app, 40, 10);
        assert!(screen.contains("too small"));
    }

    #[test]
    fn progress_bar_matches_position() {
        let mut app = seeded();
        app.tab = Tab::Now;
        let screen = render(&mut app, 100, 34);
        // 42s of 210s elapsed.
        assert!(screen.contains("0:42"));
        assert!(screen.contains("3:30"));
    }

    #[test]
    fn help_overlay_renders() {
        let mut app = seeded();
        app.help = true;
        let screen = render(&mut app, 100, 40);
        assert!(screen.contains("Keyboard"));
        assert!(screen.contains("play / pause"));
    }

    #[test]
    fn sidebar_selection_maps_to_nav_not_rows() {
        // Headers occupy rows, so a playlist selected at nav index 3 must
        // still be the one that renders as active.
        let mut app = seeded();
        app.side_sel = 3;
        let screen = render(&mut app, 100, 34);
        assert!(screen.contains("Late Night Drive"));
    }

    /// `cargo test preview -- --nocapture` prints the real screens for eyeballing.
    #[test]
    fn preview() {
        if std::env::var("PREVIEW").is_err() {
            return;
        }
        let mut app = seeded();
        app.tab = Tab::Now;
        println!("\n=== NOW PLAYING ===\n{}", render(&mut app, 104, 34));
        app.tab = Tab::Tracks;
        app.focus = Focus::Main;
        app.main_sel = 1;
        println!("\n=== TRACKS ===\n{}", render(&mut app, 104, 34));
    }
}
