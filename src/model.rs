//! Plain view models shared between the Spotify worker and the UI.
//! Nothing here depends on `rspotify`, so rendering stays cheap and cloneable.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    Track,
    Context,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Repeat::Off => Repeat::Context,
            Repeat::Context => Repeat::Track,
            Repeat::Track => Repeat::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Repeat::Off => "off",
            Repeat::Track => "track",
            Repeat::Context => "all",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlaybackView {
    pub id: String,
    pub is_playing: bool,
    pub progress_ms: i64,
    pub duration_ms: i64,
    pub track: String,
    pub artist: String,
    pub album: String,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub volume: Option<u8>,
    pub device: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TrackView {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub duration_ms: i64,
}

#[derive(Clone, Debug)]
pub struct PlaylistView {
    pub id: String,
    pub name: String,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct DeviceView {
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    pub active: bool,
    pub volume: Option<u32>,
}

/// Album artwork decoded into a small RGB pixel grid, rendered with half-blocks.
#[derive(Clone, Debug, Default)]
pub struct Art {
    pub w: usize,
    pub h: usize,
    pub px: Vec<(u8, u8, u8)>,
}

impl Art {
    pub fn pixel(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let x = x.min(self.w.saturating_sub(1));
        let y = y.min(self.h.saturating_sub(1));
        self.px.get(y * self.w + x).copied().unwrap_or((10, 28, 18))
    }
}

pub fn fmt_ms(ms: i64) -> String {
    let total = (ms.max(0) / 1000) as u64;
    let (m, s) = (total / 60, total % 60);
    format!("{m}:{s:02}")
}

pub fn truncate(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    if max <= 1 {
        return "…".to_string();
    }
    let mut out: String = chars.into_iter().take(max - 1).collect();
    out.push('…');
    out
}
