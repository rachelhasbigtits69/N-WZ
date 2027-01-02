//! Tests of the upload loop: parts read from their original, refused files and chats, and album regrouping.

use std::sync::Arc;

use rmlx_telegram::lease::Loads;
use rmlx_testkit::Env;
use rmlx_types::{
    ChatRef, Destination, FileEntry, FileKind, FileSet, OptionValue, Part, Settings, TaskCtx, TaskError, TgTarget,
    UploadJob, Uploader,
};
use vaegram::RpcError;

use super::Leech;
use super::target::Settled;
use super::testing::{Call, FakeSender};

struct Values(&'static [(&'static str, bool)]);

impl Settings for Values {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| OptionValue::Bool(*v))
    }
}

fn leech(sender: FakeSender) -> (Leech, Arc<FakeSender>) {
    let sender = Arc::new(sender);
    let settings = Arc::new(Values(&[]));
    (
        Leech {
            sender: Some(Arc::clone(&sender) as _),
            settings,
            loads: Loads::default(),
            settled: Settled::default(),
        },
        sender,
    )
}

fn dest() -> Destination {
    Destination::Telegram { chat: Some(TgTarget::Chat(ChatRef { chat: -1001, thread: None })), copy: None, pm: None }
}

fn ctx(env: &Env, settings: &'static [(&'static str, bool)]) -> TaskCtx {
    TaskCtx { settings: Arc::new(Values(settings)), ..env.ctx() }
}

fn files(env: &Env, names: &[&str]) -> FileSet {
    names.iter().map(|name| env.file(name, 64).unwrap()).collect::<Vec<_>>().into()
}

fn sends(calls: &[Call]) -> Vec<(String, Vec<u8>)> {
    calls
        .iter()
        .filter_map(|c| match c {
            Call::Send { name, bytes, .. } => Some((name.clone(), bytes.clone())),
            _ => None,
        })
        .collect()
}

rmlx_testkit::uploader_contract!(|_| leech(FakeSender::default()).0, |env| (
    FileSet::from(vec![env.file("a.bin", 4 << 20).unwrap()]),
    dest()
));

#[tokio::test]
async fn parts_upload_from_their_original_and_no_part_file_is_written() {
    let env = Env::start().await.unwrap();
    let data: Vec<u8> = (0..5 << 20).map(|i: u32| (i % 251) as u8).collect();
    std::fs::write(env.folder().join("big.bin"), &data).unwrap();
    let ranges = [(0, 2 << 20), (2 << 20, 2 << 20), (4 << 20, 1 << 20)];
    let parts = ranges.iter().enumerate().map(|(i, &(offset, len))| FileEntry {
        part: Some(Part { source: "big.bin".into(), offset, len }),
        ..FileEntry::new(format!("big.bin.00{}", i + 1), len, FileKind::Other)
    });
    let (uploader, sender) = leech(FakeSender { watch: Some(env.folder()), ..FakeSender::default() });
    let job = UploadJob::owner(parts.collect::<Vec<_>>().into(), dest());
    let uploaded = uploader.upload(&job, &env.ctx()).await.unwrap();
    assert_eq!(uploaded.files.len(), 3);
    for (call, &(offset, len)) in sender.calls().iter().zip(&ranges) {
        let Call::Send { bytes, seen, .. } = call else { panic!("{call:?}") };
        assert_eq!(bytes[..], data[offset as usize..(offset + len) as usize]);
        assert_eq!(seen.iter().collect::<Vec<_>>(), ["big.bin"], "only the original is ever in the folder");
    }
    assert!(!env.folder().join("big.bin").exists(), "the original goes after its last part");
}

#[tokio::test]
async fn save_and_mediainfo_buttons_come_only_when_the_bot_turned_them_on() {
    let env = Env::start().await.unwrap();
    let both: &[(&str, bool)] = &[("SAVE_MSG", true), ("SHOW_MEDIAINFO", true)];
    for (bot, user, wanted) in
        [(&[][..], both, vec![]), (both, &[][..], vec!["save:copy"]), (both, both, vec!["minfo:go", "save:copy"])]
    {
        let (mut uploader, sender) = leech(FakeSender::default());
        uploader.settings = Arc::new(Values(bot));
        let job = UploadJob::owner(files(&env, &["a.bin"]), dest());
        uploader.upload(&job, &ctx(&env, user)).await.unwrap();
        let calls = sender.calls();
        let Call::Send { buttons, .. } = &calls[0] else { panic!("{calls:?}") };
        assert_eq!(buttons.iter().map(|(_, data)| *data).collect::<Vec<_>>(), wanted);
    }
}

#[tokio::test]
async fn a_refused_file_is_skipped_and_a_refused_chat_stops_the_upload() {
    let env = Env::start().await.unwrap();
    let refused = RpcError::new(400, "FILE_PARTS_INVALID", None);
    let (uploader, sender) = leech(FakeSender { refuse: vec![("b.bin".into(), refused)], ..FakeSender::default() });
    let job = UploadJob::owner(files(&env, &["d.bin", "b.bin", "a.bin", "c.bin"]), dest());
    let uploaded = uploader.upload(&job, &env.ctx()).await.unwrap();
    let names: Vec<_> = uploaded.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!((names, uploaded.corrupted, uploaded.file_count), (vec!["a.bin", "c.bin", "d.bin"], 1, 4));
    let replies: Vec<_> = sender
        .calls()
        .iter()
        .filter_map(|c| if let Call::Send { reply, .. } = c { Some(*reply) } else { None })
        .collect();
    assert_eq!(replies, [None, Some(1), Some(2)], "each file replies to the last one sent");

    let gone = RpcError::new(400, "CHANNEL_PRIVATE", None);
    let (uploader, sender) = leech(FakeSender { refuse: vec![("a.bin".into(), gone)], ..FakeSender::default() });
    let job = UploadJob { keep_files: true, ..UploadJob::owner(files(&env, &["a.bin", "b.bin"]), dest()) };
    let failed = uploader.upload(&job, &env.ctx()).await.unwrap_err();
    assert!(matches!(&failed, TaskError::Failed { key, .. } if key == "ul_tg.refused"), "{failed:?}");
    assert!(sends(&sender.calls()).is_empty() && env.folder().join("b.bin").exists());
}

#[tokio::test]
async fn volumes_regroup_into_albums_of_ten_in_part_order() {
    let env = Env::start().await.unwrap();
    let names: Vec<String> = (1..=23).map(|i| format!("a.7z.{i:03}")).collect();
    let job = UploadJob::owner(files(&env, &names.iter().map(String::as_str).collect::<Vec<_>>()), dest());
    let (uploader, sender) = leech(FakeSender::default());
    let uploaded = uploader.upload(&job, &ctx(&env, &[("MEDIA_GROUP", true)])).await.unwrap();
    let calls = sender.calls();
    let albums: Vec<&Vec<i32>> =
        calls.iter().filter_map(|c| if let Call::Album { sent, .. } = c { Some(sent) } else { None }).collect();
    assert_eq!(albums.iter().map(|a| a.len()).collect::<Vec<_>>(), [10, 10, 3]);
    let deleted: usize = calls.iter().map(|c| if let Call::Delete { ids } = c { ids.len() } else { 0 }).sum();
    assert_eq!(deleted, 23);
    let messages: Vec<i64> = uploaded.files.iter().map(|f| f.message).collect();
    let in_albums: Vec<i64> = albums.into_iter().flatten().map(|&id| i64::from(id)).collect();
    assert_eq!(messages, in_albums);
    assert_eq!(uploaded.files[0].name, "a.7z.001");
}
