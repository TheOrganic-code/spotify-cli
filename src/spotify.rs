//! The Spotify side. Runs in its own task, owns the client, and answers
//! commands from the UI so the render loop never blocks on the network.

use crate::model::{Art, DeviceView, PlaybackView, PlaylistView, Repeat, TrackView};
use anyhow::{anyhow, Result};
use rspotify::{
    model::{PlayableItem, RepeatState},
    prelude::*,
    AuthCodePkceSpotify, ClientError,
};
use tokio::sync::mpsc;

/// Everything the UI can ask Spotify to do.
#[derive(Debug, Clone)]
pub enum Command {
    Refresh,
    PlayPause,
    Next,
    Prev,
    Seek(i64),
    Volume(u8),
    Shuffle(bool),
    CycleRepeat,
    LoadPlaylists,
    LoadPlaylistTracks(String),
    LoadLiked,
    PlayTrack(String),
    PlayPlaylist(String),
    ToggleLike(String),
    LoadDevices,
    TransferDevice(String),
    Tick,
}

/// Everything Spotify reports back.
#[derive(Debug, Clone)]
pub enum Event {
    Playback(Option<PlaybackView>),
    Playlists(Vec<PlaylistView>),
    Tracks {
        key: String,
        items: Vec<TrackView>,
    },
    Devices(Vec<DeviceView>),
    Art(Art),
    Liked(Vec<String>),
    Status(String),
    Error(String),
}

pub fn spawn(
    client: AuthCodePkceSpotify,
    rx: mpsc::UnboundedReceiver<Command>,
    tx: mpsc::Sender<Event>,
) {
    tokio::spawn(async move {
        let mut worker = Worker {
            client,
            tx,
            cache: Default::default(),
            liked: Default::default(),
        };
        worker.run(rx).await;
    });
}

struct Worker {
    client: AuthCodePkceSpotify,
    tx: mpsc::Sender<Event>,
    cache: std::collections::HashMap<String, Vec<TrackView>>,
    liked: std::collections::HashSet<String>,
}

impl Worker {
    async fn run(&mut self, mut rx: mpsc::UnboundedReceiver<Command>) {
        // Prime the UI with whatever is already loaded.
        self.refresh().await;
        self.load_playlists().await;
        self.load_devices().await;

        while let Some(cmd) = rx.recv().await {
            match cmd {
                Command::Tick | Command::Refresh => self.refresh().await,
                Command::PlayPause => self.play_pause().await,
                Command::Next => self.simple(self.client.next_track(None).await).await,
                Command::Prev => self.simple(self.client.previous_track(None).await).await,
                Command::Seek(ms) => {
                    let d = chrono::Duration::milliseconds(ms.max(0));
                    self.simple(self.client.seek_track(d, None).await).await
                }
                Command::Volume(pct) => {
                    self.simple(self.client.volume(pct, None).await).await
                }
                Command::Shuffle(on) => {
                    self.simple(self.client.shuffle(on, None).await).await
                }
                Command::CycleRepeat => self.cycle_repeat().await,
                Command::LoadPlaylists => self.load_playlists().await,
                Command::LoadPlaylistTracks(id) => self.load_playlist_tracks(&id).await,
                Command::LoadLiked => self.load_liked().await,
                Command::PlayTrack(id) => self.play_track(&id).await,
                Command::PlayPlaylist(id) => self.play_playlist(&id).await,
                Command::ToggleLike(id) => self.toggle_like(&id).await,
                Command::LoadDevices => self.load_devices().await,
                Command::TransferDevice(id) => {
                    self.simple(self.client.transfer_playback(&id, Some(true)).await).await
                }
            }
        }
    }

    async fn emit(&self, ev: Event) {
        let _ = self.tx.send(ev).await;
    }

    async fn status(&self, msg: impl Into<String>) {
        self.emit(Event::Status(msg.into())).await;
    }

    async fn error(&self, err: anyhow::Error) {
        self.emit(Event::Error(friendly(&err))).await;
    }

    async fn simple(&mut self, res: Result<(), ClientError>) {
        match res {
            Ok(()) => self.refresh().await,
            // Wrap (rather than stringify) so `friendly` can still downcast.
            Err(e) => self.error(anyhow::Error::new(e)).await,
        }
    }

