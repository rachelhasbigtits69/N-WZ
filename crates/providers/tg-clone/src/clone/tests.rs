//! Tests of the cloner against `FakeCourier`: batching, albums, protected content, filters, posting rights, pacing and
//! reader authority.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_types::{
    Answer, AskError, Asker, ChatRef, CloneFilter, CloneKinds, OptionValue, Progress, Prompt, Settings, TaskCtx,
    TaskError, TaskId, TgReaders, TgTarget,
};
use vaegram::types::PeerRef;

use super::courier::testing::{Call, FakeCourier};
use super::dests;
use super::filter::Filter;
use super::message::{Kind, Msg};
use super::relay::{self, Tally};
use super::source::{self, Units};

const SOURCE: i64 = -100123;
const DEST: i64 = -100999;

struct NoSettings;
impl Settings for NoSettings {
    fn get(&self, _: &str) -> Option<OptionValue> {
        None
    }
}

struct NoAnswer;
#[async_trait]
impl Asker for NoAnswer {
    async fn ask(&self, _: TaskId, _: Prompt) -> Result<Answer, AskError> {
        Err(AskError::Timeout)
    }
}

fn ctx() -> TaskCtx {
    TaskCtx {
        id: TaskId(1),
        progress: Arc::new(Progress::default()),
        cancel: Default::default(),
        folder: "unused".into(),
        settings: Arc::new(NoSettings),
        asker: Arc::new(NoAnswer),
        files: Arc::new(rmlx_types::NoFiles),
        leech: None,
        media: None,
        prober: None,
        sessions: None,
    }
}

fn courier(msgs: Vec<Msg>) -> FakeCourier {
    FakeCourier::with(msgs)
}

async fn relay(
    courier: &FakeCourier,
    first: i32,
    last: i32,
    filter: &CloneFilter,
    forward: bool,
) -> (Tally, Vec<Call>) {
    let filter = Filter::new(filter).unwrap();
    let ctx = ctx();
    let mut units = Units::new(courier, PeerRef::Id(SOURCE), source::ids(first, last), &filter);
    let asked = u32::try_from(last - first + 1).unwrap_or(u32::MAX);
    let tally = relay::run(courier, &mut units, vec![ChatRef { chat: DEST, thread: None }], forward, asked, &ctx)
        .await
        .unwrap();
    (tally, courier.calls())
}

