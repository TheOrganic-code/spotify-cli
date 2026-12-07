//! Spotify authentication: PKCE OAuth with a local loopback callback server,
//! plus a small config file so the client ID and token persist between runs.

use anyhow::{anyhow, Context, Result};
use rspotify::{prelude::*, scopes, AuthCodePkceSpotify, Config, Credentials, OAuth};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::PathBuf,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

pub const REDIRECT_PORT: u16 = 8899;
pub const REDIRECT_PATH: &str = "/callback";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub client_id: String,
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("spotifly")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn token_path() -> PathBuf {
    config_dir().join("token.json")
}

pub fn load_config() -> AppConfig {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_config(cfg: &AppConfig) -> Result<()> {
    std::fs::create_dir_all(config_dir()).context("creating config directory")?;
    std::fs::write(config_path(), serde_json::to_string_pretty(cfg)?)
        .context("writing config file")?;
    Ok(())
}

fn redirect_uri() -> String {
    format!("http://127.0.0.1:{REDIRECT_PORT}{REDIRECT_PATH}")
}

fn build_client(client_id: &str) -> AuthCodePkceSpotify {
    let creds = Credentials::new_pkce(client_id);
    let oauth = OAuth {
        redirect_uri: redirect_uri(),
        scopes: scopes!(
            "user-read-playback-state",
            "user-modify-playback-state",
            "user-read-currently-playing",
            "user-read-private",
            "user-read-email",
            "playlist-read-private",
            "playlist-read-collaborative",
            "user-library-read",
            "user-library-modify"
        ),
        ..Default::default()
    };
    let config = Config {
        token_cached: true,
        cache_path: token_path(),
        token_refreshing: true,
        ..Default::default()
    };
    AuthCodePkceSpotify::with_config(creds, oauth, config)
}

/// Resolve a ready-to-use client, running the browser login flow only when
/// there is no usable cached token. This must run before the TUI starts.
pub async fn authenticate() -> Result<AuthCodePkceSpotify> {
    let mut cfg = load_config();

    if cfg.client_id.trim().is_empty() {
        cfg.client_id = prompt_client_id()?;
        save_config(&cfg)?;
    }

    let client_id = cfg.client_id.trim().to_string();
    let mut client = build_client(&client_id);

    // Reuse a cached token when possible, refreshing it silently if expired.
    let cached: Option<rspotify::Token> = client.read_token_cache(true).await.unwrap_or(None);
    if let Some(token) = cached {
        let expired = token.is_expired();
        *client.token.lock().await.unwrap() = Some(token);
        if !expired {
            return Ok(client);
        }
        if client.refresh_token().await.is_ok() {
            return Ok(client);
        }
    }

    interact_login(&mut client).await?;
    Ok(client)
}

async fn interact_login(client: &mut AuthCodePkceSpotify) -> Result<()> {
    let url = client.get_authorize_url(None)?;

    println!();
    println!("  \x1b[92m◉ SPOTIFLY\x1b[0m — Spotify login required");
    println!();
    println!("  Open this URL to authorize:");
    println!("  \x1b[96m{url}\x1b[0m");
    let redirect = redirect_uri();
    println!();
    println!("  Waiting for the callback on \x1b[2m{redirect}\x1b[0m ...");
    println!(
        "  \x1b[2mMake sure this exact redirect URI is registered in your Spotify app settings.\x1b[0m"
    );
    println!();

    if webbrowser::open(&url).is_err() {
        println!("  \x1b[93mCould not open a browser automatically — paste the URL above.\x1b[0m");
    }

    let code = wait_for_callback(&client.oauth.state).await?;
    client
        .request_token(&code)
        .await
        .context("exchanging authorization code for a token")?;

    println!("  \x1b[92m✔ Authorized.\x1b[0m Starting Spotifly...\n");
    Ok(())
}

/// Receives the OAuth redirect, validates `state`, and answers with a styled page.
async fn wait_for_callback(expected_state: &str) -> Result<String> {
    let addr = format!("127.0.0.1:{REDIRECT_PORT}");
    let listener = TcpListener::bind(&addr).await.with_context(|| {
        format!("could not listen on {addr} (is another instance already running?)")
    })?;

    loop {
        let (mut socket, _) = listener.accept().await?;
        let mut buf = vec![0u8; 4096];
        let n = socket.read(&mut buf).await?;
        let request = String::from_utf8_lossy(&buf[..n]);

        let target = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/");

        let (page, code) = parse_callback(target, expected_state);
        let body = page.as_bytes();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(response.as_bytes()).await;
        let _ = socket.write_all(body).await;
        let _ = socket.flush().await;

        match code {
            Some(code) => return Ok(code),
            None => continue,
        }
    }
}

fn parse_callback(target: &str, expected_state: &str) -> (String, Option<String>) {
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    let mut code = None;
    let mut state = None;
    let mut error = None;

    for pair in query.split('&') {
        let (k, v) = match pair.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        let v = percent_decode(v);
        match k {
            "code" => code = Some(v),
            "state" => state = Some(v),
            "error" => error = Some(v),
            _ => {}
        }
    }

    if let Some(err) = error {
        return (landing_page("Authorization denied", &format!("Spotify said: {err}"), false), None);
    }
    if state.as_deref() != Some(expected_state) {
        return (
            landing_page("State mismatch", "The callback did not match this session. Close this tab and try again.", false),
            None,
        );
    }
    match code {
        Some(code) => (landing_page("You're in", "Authorization complete — head back to your terminal.", true), Some(code)),
        None => (landing_page("Missing code", "No authorization code was returned.", false), None),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn landing_page(title: &str, message: &str, ok: bool) -> String {
    let (accent, glyph) = if ok {
        ("#3cf082", "◉")
    } else {
        ("#ff6e6e", "✕")
    };
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Spotifly — {title}</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0; min-height: 100vh; display: grid; place-items: center;
    background: radial-gradient(circle at 30% 10%, #0d2b1c 0%, #050e0a 55%, #030806 100%);
    font-family: ui-monospace, "SF Mono", Menlo, Consolas, monospace;
    color: #d6f5e2; overflow: hidden;
  }}
  .halo {{
    position: fixed; inset: -40%; pointer-events: none;
    background: conic-gradient(from 0deg, transparent, {accent}22, transparent 40%);
    animation: spin 14s linear infinite; filter: blur(70px);
  }}
  @keyframes spin {{ to {{ transform: rotate(360deg); }} }}
  .card {{
    position: relative; padding: 3.2rem 3.6rem; text-align: center;
    border: 1px solid #1c4a32; border-radius: 22px;
    background: linear-gradient(160deg, rgba(13,40,26,.92), rgba(5,14,10,.96));
    box-shadow: 0 0 0 1px #0a1f14, 0 30px 90px -20px {accent}44;
    animation: rise .6s cubic-bezier(.2,.9,.25,1) both;
  }}
  @keyframes rise {{ from {{ opacity: 0; transform: translateY(14px) scale(.97); }} }}
  .glyph {{
    font-size: 3.4rem; line-height: 1; color: {accent};
    text-shadow: 0 0 28px {accent}99; animation: pulse 2.2s ease-in-out infinite;
  }}
  @keyframes pulse {{ 50% {{ opacity: .55; transform: scale(.96); }} }}
  h1 {{ margin: 1rem 0 .4rem; font-size: 1.35rem; letter-spacing: .16em; text-transform: uppercase; }}
  p {{ margin: 0; color: #7fa891; font-size: .92rem; }}
  .bar {{ margin-top: 1.6rem; height: 3px; border-radius: 99px; overflow: hidden; background: #0f2a1c; }}
  .bar span {{
    display: block; height: 100%; width: 40%;
    background: linear-gradient(90deg, transparent, {accent}, transparent);
    animation: sweep 1.8s ease-in-out infinite;
  }}
  @keyframes sweep {{ from {{ transform: translateX(-100%); }} to {{ transform: translateX(350%); }} }}
</style></head>
<body>
  <div class="halo"></div>
  <div class="card">
    <div class="glyph">{glyph}</div>
    <h1>{title}</h1>
    <p>{message}</p>
    <div class="bar"><span></span></div>
  </div>
</body></html>"#
    )
}

fn prompt_client_id() -> Result<String> {
    println!();
    println!("  \x1b[92m◉ SPOTIFLY\x1b[0m — first run setup");
    println!();
    println!("  Create a Spotify app at \x1b[96mhttps://developer.spotify.com/dashboard\x1b[0m");
    let redirect = redirect_uri();
    println!("  and add this redirect URI:  \x1b[93m{redirect}\x1b[0m");
    println!();
    print!("  Paste your Client ID: ");
    io::stdout().flush().ok();

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let id = input.trim().to_string();
    if id.is_empty() {
        return Err(anyhow!("no client ID provided"));
    }
    Ok(id)
}
