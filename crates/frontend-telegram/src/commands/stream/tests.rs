//! Snapshot tests of `/stream`'s readiness, usage, minted and delete replies, and its permission refusals.

use std::sync::Arc;

use rmlx_engine::core::streams::NewPlaylist;
use rmlx_types::{ChatRef, MsgRef, Role};

use super::stream;
use crate::client::transport::{Document, Message, MessageRef, Sent};
use crate::testing::{CHAT, Harness, OWNER, call};
use crate::ui::render::Rendered;

const CONFIG: &str = "STREAM_TOKENS = [\"1:x\"]\nBASE_URL = \"https://x.example\"";
const CHANNEL: i64 = -100_1234;
const USER: i64 = 901;

fn media(chat: i64, id: i64, name: &str, mime: &str, size: u64, duration: u32) -> Message {
    let file = Document { name: Some(name.into()), mime: Some(mime.into()), size, duration };
    Message { file: Some(file), ..Message::new(MessageRef { chat: ChatRef { chat, thread: None }, id }, "") }
}

fn mask(text: &str) -> String {
    const MARKERS: [&str; 3] = ["/xstrm/", "/dl/", "/playlist/"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((at, marker)) =
        MARKERS.iter().filter_map(|marker| rest.find(marker).map(|at| (at, *marker))).min_by_key(|(at, _)| *at)
    {
        let tail = &rest[at + marker.len()..];
        let token: usize =
            tail.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').map(char::len_utf8).sum();
        out.push_str(&rest[..at + marker.len()]);
        out.push_str("<token>");
        rest = &rest[at + marker.len() + token..];
    }
    out.push_str(rest);
    out
}

async fn run(h: &Harness, args: &str, reply: Option<Message>) -> String {
    let mut call = call(h, OWNER, "stream", args).await;
    call.role = Some(Role::Owner);
    if let Some(reply) = reply {
        call.message.reply = Some(Box::new(reply));
    }
    stream(Arc::clone(&h.ctx), call).await.unwrap();
    let sent = h.fake.take();
    let [_, Sent::Edit { rendered, .. }] = &sent[..] else { panic!("a status message, then its edit") };
    mask(&rendered.to_string())
}

#[tokio::test]
async fn the_usage_card_and_each_readiness_message() {
    async fn ready(config: &str, args: &str) -> Rendered {
        let h = Harness::new(config).await;
        stream(Arc::clone(&h.ctx), call(&h, OWNER, "stream", args).await).await.unwrap();
        let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!("one reply") };
        rendered.clone()
    }
    insta::assert_snapshot!("stream_off", ready("DISABLE_STREAM = true", "").await);
    insta::assert_snapshot!("stream_no_clients", ready("BASE_URL = \"https://x.example\"", "").await);
    insta::assert_snapshot!("stream_no_base", ready("STREAM_TOKENS = [\"1:x\"]", "").await);
    insta::assert_snapshot!(
        "stream_usage",
        ready("STREAM_TOKENS = [\"1:x\"]\nBASE_URL = \"https://x.example\"", "").await
    );
}

#[tokio::test]
async fn the_minted_replies() {
    let h = Harness::new(CONFIG).await;
    let video = media(CHAT.chat, 3, "Movie.mkv", "video/x-matroska", 1536, 600);
    insta::assert_snapshot!("stream_one_video", run(&h, "", Some(video)).await);
    let pdf = media(CHAT.chat, 4, "Notes <draft>.pdf", "application/pdf", 2048, 0);
    insta::assert_snapshot!("stream_one_document", run(&h, "", Some(pdf)).await);
    for id in 1..=25 {
        h.fake.add_message(media(CHANNEL, id, &format!("File{id:02}.mkv"), "video/x-matroska", (1024 * id) as u64, 60));
    }
    insta::assert_snapshot!("stream_first_20", run(&h, "https://t.me/c/1234/1-25", None).await);
    insta::assert_snapshot!("stream_playlist", run(&h, "-pl My Show https://t.me/c/1234/1-3", None).await);
    for (id, duration) in [(101, 600), (102, 600), (103, 300)] {
        h.fake.add_message(media(
            CHANNEL,
            id,
            &format!("a.part{}.mkv", id - 100),
            "video/x-matroska",
            (512 * id) as u64,
            duration,
        ));
    }
    insta::assert_snapshot!("stream_merge", run(&h, "-m https://t.me/c/1234/101-103", None).await);
    for id in [201, 203] {
        h.fake.add_message(media(CHANNEL, id, &format!("b.part{}.mkv", id - 200), "video/x-matroska", 100, 60));
    }
    insta::assert_snapshot!("stream_merge_refused", run(&h, "-m https://t.me/c/1234/201-203", None).await);
}