fn forwards(calls: &[Call]) -> Vec<Vec<i32>> {
    calls
        .iter()
        .filter_map(|c| match c {
            Call::Forward { ids, .. } => Some(ids.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn two_hundred_fifty_messages_forward_in_three_calls() {
    let msgs = (1..=250).map(|id| Msg::text(id, SOURCE, "m")).collect();
    let (tally, calls) = relay(&courier(msgs), 1, 250, &CloneFilter::default(), true).await;
    let batches = forwards(&calls);
    assert_eq!(batches.len(), 3, "{calls:?}");
    assert_eq!(batches[0], (1..=100).collect::<Vec<_>>());
    assert_eq!(batches[1], (101..=200).collect::<Vec<_>>());
    assert_eq!(batches[2], (201..=250).collect::<Vec<_>>());
    assert_eq!(tally.copied, 250);
}

#[tokio::test]
async fn an_album_is_one_unit_copied_as_one_group() {
    let album = (1..=3).map(|id| Msg { group: Some(7), ..Msg::text(id, SOURCE, "cap").kind(Kind::Photo) }).collect();
    let (tally, calls) = relay(&courier(album), 1, 3, &CloneFilter::default(), false).await;
    let sends: Vec<Call> = calls
        .into_iter()
        .filter(|c| matches!(c, Call::Copy { .. } | Call::CopyGroup { .. } | Call::Forward { .. }))
        .collect();
    assert_eq!(sends, vec![Call::CopyGroup { to: DEST, from: SOURCE, first: 1 }]);
    assert_eq!(tally.copied, 3);
}

#[tokio::test]
async fn a_protected_message_breaks_the_forward_batch() {
    let msgs = (1..=6)
        .map(|id| {
            let mut m = Msg::text(id, SOURCE, "m");
            if id == 4 {
                m.protected = true;
            }
            m
        })
        .collect();
    let (tally, calls) = relay(&courier(msgs), 1, 6, &CloneFilter::default(), true).await;
    let batches = forwards(&calls);
    assert_eq!(batches, vec![vec![1, 2, 3], vec![5, 6]]);
    assert_eq!(tally.restricted, vec![4]);
    assert_eq!(tally.copied, 5);
}

#[tokio::test]
async fn a_content_type_filter_drops_the_other_messages() {
    let doc = |id: i32| Msg::text(id, SOURCE, "").kind(Kind::Document).named("a.pdf");
    let vid = |id: i32| Msg::text(id, SOURCE, "").kind(Kind::Video).named("a.mp4");
    let msgs = vec![doc(1), vid(2), doc(3), vid(4)];
    let filter = CloneFilter { kinds: CloneKinds::Doc, ..CloneFilter::default() };
    let (tally, calls) = relay(&courier(msgs), 1, 4, &filter, false).await;
    let copies: Vec<i32> = calls
        .iter()
        .filter_map(|c| match c {
            Call::Copy { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(copies, vec![1, 3]);
    assert_eq!((tally.dropped, tally.fetched, tally.copied), (2, 4, 2));
}

#[tokio::test]
async fn a_chat_the_requester_cannot_post_in_is_refused_at_start() {
    let bot = FakeCourier { posters: vec![(DEST, 5)], ..FakeCourier::default() };
    let chat = |chat| TgTarget::Chat(ChatRef { chat, thread: None });
    let key = |error: TaskError| match error {
        TaskError::Failed { key, .. } => key,
        TaskError::Cancelled => "cancelled".into(),
    };
    assert_eq!(
        dests::check(&bot, &[chat(DEST)], Some(5), &[]).await.unwrap(),
        vec![ChatRef { chat: DEST, thread: None }]
    );
    let refused = dests::check(&bot, &[chat(DEST), chat(-100888)], Some(5), &[]).await.unwrap_err();
    assert_eq!(key(refused), "ul_dump.not_member");
    assert_eq!(key(dests::check(&bot, &[chat(DEST)], Some(6), &[]).await.unwrap_err()), "ul_dump.not_member");
    assert_eq!(key(dests::check(&bot, &[chat(DEST)], None, &[]).await.unwrap_err()), "ul_dump.not_member");
    assert!(dests::check(&bot, &[chat(-100888)], Some(6), &[chat(-100888)]).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn floods_slow_the_pace_and_clean_units_speed_it_up() {
    let flooding = |upto: i32| {
        let msgs = (1..=upto).map(|id| Msg::text(id, SOURCE, "m")).collect();
        FakeCourier { flood_once: std::sync::Mutex::new(vec![1, 2, 3]), ..FakeCourier::with(msgs) }
    };
    let (tally, _) = relay(&flooding(3), 1, 3, &CloneFilter::default(), false).await;
    assert_eq!((tally.floods, tally.pace_ms), (3, 750));
    let (tally, _) = relay(&flooding(40), 1, 40, &CloneFilter::default(), false).await;
    assert_eq!((tally.floods, tally.pace_ms, tally.copied), (3, 500, 40));
}

#[tokio::test]
async fn the_owners_session_reads_for_a_user_only_with_the_authority() {
    use super::reader::{Seat, allowed, pick};
    assert_eq!(allowed(TgReaders::default(), false), [false; 3]);
    assert_eq!(allowed(TgReaders { bot_session: true, ..TgReaders::default() }, true), [true, true, false]);
    let bot = courier(Vec::new());
    let session = courier(vec![Msg::text(7, SOURCE, "private")]);
    let seats = |user| [Seat { courier: &bot, allowed: true }, Seat { courier: &session, allowed: user }];
    let refused = pick(&seats(false), &PeerRef::Id(SOURCE), 7).await.err();
    assert!(matches!(refused, Some(TaskError::Failed { key, .. }) if key == "tg_clone.no_access"));
    assert!(session.calls().is_empty());
    assert!(pick(&seats(true), &PeerRef::Id(SOURCE), 7).await.is_ok());
}