    /// Pull the full player state in one request and push it to the UI.
    async fn refresh(&mut self) {
        let res = self
            .client
            .current_playback(None, Some(&[rspotify::model::AdditionalType::Track][..]))
            .await;

        match res {
            Ok(Some(pb)) => {
                let (track, artist, album, cover, duration) = match &pb.item {
                    Some(PlayableItem::Track(t)) => (
                        t.name.clone(),
                        t.artists.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", "),
                        t.album.name.clone(),
                        t.album.images.first().map(|i| i.url.clone()),
                        t.duration.num_milliseconds(),
                    ),
                    Some(PlayableItem::Episode(e)) => (
                        e.name.clone(),
                        "Podcast".to_string(),
                        e.show.name.clone(),
                        e.images.first().map(|i| i.url.clone()),
                        e.duration.num_milliseconds(),
                    ),
                    _ => ("Nothing playing".into(), String::new(), String::new(), None, 0),
                };

                let id = match pb.item.as_ref().and_then(|i| i.id()) {
                    Some(id) => id.id().to_string(),
                    None => String::new(),
                };

                let view = PlaybackView {
                    id: id.clone(),
                    is_playing: pb.is_playing,
                    progress_ms: pb.progress.map(|p| p.num_milliseconds()).unwrap_or(0),
                    duration_ms: duration,
                    track,
                    artist,
                    album,
                    shuffle: pb.shuffle_state,
                    repeat: match pb.repeat_state {
                        RepeatState::Track => Repeat::Track,
                        RepeatState::Context => Repeat::Context,
                        RepeatState::Off => Repeat::Off,
                    },
                    volume: None,
                    device: Some(pb.device.name.clone()),
                };

                if !id.is_empty() {
                    self.sync_like_state(&id).await;
                }
                self.emit(Event::Playback(Some(view))).await;

                if let Some(url) = cover {
                    if let Some(art) = self.fetch_art(&url).await {
                        self.emit(Event::Art(art)).await;
                    }
                }
            }
            Ok(None) => {
                self.emit(Event::Playback(None)).await;
            }
            Err(e) => {
                // A device-less account is normal; don't scream about it.
                if matches!(e, ClientError::Http(_)) {
                    self.emit(Event::Playback(None)).await;
                } else {
                    self.error(e.into()).await;
                }
            }
        }
    }

    async fn sync_like_state(&mut self, id: &str) {
        if let Ok(tid) = rspotify::model::TrackId::from_id(id) {
            if let Ok(flags) = self.client.library_contains([rspotify::model::LibraryId::Track(tid)]).await {
                if flags.first().copied().unwrap_or(false) {
                    self.liked.insert(id.to_string());
                } else {
                    self.liked.remove(id);
                }
                let list: Vec<String> = self.liked.iter().cloned().collect();
                self.emit(Event::Liked(list)).await;
            }
        }
    }

    async fn play_pause(&mut self) {
        let res = self.client.current_playback(None, None::<&[rspotify::model::AdditionalType]>).await;
        match res {
            Ok(Some(pb)) if pb.is_playing => self.simple(self.client.pause_playback(None).await).await,
            Ok(_) => self.simple(self.client.resume_playback(None, None).await).await,
            Err(e) => self.error(e.into()).await,
        }
    }

    async fn cycle_repeat(&mut self) {
        let cur = self
            .client
            .current_playback(None, None::<&[rspotify::model::AdditionalType]>)
            .await
            .ok()
            .flatten()
            .map(|p| match p.repeat_state {
                RepeatState::Track => Repeat::Track,
                RepeatState::Context => Repeat::Context,
                RepeatState::Off => Repeat::Off,
            })
            .unwrap_or_default();

        let next = cur.next();
        let state = match next {
            Repeat::Off => RepeatState::Off,
            Repeat::Track => RepeatState::Track,
            Repeat::Context => RepeatState::Context,
        };
        self.simple(self.client.repeat(state, None).await).await;
    }

    async fn load_playlists(&mut self) {
        let mut items = Vec::new();
        let res = self.client.current_user_playlists_manual(Some(50), Some(0)).await;
        match res {
            Ok(page) => {
                for p in page.items {
                    items.push(PlaylistView {
                        id: p.id.id().to_string(),
                        name: p.name,
                        count: p.items.total,
                    });
                }
                self.emit(Event::Playlists(items)).await;
            }
            Err(e) => self.error(e.into()).await,
        }
    }

    async fn load_playlist_tracks(&mut self, id: &str) {
        if let Some(hit) = self.cache.get(id) {
            let items = hit.clone();
            self.emit(Event::Tracks { key: format!("playlist:{id}"), items }).await;
            return;
        }

        let pid = match rspotify::model::PlaylistId::from_id(id) {
            Ok(p) => p,
            Err(_) => {
                self.error(anyhow!("invalid playlist id")).await;
                return;
            }
        };

        self.status("Loading playlist…").await;
        match self.client.playlist_items_manual(pid, None, None, Some(100), Some(0)).await {
            Ok(page) => {
                let items: Vec<TrackView> = page
                    .items
                    .into_iter()
                    .filter_map(|pi| match pi.item {
                        Some(PlayableItem::Track(t)) => Some(TrackView {
                            id: t.id.as_ref().map(|i| i.id().to_string()).unwrap_or_default(),
                            name: t.name,
                            artist: t.artists.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", "),
                            duration_ms: t.duration.num_milliseconds(),
                        }),
                        _ => None,
                    })
                    .collect();
                self.cache.insert(id.to_string(), items.clone());
                self.emit(Event::Tracks { key: format!("playlist:{id}"), items }).await;
            }
            Err(e) => self.error(e.into()).await,
        }
    }

    async fn load_liked(&mut self) {
        self.status("Loading liked songs…").await;
        match self.client.current_user_saved_tracks_manual(None, Some(100), Some(0)).await {
            Ok(page) => {
                let items: Vec<TrackView> = page
                    .items
                    .into_iter()
                    .map(|st| TrackView {
                        id: st.track.id.as_ref().map(|i| i.id().to_string()).unwrap_or_default(),
                        name: st.track.name,
                        artist: st.track.artists.iter().map(|a| a.name.clone()).collect::<Vec<_>>().join(", "),
                        duration_ms: st.track.duration.num_milliseconds(),
                    })
                    .collect();
                self.emit(Event::Tracks { key: "liked".into(), items }).await;
            }
            Err(e) => self.error(e.into()).await,
        }
    }

    async fn play_track(&mut self, id: &str) {
        if let Ok(tid) = rspotify::model::TrackId::from_id(id) {
            let uri = PlayableId::Track(tid);
            self.simple(self.client.start_uris_playback([uri], None, None, None).await).await;
        }
    }

    async fn play_playlist(&mut self, id: &str) {
        if let Ok(pid) = rspotify::model::PlaylistId::from_id(id) {
            let ctx = PlayContextId::Playlist(pid);
            self.simple(self.client.start_context_playback(ctx, None, None, None).await).await;
        }
    }

    async fn toggle_like(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        let tid = match rspotify::model::TrackId::from_id(id) {
            Ok(t) => t,
            Err(_) => return,
        };
        let lib = rspotify::model::LibraryId::Track(tid);

        let res = if self.liked.contains(id) {
            self.client.library_remove([lib]).await.map(|_| {
                self.liked.remove(id);
                "Removed from Liked Songs"
            })
        } else {
            self.client.library_add([lib]).await.map(|_| {
                self.liked.insert(id.to_string());
                "Saved to Liked Songs"
            })
        };

        match res {
            Ok(msg) => {
                let list: Vec<String> = self.liked.iter().cloned().collect();
                self.emit(Event::Liked(list)).await;
                self.status(msg).await;
            }
            Err(e) => self.error(e.into()).await,
        }
    }

    async fn load_devices(&mut self) {
        match self.client.device().await {
            Ok(devices) => {
                let views = devices
                    .into_iter()
                    .map(|d| DeviceView {
                        id: d.id.clone(),
                        name: d.name,
                        kind: format!("{:?}", d._type),
                        active: d.is_active,
                        volume: d.volume_percent,
                    })
                    .collect();
                self.emit(Event::Devices(views)).await;
            }
            Err(e) => self.error(e.into()).await,
        }
    }

    /// Download cover art and downscale it to a half-block-sized pixel grid.
    async fn fetch_art(&self, url: &str) -> Option<Art> {
        let bytes = reqwest::get(url).await.ok()?.bytes().await.ok()?;
        let img = image::load_from_memory(&bytes).ok()?;
        let (w, h) = (44u32, 44u32);
        let small = img.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgb8();
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let p = small.get_pixel(x, y);
                px.push((p[0], p[1], p[2]));
            }
        }
        Some(Art { w: w as usize, h: h as usize, px })
    }
}

fn friendly(err: &anyhow::Error) -> String {
    let text = err.to_string();
    if let Some(ClientError::Http(http)) = err.downcast_ref::<ClientError>() {
        return match http.as_ref() {
            rspotify::http::HttpError::StatusCode(resp) => match resp.status().as_u16() {
                401 => "Session expired — restart to log in again.".into(),
                403 => "Spotify refused: this needs Premium or a missing scope.".into(),
                404 => "No active device. Open Spotify on some device first.".into(),
                429 => "Rate limited by Spotify — give it a moment.".into(),
                c => format!("Spotify returned HTTP {c}."),
            },
            _ => text,
        };
    }
    text
}
