# ◉ Spotifly

A gorgeous, animated **Spotify terminal interface** in Rust — deep green palette, per-pixel album art rendered with half-blocks, a live equaliser, and a keyboard-first control scheme.

Built with [Ratatui](https://ratatui.rs) and [rspotify](https://github.com/ramsayleung/rspotify).

```
╭ Library ───────────────────╮╭ Now Playing ───────────────────────────────────────────╮
│  NOW PLAYING               ││▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀  Midnight City               │
│▌ ◉ Now Playing             ││▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀                              │
│  ♥ Liked Songs             ││▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀  M83                         │
│  ▤ Devices                 ││▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀  Hurry Up, We're Dreaming    │
│  PLAYLISTS                 ││▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀  ▶ playing  ⇄ shuffle  ⟳ all  │
│  ♪ Late Night Drive 42     ││▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀                              │
╰────────────────────────────╯╰────────────────────────────────────────────────────────╯
╭──────────────────────────────────────────────────────────────────────────────────────╮
│▀▀▀▀▀▀▀▀ Midnight City  ♥                                                             │
│▀▀▀▀▀▀▀▀ 0:42  ━━━━━━━━━━━━━━━━●──────────────────────────────────────────────  3:30  │
│▀▀▀▀▀▀▀▀ «  ❚❚  »    ⇄ on   ⟳ all                                                     │
╰──────────────────────────────────────────────────────────────────────────────────────╯
 space play   n/p skip   ,/. seek   s shuffle   r repeat   f like   P play playlist
```

## Install & run

```bash
cargo run --release
```

On first launch it walks you through creating a Spotify app and logs you in.

### One-time Spotify setup

1. Open the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard) and **Create app**.
2. Add this **Redirect URI** exactly:
   ```
   http://127.0.0.1:8899/callback
   ```
3. Copy the **Client ID** (no client secret needed — this uses PKCE).
4. Run the app and paste the Client ID when prompted. It opens your browser; approve and you're in.

The client ID is saved to `%APPDATA%\spotifly\config.json` (Linux/macOS: `~/.config/spotifly/`), and the OAuth token next to it, so logins persist and refresh silently.

> **Note:** playback control (play/pause, skip, seek, volume, shuffle, repeat, device transfer) requires **Spotify Premium**, per Spotify's API. Browsing playlists, liked songs and devices works on free accounts.

## Keys

| Key | Action |
| --- | --- |
| `space` | play / pause |
| `n` / `p` | next / previous track |
| `,` / `.` | seek back / forward 10s |
| `s` | toggle shuffle |
| `r` | cycle repeat (off → all → track) |
| `f` | like / unlike the current track |
| `+` / `-` | volume up / down |
| `j` / `k` or `↑` / `↓` | move selection |
| `enter` | open playlist · play track · switch device |
| `tab` | switch sidebar / content focus |
| `P` | play the highlighted playlist |
| `1` / `2` / `3` | now playing / tracks / devices |
| `g` | refresh everything |
| `?` | toggle help |
| `q` / `esc` | quit |

## Layout

```
src/
  main.rs      event loop, terminal setup/teardown
  auth.rs      PKCE OAuth, loopback callback server, token cache
  spotify.rs   Spotify worker task (network) speaking Command/Event over channels
  ui.rs        rendering + input handling
  model.rs     plain view models shared with the UI
  theme.rs     the green palette and gradients
```

The UI thread never touches the network: it sends `Command`s and drains `Event`s from a channel, so animation and input stay smooth even on a slow connection.

## Tests

```bash
cargo test
```

Rendering is covered by snapshot-style tests against `TestBackend`. To print the real screens for eyeballing:

```bash
# PowerShell
$env:PREVIEW="1"; cargo test preview -- --nocapture
```