#[tokio::test]
async fn a_user_cannot_mint_a_link_to_a_chat_they_cannot_see() {
    let h = Harness::new(CONFIG).await;
    let owner = h.actor(OWNER).await;
    h.ctx.core.authorize_chat(&owner, None, CHAT).await.unwrap();
    const VAULT: i64 = -100_9999;
    h.fake.add_message(media(VAULT, 5, "secret.mkv", "video/mp4", 100, 60));
    let command = "https://t.me/c/9999/5";
    let mut refused = call(&h, USER, "stream", command).await;
    refused.role = Some(Role::User);

    stream(Arc::clone(&h.ctx), refused).await.unwrap();
    let sent = h.fake.take();
    let [_, Sent::Edit { rendered, .. }] = &sent[..] else { panic!("a status message, then its edit") };
    assert!(rendered.text().starts_with("⧉ You can't stream from that chat"));
    assert!(!sent.iter().any(|sent| matches!(sent, Sent::Copy { .. })));

    h.fake.add_member(VAULT, USER);
    let mut member = call(&h, USER, "stream", command).await;
    member.role = Some(Role::User);
    stream(Arc::clone(&h.ctx), member).await.unwrap();
    let [_, Sent::Edit { rendered, .. }] = &h.fake.take()[..] else { panic!("a status message, then its edit") };
    assert!(rendered.to_string().contains("/xstrm/"));
}

#[tokio::test]
async fn a_users_delete_is_refused_and_a_sudo_users_removes_a_playlist_with_its_links() {
    let h = Harness::new(CONFIG).await;
    let owner = h.actor(OWNER).await;
    let new = NewPlaylist {
        name: "My Show".into(),
        items: vec![MsgRef { chat: CHANNEL, message: 1 }, MsgRef { chat: CHANNEL, message: 2 }],
        ..NewPlaylist::default()
    };
    let (token, items) = h.ctx.core.playlist_add(&owner, Some(CHAT), new).await.unwrap();

    let mut refused = call(&h, USER, "stream", &format!("-d https://x.example/playlist/{token}")).await;
    refused.role = Some(Role::User);
    stream(Arc::clone(&h.ctx), refused).await.unwrap();
    let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!("one refusal") };
    assert!(rendered.text().contains("Only the owner or a sudo user can do that."));
    assert!(h.ctx.core.playlist(&token).await.unwrap().is_some());
    for item in &items {
        assert!(h.ctx.core.stream_resolve(item).await.unwrap().is_some());
    }

    let mut sudo = call(&h, OWNER, "stream", &format!("-d https://x.example/playlist/{token}")).await;
    sudo.role = Some(Role::Owner);
    stream(Arc::clone(&h.ctx), sudo).await.unwrap();
    let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!("one reply") };
    insta::assert_snapshot!("stream_delete_playlist", rendered);
    assert!(h.ctx.core.playlist(&token).await.unwrap().is_none());
    for item in &items {
        assert!(h.ctx.core.stream_resolve(item).await.unwrap().is_none(), "404 after");
    }
}

#[tokio::test]
async fn the_delete_replies() {
    async fn run(h: &Harness, args: &str) -> String {
        let mut call = call(h, OWNER, "stream", args).await;
        call.role = Some(Role::Owner);
        stream(Arc::clone(&h.ctx), call).await.unwrap();
        let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!("one reply") };
        rendered.to_string()
    }
    let h = Harness::new(CONFIG).await;
    insta::assert_snapshot!("stream_delete_nothing", run(&h, "-d https://x.example/stream/deadbeef12").await);
    insta::assert_snapshot!("stream_delete_pass_link", run(&h, "-d").await);
}
