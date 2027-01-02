//! Tests of stream tokens: reuse, expiry, base URLs, playlist deletion and neighbours.

use std::time::{Duration, UNIX_EPOCH};

use rmlx_store::Stream;
use rmlx_types::MsgRef;

use super::{Deleted, Mint, Neighbours, NewPlaylist};
use crate::core::tests::{OWNER, actor, setup, setup_with, start};

fn now() -> u64 {
    start().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn new_playlist(merged: bool) -> NewPlaylist {
    let items = (1..=3).map(|message| MsgRef { chat: -100, message }).collect();
    NewPlaylist { name: "Show".into(), items, merged, ..NewPlaylist::default() }
}

#[tokio::test]
async fn only_a_stored_unexpired_token_finds_its_message() {
    let s = setup().await;
    let message = MsgRef { chat: -100, message: 7 };
    let token = s.core.store_link(message).await.unwrap();
    assert_eq!(token.len(), 32);
    assert_eq!(s.core.stored_message(&token).await.unwrap(), Some(message));
    assert_eq!(s.core.stored_message("00000000000000000000000000000000").await.unwrap(), None);
    s.store.save(&Stream { token: "old".into(), message, expires: now(), poster: None, playlist: None }).await.unwrap();
    assert_eq!(s.core.stored_message("old").await.unwrap(), None);
}

#[tokio::test]
async fn a_plain_link_is_reused_and_a_ttl_link_is_not() {
    let s = setup().await;
    let owner = actor(OWNER);
    let message = MsgRef { chat: -100, message: 1 };
    let plain = s.core.stream_mint(&owner, None, message, Mint::default()).await.unwrap();
    assert_eq!(plain.len(), 22);
    assert_eq!(s.core.stream_mint(&owner, None, message, Mint::default()).await.unwrap(), plain);
    let ttl = Mint { expires: now() + 3600, ..Mint::default() };
    let first = s.core.stream_mint(&owner, None, message, ttl.clone()).await.unwrap();
    let second = s.core.stream_mint(&owner, None, message, ttl).await.unwrap();
    assert_ne!(first, second);
    assert_ne!(first, plain);
}

#[tokio::test]
async fn an_expired_token_resolves_to_nothing_and_is_gone() {
    let s = setup().await;
    let owner = actor(OWNER);
    let message = MsgRef { chat: -100, message: 1 };
    let mint = Mint { expires: now() + 60, ..Mint::default() };
    let token = s.core.stream_mint(&owner, None, message, mint).await.unwrap();
    s.clock.advance(Duration::from_secs(61));
    assert!(s.core.stream_resolve(&token).await.unwrap().is_none());
    assert!(s.store.load::<Stream>(&token).await.unwrap().is_none());
}

#[tokio::test]
async fn stream_link_uses_the_tunnel_and_stream_base() {
    let s = setup_with("BASE_URL = \"http://1.2.3.4:80/\"\nSTREAM_BASE_URL = \"https://dl.example.com\"").await;
    let message = MsgRef { chat: -100, message: 3 };
    fn token(url: &str) -> &str {
        url.rsplit('/').next().unwrap()
    }
    let (stream, dl) = s.core.stream_link(message).await.unwrap().unwrap();
    assert!(stream.starts_with("http://1.2.3.4:80/xstrm/"), "{stream}");
    assert!(dl.starts_with("https://dl.example.com/dl/"), "{dl}");
    assert_eq!(token(&stream), token(&dl));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tunnel_url.txt");
    std::fs::write(&path, "https://t.example.com").unwrap();
    s.core.tunnel().read(&path);
    let (stream, _) = s.core.stream_link(message).await.unwrap().unwrap();
    assert!(stream.starts_with("https://t.example.com/xstrm/"), "{stream}");
}

#[tokio::test]
async fn deleting_a_playlist_deletes_its_streams() {
    let s = setup().await;
    let owner = actor(OWNER);
    let (playlist, streams) = s.core.playlist_add(&owner, None, new_playlist(false)).await.unwrap();
    assert_eq!(streams.len(), 3);
    let gone = s.core.stream_delete(&owner, None, &playlist).await.unwrap();
    assert_eq!(gone, Deleted::Playlist { name: "Show".into(), merged: false, links: 3 });
    for token in &streams {
        assert!(s.core.stream_resolve(token).await.unwrap().is_none());
    }
    assert!(s.core.playlist(&playlist).await.unwrap().is_none());
}

#[tokio::test]
async fn neighbours_of_the_middle_item() {
    let s = setup().await;
    let owner = actor(OWNER);
    let (playlist, streams) = s.core.playlist_add(&owner, None, new_playlist(false)).await.unwrap();
    let middle = s.core.neighbours(&streams[1]).await.unwrap().unwrap();
    assert_eq!(
        middle,
        Neighbours {
            playlist,
            name: "Show".into(),
            index: 2,
            total: 3,
            prev: Some(streams[0].clone()),
            next: Some(streams[2].clone()),
        }
    );
    let (_, parts) = s.core.playlist_add(&owner, None, new_playlist(true)).await.unwrap();
    assert!(s.core.neighbours(&parts[1]).await.unwrap().is_none());
}
