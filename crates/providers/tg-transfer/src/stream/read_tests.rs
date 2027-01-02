//! Tests that `read` returns exact ranges from the VaeGram test client and that dropping a stream frees its seats.

use std::sync::Arc;

use futures_util::StreamExt;
use rmlx_telegram::lease::{Loads, Seat};
use rmlx_telegram::pool::Pool;
use rmlx_testkit::fixture_bytes;
use rmlx_types::{ByteStream, MsgRef, OptionValue, Profile, Settings, StreamError, Streamer};

use super::streamer;
use super::testing::{self, CHANNEL, Login, SIZE};

const AT: MsgRef = MsgRef { chat: CHANNEL, message: 7 };

fn streamer_for(pool: Arc<Pool>) -> Arc<dyn Streamer> {
    streamer(&testing::host(), Some(pool), Loads::default())
}

async fn collected(stream: &mut ByteStream) -> Vec<u8> {
    let mut got = Vec::new();
    while let Some(piece) = stream.next().await {
        got.extend_from_slice(&piece.unwrap());
    }
    got
}

#[tokio::test]
async fn a_range_read_returns_exactly_its_bytes() {
    let (pool, _) = testing::pool(Login { stream: 1, helper: 0 });
    let fixture = fixture_bytes(SIZE);
    let mut stream = streamer_for(pool).read(AT, 1000..5000, Profile::Playback).await.unwrap();
    assert_eq!(collected(&mut stream).await, &fixture[1000..5000]);
}

#[tokio::test]
async fn a_three_byte_range_at_the_files_end_returns_the_last_three() {
    let (pool, _) = testing::pool(Login { stream: 1, helper: 0 });
    let fixture = fixture_bytes(SIZE);
    let end = SIZE as u64;
    let mut stream = streamer_for(pool).read(AT, end - 3..end, Profile::Playback).await.unwrap();
    assert_eq!(collected(&mut stream).await, &fixture[SIZE - 3..]);
}

#[tokio::test]
async fn a_range_past_the_end_is_cut_at_the_size() {
    let (pool, _) = testing::pool(Login { stream: 1, helper: 0 });
    let fixture = fixture_bytes(SIZE);
    let mut stream =
        streamer_for(pool).read(AT, (SIZE - 10) as u64..(SIZE + 1000) as u64, Profile::Playback).await.unwrap();
    assert_eq!(collected(&mut stream).await, &fixture[SIZE - 10..]);
}

#[tokio::test]
async fn the_whole_file_in_bulk_is_the_file() {
    let (pool, _) = testing::pool(Login { stream: 1, helper: 0 });
    let fixture = fixture_bytes(SIZE);
    let mut stream = streamer_for(pool).read(AT, 0..SIZE as u64, Profile::Bulk).await.unwrap();
    assert_eq!(collected(&mut stream).await, fixture);
}

#[tokio::test]
async fn dropping_the_stream_frees_the_seat_at_once() {
    struct PerClient(i64);
    impl Settings for PerClient {
        fn get(&self, key: &str) -> Option<OptionValue> {
            (key == "STREAM_PER_CLIENT").then_some(OptionValue::Int(self.0))
        }
    }
    let (pool, _) = testing::pool(Login { stream: 1, helper: 0 });
    let loads = Loads::default();
    let host = testing::host_with(Arc::new(PerClient(1)));
    let streamer = streamer(&host, Some(pool), loads.clone());
    let mut stream = streamer.read(AT, 0..SIZE as u64, Profile::Playback).await.unwrap();
    assert!(!stream.next().await.unwrap().unwrap().is_empty());
    assert!(matches!(streamer.read(AT, 0..10, Profile::Playback).await, Err(StreamError::NoClient)));
    drop(stream);
    assert_eq!(loads.load(Seat::StreamBot(0)), 0);
    let second = streamer.read(AT, 1000..2000, Profile::Playback).await;
    assert!(second.is_ok());
}
