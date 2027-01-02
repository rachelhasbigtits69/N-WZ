//! Tests plugin replies, pending edits, button presses, file limits and refused photos.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use rmlx_types::{
    Action, Button, ChatRef, Command, CommandSpec, Invocation, Press, Provider, Reply, Response, Role, TaskError,
};

use crate::client::transport::{Callback, Incoming, Message, MessageRef, Sent, User};
use crate::dispatch::router::Router;
use crate::testing::{Harness, OWNER};
use crate::ui::render::Media;

#[derive(Debug)]
struct Pager;

impl Provider for Pager {
    fn id(&self) -> &str {
        "pager"
    }
}

fn page(n: u32) -> Reply {
    let button = |text: &str, data: &str| Button { text: text.into(), data: data.into(), url: None };
    Reply {
        text: format!("<b>Page {n}</b>"),
        buttons: vec![vec![button("Next", &format!("pager:next:{}", n + 1)), button("Done", "pager:done")]],
        ..Reply::default()
    }
}

#[async_trait]
impl Command for Pager {
    fn spec(&self) -> CommandSpec {
        let pending = Some("<i>Searching…</i>".into());
        CommandSpec {
            description: String::new(),
            usage: String::new(),
            name: "pager".into(),
            aliases: vec![],
            role: Role::User,
            pending,
            needs_input: true,
            attachment: None,
            ai: false,
        }
    }

    async fn run(&self, invocation: Invocation) -> Result<Reply, TaskError> {
        Ok(match invocation.args.split_once(' ') {
            Some(("file", path)) => Reply { file: Some(PathBuf::from(path)), ..page(1) },
            Some(("photo", url)) => Reply { photo: Some(url.into()), ..page(1) },
            _ => page(1),
        })
    }

    async fn press(&self, press: Press) -> Result<Response, TaskError> {
        Ok(match press.data.rsplit_once(':') {
            Some(("pager:next", n)) => Response {
                toast: Some(format!("Page {n}")),
                alert: false,
                actions: vec![Action::Edit(page(n.parse().unwrap_or(0)))],
            },
            _ => Response { actions: vec![Action::Delete], ..Response::default() },
        })
    }
}

const CHAT: ChatRef = ChatRef { chat: OWNER, thread: None };

async fn handle(h: &Harness, r: &Router, incoming: Incoming) -> Vec<Sent> {
    r.handle(&h.ctx, incoming).await.unwrap().await.unwrap();
    h.fake.take()
}

async fn says(h: &Harness, r: &Router, text: &str) -> Vec<Sent> {
    let mut message = Message::new(MessageRef { chat: CHAT, id: 5 }, text);
    message.sender = Some(User { id: OWNER, name: "o".into(), username: None, ..User::default() });
    h.fake.add_message(message.clone());
    handle(h, r, Incoming::Message(message)).await
}

async fn presses(h: &Harness, r: &Router, from: i64, at: MessageRef, data: &str) -> Vec<Sent> {
    let from = User { id: from, name: "u".into(), username: None, ..User::default() };
    handle(h, r, Incoming::Callback(Callback { id: 9, from, message: at, data: data.into() })).await
}

fn router() -> Router {
    let mut r = Router::with_tables(&[], &[]);
    r.add_plugin(Arc::new(Pager)).unwrap();
    r
}

#[tokio::test]
async fn a_reply_edits_its_pending_message_and_its_buttons_come_back_to_the_plugin() {
    let (h, r) = (Harness::new("").await, router());
    let [Sent::Send { rendered, .. }] = &says(&h, &r, "/pager").await[..] else { panic!("pending without input") };
    assert_eq!(rendered.text(), "Page 1");
    let [Sent::Send { at, rendered: pending, .. }, Sent::Edit { message, rendered }] =
        &says(&h, &r, "/pager go").await[..]
    else {
        panic!()
    };
    assert_eq!((pending.text(), message, rendered.text()), ("Searching…".into(), at, "Page 1".into()));
    let at = *at;
    let [Sent::Answer { rendered: toast, alert: false, .. }, Sent::Edit { message, rendered }] =
        &presses(&h, &r, OWNER, at, "pager:next:2").await[..]
    else {
        panic!()
    };
    assert_eq!((toast.text(), *message, rendered.text()), ("Page 2".into(), at, "Page 2".into()));
    let [Sent::Answer { alert: true, .. }] = &presses(&h, &r, 8, at, "pager:next:3").await[..] else { panic!() };
    let [Sent::Answer { .. }, Sent::Delete(menu), Sent::Delete(command)] =
        &presses(&h, &r, OWNER, at, "pager:done").await[..]
    else {
        panic!()
    };
    assert_eq!((*menu, command.id), (at, 5), "Close deletes the menu and the command");
    let [Sent::Answer { alert: true, .. }] = &presses(&h, &r, OWNER, at, "pager:next:2").await[..] else { panic!() };
}

#[tokio::test]
async fn a_reply_file_must_be_a_plugins_and_at_most_50_mib() {
    let (h, r) = (Harness::new("").await, router());
    let folder = h.ctx.data.join("plugins").join("pager");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("page.txt"), b"one").unwrap();
    std::fs::File::create(folder.join("big.bin")).unwrap().set_len(51 << 20).unwrap();
    std::fs::write(h.ctx.data.join("config.toml"), b"secret").unwrap();
    let last = |sent: Vec<Sent>| crate::testing::sent(sent.last().unwrap()).1.clone();
    let own = last(says(&h, &r, &format!("/pager file {}", folder.join("page.txt").display())).await);
    assert!(matches!(own.media(), Some(Media::Document { name, data }) if name == "page.txt" && data == b"one"));
    let refused = "The pager plugin gave an answer that the bot can't show.";
    for path in ["../../config.toml".into(), h.ctx.data.join("config.toml"), folder.join("big.bin")] {
        assert_eq!(last(says(&h, &r, &format!("/pager file {}", path.display())).await).text(), refused, "{path:?}");
    }
}

#[tokio::test]
async fn a_refused_photo_leaves_the_text_alone() {
    let (h, r) = (Harness::new("").await, router());
    h.fake.refuse_photos();
    let [Sent::Send { at, .. }, Sent::Delete(pending), Sent::Send { reply_to: Some(5), rendered, .. }] =
        &says(&h, &r, "/pager photo https://img.anili.st/media/1").await[..]
    else {
        panic!()
    };
    assert_eq!((pending, rendered.text(), rendered.media()), (at, "Page 1".into(), None));
    assert_eq!(rendered.keyboard()[0][0].text, "Next");
}
