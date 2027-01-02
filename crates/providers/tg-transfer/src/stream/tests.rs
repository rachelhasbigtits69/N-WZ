//! Tests of `media` against the VaeGram test client: which bots read, and missing or basic-group messages being gone.

use std::sync::Arc;

use rmlx_telegram::lease::Loads;
use rmlx_telegram::pool::Pool;
use rmlx_types::{MsgRef, StreamError, Streamer};

use super::streamer;
use super::testing::{self, CHANNEL, Login, SIZE};

fn streamer_for(pool: Arc<Pool>) -> Arc<dyn Streamer> {
    streamer(&testing::host(), Some(pool), Loads::default())
}

#[tokio::test]
async fn the_stream_bot_reads_the_channel_message() {
    let (pool, _) = testing::pool(Login { stream: 1, helper: 0 });
    let found = streamer_for(pool).media(MsgRef { chat: CHANNEL, message: 7 }).await.unwrap();
    assert_eq!((found.name.as_str(), found.size, found.mime.as_str()), ("movie.mkv", SIZE as u64, "video/x-matroska"));
    assert!(!found.unique_id.is_empty());
    assert_eq!(found.duration, None);
}

#[tokio::test]
async fn a_missing_message_is_gone() {
    let (pool, _) = testing::pool(Login { stream: 1, helper: 0 });
    let error = streamer_for(pool).media(MsgRef { chat: CHANNEL, message: 8 }).await.unwrap_err();
    assert_eq!(error, StreamError::Gone);
}

#[tokio::test]
async fn without_stream_bots_a_helper_bot_reads_it() {
    let (pool, _) = testing::pool(Login { stream: 0, helper: 1 });
    let found = streamer_for(pool).media(MsgRef { chat: CHANNEL, message: 7 }).await.unwrap();
    assert_eq!((found.name.as_str(), found.size, found.mime.as_str()), ("movie.mkv", SIZE as u64, "video/x-matroska"));
}

#[tokio::test]
async fn without_stream_or_helper_bots_nothing_reads_it() {
    let (pool, _) = testing::pool(Login { stream: 0, helper: 0 });
    let error = streamer_for(pool).media(MsgRef { chat: CHANNEL, message: 7 }).await.unwrap_err();
    assert_eq!(error, StreamError::NoClient);
}

#[tokio::test]
async fn a_basic_group_message_is_gone_without_a_call() {
    let (pool, scripts) = testing::pool(Login { stream: 1, helper: 0 });
    let error = streamer_for(pool).media(MsgRef { chat: -5, message: 7 }).await.unwrap_err();
    assert_eq!(error, StreamError::Gone);
    for (_, script) in &scripts {
        assert!(script.calls().is_empty());
    }
}
