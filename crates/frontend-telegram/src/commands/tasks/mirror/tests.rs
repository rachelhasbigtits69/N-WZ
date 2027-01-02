//! Tests task submission, refused gates, multi and bulk runs, NZB ids and uphoster hosts.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_engine::core::tasks::TaskMode;
use rmlx_engine::registry::Registry;
use rmlx_types::{
    Accept, Archive, ChatRef, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Origin, Provider, Secret,
    Source, TaskCtx, TaskError, TaskOptions, TaskSpec, UploadJob, Uploaded, Uploader,
};

use super::{
    MULTI_WAIT, Mode, Multi, Nzb, hydra, jd_mirror, leech, mirror, next, nzb_mirror, parsed, qb_mirror, spec, uphoster,
};
use crate::client::transport::{Callback, Document, Incoming, Message, MessageRef, Sent, User};
use crate::commands::tasks::clone::clone;
use crate::dispatch::handler::{Call, CommandFn};
use crate::dispatch::router::Router;
use crate::testing::{Harness, OWNER};
use crate::ui::render::{Action, ButtonStyle, Rendered};
use crate::ui::usage::send_usage;

fn mirror_mode() -> Mode {
    Mode::new(false, None, Nzb::Off, false)
}

const TOPIC: ChatRef = ChatRef { chat: -100, thread: Some(7) };
const MEMBER: i64 = 202;

#[derive(Debug)]
struct Idle(&'static str);

impl Provider for Idle {
    fn id(&self) -> &str {
        self.0
    }
}

#[async_trait]
impl Downloader for Idle {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }

    async fn download(&self, _: &DownloadJob, _: &TaskCtx) -> Result<Downloaded, TaskError> {
        std::future::pending().await
    }
}

#[async_trait]
impl Uploader for Idle {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }

    async fn upload(&self, _: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        std::future::pending().await
    }
}

async fn harness(config: &str) -> Harness {
    let (mut downloaders, mut uploaders) = (Registry::<dyn Downloader>::new([]), Registry::<dyn Uploader>::new([]));
    downloaders.register(Arc::new(Idle("idle")));
    downloaders.register(Arc::new(Idle("sabnzbd")));
    downloaders.register(Arc::new(Idle("qbittorrent")));
    for id in ["idle", "gofile", "pixeldrain"] {
        uploaders.register(Arc::new(Idle(id)));
    }
    Harness::with_providers(config, downloaders, uploaders).await
}

fn sent(from: i64, id: i64, text: &str, reply: Option<Message>) -> Message {
    let sender = Some(User { id: from, name: "u".into(), username: None, ..User::default() });
    Message { sender, reply: reply.map(Box::new), ..Message::new(MessageRef { chat: TOPIC, id }, text) }
}

async fn call(h: &Harness, message: Message) -> Call {
    let actor = h.actor(message.sender.as_ref().map_or(OWNER, |s| s.id)).await;
    Call { actor, role: None, message, name: "x", args: String::new(), tr: h.ctx.tr(actor.user).await }
}

async fn run(h: &Harness, command: CommandFn, message: Message) -> Vec<Sent> {
    command(Arc::clone(&h.ctx), call(h, message).await).await.unwrap();
    h.fake.take()
}

#[tokio::test]
async fn a_leech_in_a_topic_submits_its_spec() {
    let h = harness("").await;
    let link = sent(OWNER, 8, "https://a.b/f\nsecond line", None);
    let call = call(&h, sent(OWNER, 9, "/l -z pw\nignored", Some(link))).await;
    let expected = TaskSpec {
        owner: call.actor.user,
        origin: Origin::Telegram { chat: TOPIC, message: 9 },
        source: Source::Url(Secret::new("https://a.b/f")),
        engine: EngineHint::Auto,
        opts: TaskOptions { compress: Some(Archive { password: Some(Secret::new("pw")) }), ..TaskOptions::default() },
        dest: Destination::Telegram { chat: None, copy: None, pm: Some(OWNER) },
    };
    let args = parsed(&call.message, mirror_mode());
    assert_eq!(spec(&h.ctx, &call, mirror_mode(), &args, args.task(true).unwrap()).await.unwrap(), Some(expected));

    let actor = call.actor;
    leech(Arc::clone(&h.ctx), call).await.unwrap();
    assert_eq!(h.fake.take(), []);
    let tasks = h.ctx.core.list(&actor, Some(TOPIC), false).await.unwrap();
    let [task] = &tasks[..] else { panic!("{tasks:?}") };
    assert_eq!(task.origin, Origin::Telegram { chat: TOPIC, message: 9 });
    assert_eq!(task.mode, TaskMode::Leech);

    run(&h, mirror, sent(OWNER, 10, "/m https://a.b/g -n  two", None)).await;
    let tasks = h.ctx.core.list(&actor, Some(TOPIC), false).await.unwrap();
    let [_, task] = &tasks[..] else { panic!("{tasks:?}") };
    assert_eq!((task.mode, task.name.as_str()), (TaskMode::Mirror, " two"));
}

