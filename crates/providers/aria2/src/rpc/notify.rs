//! aria2's WebSocket notifications. `listen`: passes each to a callback until the socket closes; `parse`: reads them.

use futures_util::StreamExt;
use serde::Deserialize;
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Start,
    Pause,
    Stop,
    Complete,
    Error,
    BtComplete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub gid: String,
    pub event: Event,
}

#[derive(Deserialize)]
struct Push {
    method: String,
    params: Vec<Gid>,
}

#[derive(Deserialize)]
struct Gid {
    gid: String,
}

pub(crate) async fn listen(port: u16, mut on_notice: impl FnMut(Notice)) -> Result<(), String> {
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/jsonrpc")).await.map_err(|e| e.to_string())?;
    while let Some(message) = socket.next().await {
        let Message::Text(text) = message.map_err(|e| e.to_string())? else { continue };
        for notice in parse(&text) {
            on_notice(notice);
        }
    }
    Ok(())
}

fn parse(text: &str) -> Vec<Notice> {
    let Ok(push) = serde_json::from_str::<Push>(text) else { return Vec::new() };
    let event = match push.method.strip_prefix("aria2.") {
        Some("onDownloadStart") => Event::Start,
        Some("onDownloadPause") => Event::Pause,
        Some("onDownloadStop") => Event::Stop,
        Some("onDownloadComplete") => Event::Complete,
        Some("onDownloadError") => Event::Error,
        Some("onBtDownloadComplete") => Event::BtComplete,
        _ => return Vec::new(),
    };
    push.params.into_iter().map(|g| Notice { gid: g.gid, event }).collect()
}
