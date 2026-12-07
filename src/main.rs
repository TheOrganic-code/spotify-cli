//! Spotifly — a green, animated Spotify TUI.

mod auth;
mod model;
mod spotify;
mod theme;
mod ui;

use anyhow::Result;
use crossterm::{
    event::{self, Event as TermEvent, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::{
    io::{self, stdout},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const TICK: Duration = Duration::from_millis(33);
const POLL_SPOTIFY: Duration = Duration::from_millis(1200);

#[tokio::main]
async fn main() -> Result<()> {
    // Login (or silent token refresh) happens before the TUI takes the screen,
    // because it may need to print URLs and wait on the browser callback.
    let client = auth::authenticate().await?;

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (evt_tx, mut evt_rx) = mpsc::channel(256);
    spotify::spawn(client, cmd_rx, evt_tx);

    let mut terminal = setup_terminal()?;
    let result = run(&mut terminal, cmd_tx, &mut evt_rx).await;
    restore_terminal(&mut terminal)?;

    result
}

type Term = Terminal<CrosstermBackend<io::Stdout>>;

fn setup_terminal() -> Result<Term> {
    enable_raw_mode()?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen, crossterm::cursor::Hide)?;
    let terminal = Terminal::new(CrosstermBackend::new(out))?;
    Ok(terminal)
}

fn restore_terminal(terminal: &mut Term) -> Result<()> {
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, crossterm::cursor::Show)?;
    terminal.show_cursor()?;
    Ok(())
}

async fn run(
    terminal: &mut Term,
    cmd_tx: mpsc::UnboundedSender<spotify::Command>,
    evt_rx: &mut mpsc::Receiver<spotify::Event>,
) -> Result<()> {
    let mut app = ui::App::new(cmd_tx.clone());
    let mut last_tick = Instant::now();
    let mut last_poll = Instant::now();

    loop {
        // Drain everything Spotify has said since the last frame.
        while let Ok(ev) = evt_rx.try_recv() {
            app.on_event(ev);
        }

        terminal.draw(|f| ui::draw(f, &mut app))?;

        if event::poll(TICK)? {
            if let TermEvent::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press && !app.handle_key(key) {
                    break;
                }
            }
        }

        let now = Instant::now();
        app.tick(now - last_tick);
        last_tick = now;

        if last_poll.elapsed() >= POLL_SPOTIFY {
            let _ = cmd_tx.send(spotify::Command::Tick);
            last_poll = now;
        }
    }

    Ok(())
}