#[tokio::test]
async fn without_a_link_or_with_a_bad_flag_nothing_is_submitted() {
    let h = harness("").await;
    let tr = h.ctx.tr(h.actor(OWNER).await.user).await;
    let replied = |sent: &[Sent]| match sent {
        [Sent::Send { reply_to: Some(_), rendered, .. }] => rendered.clone(),
        other => panic!("{other:?}"),
    };
    let no_link = sent(OWNER, 9, "/m -z https://a.b/f", None);
    send_usage(&h.ctx, &no_link, &tr, "x").await.unwrap();
    let usage = replied(&h.fake.take());
    assert_eq!(replied(&run(&h, mirror, no_link).await), usage);
    let bad = Rendered::from("The value of -sp can't be used. Check it and send the command again.");
    assert_eq!(replied(&run(&h, leech, sent(OWNER, 9, "/l https://a.b/f -sp 2xg", None)).await), bad);
    assert!(h.ctx.core.list(&h.actor(OWNER).await, None, true).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_gate_is_answered() {
    let h = harness("AUTHORIZED_CHATS = \"-100\"\nUSER_MAX_TASKS = 1").await;
    assert_eq!(run(&h, mirror, sent(MEMBER, 9, "/m https://a.b/f", None)).await, []);
    let [Sent::Send { at, rendered, .. }] = &run(&h, mirror, sent(MEMBER, 10, "/m https://a.b/g", None)).await[..]
    else {
        panic!()
    };
    assert_eq!(at.chat, TOPIC);
    insta::assert_snapshot!("tasks_refused", rendered);
}

#[tokio::test(start_paused = true)]
async fn a_switched_off_multi_stops_a_multi_and_a_bulk() {
    const OFF: &str =
        "Starting several tasks at once (-i) is turned off on this bot. Send the command again without -i.";
    let h = harness("DISABLE_MULTI = true").await;
    let typed = run(&h, leech, sent(OWNER, 20, "/l -i 3", Some(links(&h)))).await;
    assert_eq!(texts(&typed), [OFF]);
    let lines = sent(
        OWNER,
        8,
        "https://a.b/1
https://a.b/2",
        None,
    );
    let mut out = run(&h, mirror, sent(OWNER, 21, "/m -b", Some(lines))).await;
    out.extend(settle(&h, 0).await);
    assert_eq!(texts(&out), ["/m https://a.b/1 -i 2", OFF]);
    assert_eq!(origins(&h).await, Vec::<i64>::new());
}

fn texts(sent: &[Sent]) -> Vec<String> {
    sent.iter()
        .filter_map(|s| match s {
            Sent::Send { rendered, .. } => Some(rendered.text()),
            _ => None,
        })
        .collect()
}

async fn origins(h: &Harness) -> Vec<i64> {
    let tasks = h.ctx.core.list(&h.actor(OWNER).await, None, true).await.unwrap();
    let mut ids: Vec<i64> = tasks
        .iter()
        .map(|t| match t.origin {
            Origin::Telegram { message, .. } => message,
            _ => 0,
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn links(h: &Harness) -> Message {
    for id in [9, 10] {
        h.fake.add_message(sent(OWNER, id, &format!("https://a.b/{id}"), None));
    }
    sent(OWNER, 8, "https://a.b/8", None)
}

async fn settle(h: &Harness, n: usize) -> Vec<Sent> {
    for _ in 0..20 {
        if origins(h).await.len() >= n && h.ctx.multi.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(MULTI_WAIT).await;
    }
    h.fake.take()
}

#[tokio::test(start_paused = true)]
async fn a_multi_takes_the_messages_after_the_replied_one() {
    let h = harness("").await;
    let first = links(&h);
    let mut sent = run(&h, leech, sent(OWNER, 20, "/l -i 3 -n x", Some(first))).await;
    sent.extend(settle(&h, 3).await);
    let texts = texts(&sent);
    let [second, third] = &texts[..] else { panic!("{texts:?}") };
    assert_eq!(second, "/l -i 2 -n x");
    assert_eq!(third, "/l -i 1 -n x");
    assert_eq!(origins(&h).await, [20, 1001, 1002]);
    let replied: Vec<_> = sent
        .iter()
        .map(|s| match s {
            Sent::Send { reply_to, .. } => *reply_to,
            _ => None,
        })
        .collect();
    assert_eq!(replied, [Some(9), Some(10)]);
    let buttons = sent.iter().map(|s| match s {
        Sent::Send { rendered, .. } => rendered.keyboard().len(),
        _ => 0,
    });
    assert_eq!(buttons.collect::<Vec<_>>(), [1, 0], "nothing is left to stop on the last item");
}

#[tokio::test]
async fn the_cancel_multi_button_stops_it_for_its_owner_or_sudo() {
    const OTHER: i64 = 303;
    let h = harness("").await;
    let owner = h.actor(OWNER).await;
    for id in [MEMBER, OTHER] {
        h.ctx.core.authorize_user(&owner, None, h.actor(id).await.user).await.unwrap();
    }
    let lines = sent(MEMBER, 8, "https://a.b/1\nhttps://a.b/2\nhttps://a.b/3", None);
    let shown = run(&h, mirror, sent(MEMBER, 20, "/m -b", Some(lines))).await;
    let Some(Sent::Send { at, rendered, .. }) = shown.first() else { panic!("{shown:?}") };
    let button = &rendered.keyboard()[0][0];
    let Action::Callback(data) = &button.action else { panic!("{button:?}") };
    assert_eq!((button.text.as_str(), button.style), ("Cancel the rest", ButtonStyle::Danger));
    for (from, said) in [
        (OTHER, "Only the person who started this can use it."),
        (OWNER, "The rest won't start."),
        (MEMBER, "Nothing is left to cancel here."),
    ] {
        let from = User { id: from, name: "u".into(), username: None, ..User::default() };
        let press = Incoming::Callback(Callback { id: 9, from, message: *at, data: data.to_string() });
        Router::new().handle(&h.ctx, press).await.unwrap().await.unwrap();
        let out = h.fake.take();
        let [Sent::Answer { rendered, alert: true, .. }] = &out[..] else { panic!("{out:?}") };
        assert_eq!(rendered.text(), said);
    }
}

#[tokio::test(start_paused = true)]
async fn a_multi_whose_tag_was_removed_stops() {
    let h = harness("").await;
    let first = links(&h);
    let call = call(&h, sent(OWNER, 20, "/l -i 3", Some(first))).await;
    let multi = Multi { tag: Some("0a1b2c".into()), ..Multi::default() };
    next(Arc::clone(&h.ctx), call, Mode::new(true, None, Nzb::Off, false), multi, 3).await.unwrap();
    let sent = h.fake.take();
    let [Sent::Send { reply_to: Some(20), rendered, .. }] = &sent[..] else { panic!("{sent:?}") };
    insta::assert_snapshot!("tasks_multi_cancelled", rendered);
    assert!(origins(&h).await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_bulk_sends_the_lines_in_its_range() {
    let h = harness("").await;
    let lines = sent(OWNER, 8, "https://a.b/1\nhttps://a.b/2\n\n https://a.b/3 \nhttps://a.b/4", None);
    let mut out = run(&h, mirror, sent(OWNER, 20, "/m -b 1:3 -n x", Some(lines))).await;
    out.extend(settle(&h, 2).await);
    assert_eq!(texts(&out), ["/m https://a.b/2 -i 2 -n x", "/m https://a.b/3 -i 1 -n x"]);
    assert_eq!(origins(&h).await, [1001, 1002]);

    let file = Message {
        document: Some(Document { name: Some("l.txt".into()), mime: Some("text/plain".into()), size: 40, duration: 0 }),
        ..sent(OWNER, 30, "", None)
    };
    h.fake.add_file(file.at, b"https://c.d/1\r\n\r\nhttps://c.d/3\n".to_vec());
    let mut out = run(&h, mirror, sent(OWNER, 31, "/m -b", Some(file))).await;
    out.extend(settle(&h, 4).await);
    let sent: Vec<String> = texts(&out).iter().map(|text| text.trim_end().to_owned()).collect();
    assert_eq!(sent, ["/m https://c.d/1 -i 2", "/m https://c.d/3 -i 1"], "the blank line is skipped");
    assert_eq!(origins(&h).await, [1001, 1002, 1003, 1004]);
}

#[tokio::test]
async fn a_bulk_with_nothing_to_take_says_so() {
    let h = harness("").await;
    let [Sent::Send { rendered, .. }] = &run(&h, mirror, sent(OWNER, 20, "/m -b", None)).await[..] else { panic!() };
    assert_eq!(rendered.text(), "Reply with -b to a message or a text file that has one link per line.");
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_multi_sends_its_notice_then_the_status() {
    let h = harness("").await;
    run(&h, leech, sent(OWNER, 19, "/l https://a.b/1", None)).await;
    let call = call(&h, sent(OWNER, 20, "/l -i 3", Some(links(&h)))).await;
    let multi = Multi { tag: Some("0a1b2c".into()), ..Multi::default() };
    next(Arc::clone(&h.ctx), call, Mode::new(true, None, Nzb::Off, false), multi, 3).await.unwrap();
    let sent = h.fake.take();
    let [
        Sent::Send { reply_to: Some(20), rendered: notice, .. },
        Sent::Send { reply_to: Some(20), rendered: status, .. },
    ] = &sent[..]
    else {
        panic!("{sent:?}")
    };
    assert!(notice.text().ends_with("The rest of these tasks were cancelled."), "{notice}");
    assert!(status.to_string().contains(r#"action: "x", args: "1""#), "{status}");
}

#[test]
fn a_bare_word_is_a_hydra_id_and_a_flag_or_a_link_is_not() {
    let id = |word: &str| (format!("http://h/getnzb/api/{word}?apikey=k -e"), true);
    assert_eq!(hydra("12ab", Nzb::Command, "/nm 12ab", "http://h/", "k"), id("12ab"));
    assert_eq!(hydra("a_b12", Nzb::Command, "/nm a_b12", "http://h", "k"), id("a_b12"));
    assert_eq!(
        hydra("12ab -n x", Nzb::Uphoster, "/up 12ab -n x", "http://h", "k"),
        ("http://h/getnzb/api/12ab?apikey=k -e -n x".into(), true)
    );
    assert_eq!(hydra("-i 3", Nzb::Command, "/nm -i 3", "http://h", "k"), ("-i 3 -e".into(), false));
    assert_eq!(hydra("http://x", Nzb::Command, "/nm http://x", "http://h", "k"), ("http://x -e".into(), false));
    assert_eq!(hydra("a_b-1", Nzb::Command, "/nm a_b-1", "http://h", "k"), ("a_b-1 -e".into(), false));
    assert_eq!(hydra("http://x", Nzb::Command, "/nm http://x -e", "http://h", "k"), ("http://x".into(), false));
    assert_eq!(hydra("http://x", Nzb::Uphoster, "/up http://x", "http://h", "k"), ("http://x".into(), false));
}

#[tokio::test]
async fn an_nzb_command_submits_the_hydra_link_and_extracts() {
    let h = harness("HYDRA_IP = \"http://127.0.0.1:5075\"\nHYDRA_API_KEY = \"secret\"\nDISABLE_NZB = false").await;
    assert_eq!(run(&h, nzb_mirror, sent(OWNER, 9, "/nm 12ab -n x", None)).await, []);
    let tasks = h.ctx.core.list(&h.actor(OWNER).await, Some(TOPIC), false).await.unwrap();
    let [task] = &tasks[..] else { panic!("{tasks:?}") };
    assert_eq!(task.source, Source::Url(Secret::new("http://127.0.0.1:5075/getnzb/api/12ab?apikey=secret")));
    assert_eq!(task.opts.extract, Some(Archive { password: None }));
    assert_eq!(task.engine, EngineHint::Named("sabnzbd".into()));
    assert_eq!((task.mode, task.name.as_str()), (TaskMode::Mirror, "x"));
}

#[tokio::test]
async fn a_switched_off_jd_command_is_refused() {
    let h = harness("DISABLE_JD = true").await;
    let out = run(&h, jd_mirror, sent(OWNER, 9, "/jm https://a.b/f", None)).await;
    assert_eq!(texts(&out), ["JDownloader is turned off on this bot."]);
    assert!(origins(&h).await.is_empty());
}

#[tokio::test]
async fn an_uphoster_task_names_its_hosts_and_a_hydra_id_is_sabnzbd() {
    let h = harness("UPHOSTER_SERVICE = \"gofile,pixeldrain\"\nGOFILE_TOKEN = \"g\"\nPIXELDRAIN_KEY = \"p\"").await;
    assert_eq!(run(&h, uphoster, sent(OWNER, 9, "/up https://a.b/f -gc x", None)).await, []);
    let tasks = h.ctx.core.list(&h.actor(OWNER).await, Some(TOPIC), false).await.unwrap();
    let [task] = &tasks[..] else { panic!("{tasks:?}") };
    assert_eq!(task.source, Source::Url(Secret::new("https://a.b/f")));
    assert_eq!(task.dest, Destination::Hosts(vec!["gofile".into(), "pixeldrain".into()]));
    assert_eq!(task.opts.extract, None);

    let h = harness("HYDRA_IP = \"http://127.0.0.1:5075\"\nHYDRA_API_KEY = \"secret\"\nDISABLE_NZB = true").await;
    let out = run(&h, uphoster, sent(OWNER, 9, "/up 12ab", None)).await;
    assert_eq!(texts(&out), ["Usenet downloads (SABnzbd) are turned off on this bot."]);
    assert!(origins(&h).await.is_empty());
}

#[tokio::test]
async fn a_mirror_naming_no_cloud_goes_to_the_one_left_on() {
    let drive = Destination::GDrive { id: None, index: None };
    let rclone = Destination::Rclone { path: None };
    for (config, dest) in [("", &rclone), ("DISABLE_GDRIVE = true", &rclone), ("DISABLE_RCLONE = true", &drive)] {
        let h = harness(config).await;
        assert_eq!(run(&h, mirror, sent(OWNER, 9, "/m https://a.b/f", None)).await, [], "{config}");
        let tasks = h.ctx.core.list(&h.actor(OWNER).await, Some(TOPIC), false).await.unwrap();
        let [task] = &tasks[..] else { panic!("{config}: {tasks:?}") };
        assert_eq!(&task.dest, dest, "{config}");
    }
    for (config, up, refusal) in [
        ("DISABLE_RCLONE = true", "rc", "RClone is turned off on this bot."),
        ("DISABLE_GDRIVE = true", "gd", "Google Drive is turned off on this bot."),
    ] {
        let h = harness(config).await;
        let out = run(&h, mirror, sent(OWNER, 9, &format!("/m https://a.b/f -up {up}"), None)).await;
        assert_eq!(texts(&out), [refusal]);
        assert!(origins(&h).await.is_empty());
    }
}

#[tokio::test]
async fn a_switched_off_qbittorrent_or_drive_is_refused_by_its_commands() {
    let magnet = "/qm magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
    let link = "/clone https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz012345/view";
    let cases: [(CommandFn, &str, &str, &str); 2] = [
        (qb_mirror, magnet, "DISABLE_QBIT", "qBittorrent is turned off on this bot."),
        (clone, link, "DISABLE_GDRIVE", "Google Drive is turned off on this bot."),
    ];
    for (command, text, switch, refusal) in cases {
        let h = harness(&format!("{switch} = true")).await;
        assert_eq!(texts(&run(&h, command, sent(OWNER, 9, text, None)).await), [refusal]);
        assert!(origins(&h).await.is_empty());
    }
    let h = harness("DISABLE_QBIT = false").await;
    assert_eq!(run(&h, qb_mirror, sent(OWNER, 9, magnet, None)).await, []);
    assert_eq!(origins(&h).await, [9]);
}
