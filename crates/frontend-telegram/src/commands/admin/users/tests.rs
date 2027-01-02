//! Tests of target resolution, topic authorization, sudo, blacklisting and the `/users` list.

use rmlx_types::ChatRef;

use super::{Target, target};
use crate::client::transport::{Message, MessageRef, Sent, User};
use crate::dispatch::handler::{Call, HandlerError};
use crate::testing::{Harness, OWNER};
use crate::ui::render::{self, Media, Rendered};

const TOPIC: ChatRef = ChatRef { chat: -100, thread: Some(7) };
const SUDO: i64 = 201;
const OTHER: i64 = 202;
const BAD_TIME: &str = "⧉ The bot can't read this time\nWrite it like 3d, 12h or 20m.";

fn message(at: ChatRef, from: i64, text: &str, reply_from: Option<i64>) -> Message {
    let user = |id| User { id, name: "u".into(), username: None, ..User::default() };
    let mut m = Message::new(MessageRef { chat: at, id: 5 }, text);
    m.sender = Some(user(from));
    m.reply = reply_from.map(|id| {
        let mut r = Message::new(MessageRef { chat: at, id: 3 }, "hi");
        r.sender = (id != 0).then(|| user(id));
        Box::new(r)
    });
    m
}

#[test]
fn targets_resolve_as_wzml_x_does() {
    let pm = ChatRef { chat: OWNER, thread: None };
    let chat = |chat, thread| Some(Target::Chat(ChatRef { chat, thread }));
    let table = [
        ("123", TOPIC, None, true, Some(Target::User(123))),
        ("-100", TOPIC, None, true, chat(-100, None)),
        ("-100|9", pm, None, true, chat(-100, Some(9))),
        ("x", TOPIC, Some(55), true, None),
        ("-100|x", TOPIC, None, true, None),
        ("", TOPIC, Some(55), true, Some(Target::User(55))),
        ("", TOPIC, None, true, chat(-100, Some(7))),
        ("", TOPIC, Some(0), true, chat(-100, Some(7))),
        ("", pm, None, true, Some(Target::User(OWNER))),
        ("", TOPIC, Some(55), false, Some(Target::User(55))),
        ("", TOPIC, None, false, None),
        ("-100|9", TOPIC, None, false, None),
        ("77", TOPIC, Some(55), false, Some(Target::User(77))),
    ];
    for (id, at, reply, chats, want) in table {
        let m = message(at, OWNER, "/x", reply);
        assert_eq!(target(Some(id).filter(|i| !i.is_empty()), &m, chats), want, "{id:?} {reply:?} {chats}");
    }
}

async fn run(
    h: &Harness,
    command: crate::dispatch::handler::CommandFn,
    message: Message,
) -> Result<Rendered, HandlerError> {
    let sender = message.sender.as_ref().map_or(OWNER, |s| s.id);
    let actor = h.actor(sender).await;
    let args = message.text.split_once(' ').map_or("", |(_, a)| a).to_owned();
    let name = message.text[1..].split(' ').next().unwrap().to_owned().leak();
    let call = Call { actor, role: None, message, name, args, tr: h.ctx.tr(actor.user).await };
    command(h.ctx.clone(), call).await?;
    let [Sent::Send { rendered, .. }] = &h.fake.take()[..] else { panic!() };
    Ok(rendered.clone())
}

async fn text(h: &Harness, command: crate::dispatch::handler::CommandFn, m: Message) -> String {
    run(h, command, m).await.unwrap().text()
}

#[tokio::test]
async fn a_command_in_a_topic_authorizes_that_topic() {
    let h = Harness::new("").await;
    let here = |text| message(TOPIC, OWNER, text, None);
    assert_eq!(text(&h, super::authorize, here("/a")).await, "⧉ Access given ⟩ -100|7");
    assert_eq!(text(&h, super::authorize, here("/a")).await, "⧉ Already has access ⟩ -100|7");
    let owner = h.actor(OWNER).await;
    assert_eq!(h.ctx.core.users(&owner, None).await.unwrap().chats, [TOPIC]);
    assert_eq!(text(&h, super::unauthorize, here("/ua")).await, "⧉ Access removed ⟩ -100|7");
    assert_eq!(text(&h, super::unauthorize, here("/ua")).await, "⧉ Has no access ⟩ -100|7");
    assert_eq!(text(&h, super::authorize, here("/a 55")).await, "⧉ Access given ⟩ 55");
    assert_eq!(text(&h, super::authorize, message(TOPIC, OWNER, "/a", Some(55))).await, "⧉ Already has access ⟩ 55");
    insta::assert_snapshot!("admin_authorize_usage", run(&h, super::authorize, here("/authorize nope")).await.unwrap());
    assert!(text(&h, super::unauthorize, here("/ua nope")).await.starts_with("⧉ Remove access"));
}

#[tokio::test]
async fn sudo_is_given_and_taken_by_id_or_reply() {
    let h = Harness::new("").await;
    let pm = ChatRef { chat: OWNER, thread: None };
    let sudo = |text| message(pm, OWNER, text, None);
    insta::assert_snapshot!("admin_sudo_usage", run(&h, super::add_sudo, sudo("/addsudo")).await.unwrap());
    assert_eq!(text(&h, super::add_sudo, sudo("/as 201")).await, "⧉ Sudo user added ⟩ 201");
    assert_eq!(
        text(&h, super::add_sudo, message(TOPIC, OWNER, "/as", Some(SUDO))).await,
        "⧉ Already a sudo user ⟩ 201"
    );
    assert_eq!(text(&h, super::rm_sudo, sudo("/rs 201")).await, "⧉ Sudo user removed ⟩ 201");
    assert_eq!(text(&h, super::rm_sudo, sudo("/rs 201")).await, "⧉ Not a sudo user ⟩ 201");
    assert!(text(&h, super::rm_sudo, sudo("/rs")).await.starts_with("⧉ Remove a sudo user"));
}

#[tokio::test]
async fn blacklisting_for_a_while_then_freeing() {
    let h = Harness::new("").await;
    let pm = ChatRef { chat: OWNER, thread: None };
    let bl = |text| message(pm, OWNER, text, None);
    insta::assert_snapshot!("admin_blacklist_usage", run(&h, super::blacklist, bl("/bl -t 2h")).await.unwrap());
    assert_eq!(text(&h, super::blacklist, bl("/bl 202 -t 2x")).await, BAD_TIME);
    insta::assert_snapshot!("admin_blacklisted", run(&h, super::blacklist, bl("/bl -t1d 202")).await.unwrap());
    assert_eq!(text(&h, super::blacklist, bl("/bl 202")).await, "⧉ Already blocked ⟩ 202");
    insta::assert_snapshot!("admin_unblacklisted", run(&h, super::rm_blacklist, bl("/rbl 202")).await.unwrap());
    assert_eq!(text(&h, super::rm_blacklist, bl("/rbl 202")).await, "⧉ Not blocked ⟩ 202");
    insta::assert_snapshot!(
        "admin_blacklisted_forever",
        run(&h, super::blacklist, message(TOPIC, OWNER, "/bl", Some(OTHER))).await.unwrap()
    );
    let expired = message(TOPIC, OWNER, "/bl -t 30m", Some(SUDO));
    assert_eq!(text(&h, super::blacklist, expired).await, "⧉ Blocked ⟩ 201 ⟩ for 30m");
    h.clock.advance(std::time::Duration::from_secs(1_800));
    assert_eq!(text(&h, super::rm_blacklist, bl("/rbl 201")).await, "⧉ Not blocked ⟩ 201");
}

#[tokio::test]
async fn a_sudo_user_blacklisting_another_is_refused() {
    let h = Harness::new("").await;
    let owner = h.actor(OWNER).await;
    for id in [SUDO, OTHER] {
        h.ctx.core.add_sudo(&owner, None, h.actor(id).await.user).await.unwrap();
    }
    let m = message(ChatRef { chat: SUDO, thread: None }, SUDO, "/bl 202", None);
    let Err(HandlerError::Core(e)) = run(&h, super::blacklist, m).await else { panic!() };
    let tr = h.ctx.tr(owner.user).await;
    insta::assert_snapshot!("admin_sudo_refused", render::error(&tr, &e));
}

#[tokio::test]
async fn users_shows_stored_roles_and_the_configs_owner_and_sudo_users() {
    let h = Harness::new("SUDO_USERS = \"105\"\nAUTHORIZED_CHATS = \"-300\"").await;
    let owner = h.actor(OWNER).await;
    let core = &h.ctx.core;
    core.authorize_chat(&owner, None, TOPIC).await.unwrap();
    core.authorize_user(&owner, None, h.actor(55).await.user).await.unwrap();
    core.add_sudo(&owner, None, h.actor(SUDO).await.user).await.unwrap();
    core.blacklist(&owner, None, h.actor(OTHER).await.user, Some(90)).await.unwrap();
    core.blacklist(&owner, None, h.actor(66).await.user, Some(1)).await.unwrap();
    h.clock.advance(std::time::Duration::from_secs(60));
    let pm = ChatRef { chat: OWNER, thread: None };
    insta::assert_snapshot!("admin_users", run(&h, super::users, message(pm, OWNER, "/users", None)).await.unwrap());
}

#[tokio::test]
async fn a_long_user_list_arrives_as_a_document() {
    let chats: Vec<String> = (0..300).map(|i| (-1_001_234_567_000_i64 - i).to_string()).collect();
    let h = Harness::new(&format!("AUTHORIZED_CHATS = \"{}\"", chats.join(" "))).await;
    let pm = ChatRef { chat: OWNER, thread: None };
    let sent = run(&h, super::users, message(pm, OWNER, "/users", None)).await.unwrap();
    let Some(Media::Document { name, data }) = sent.media() else { panic!() };
    assert_eq!((name.as_str(), sent.text()), ("users_settings.txt", String::new()));
    let data = String::from_utf8(data.clone()).unwrap();
    assert!(data.len() > 4000 && data.contains("101 ⟩ Owner") && data.ends_with("-1001234567299"), "{data}");
}

#[tokio::test]
async fn what_the_config_sets_is_listed_and_said_to_stay() {
    let h = Harness::new("SUDO_USERS = \"201\"\nBLACKLIST_USERS = \"202 203\"").await;
    let owner = h.actor(OWNER).await;
    let pm = ChatRef { chat: OWNER, thread: None };
    let sent = |text| message(pm, OWNER, text, None);
    for (command, args) in
        [(super::rm_sudo as crate::dispatch::handler::CommandFn, "/rs 201"), (super::rm_blacklist, "/rbl 202")]
    {
        let Err(HandlerError::Core(e)) = run(&h, command, sent(args)).await else { panic!("{args}") };
        let said = render::error(&h.ctx.tr(owner.user).await, &e).text();
        assert!(said.contains("bot's settings") && said.contains("Change it there"), "{args}: {said}");
    }
    insta::assert_snapshot!("admin_users_config", run(&h, super::users, sent("/users")).await.unwrap());
}

#[tokio::test]
async fn dash_web_gives_and_takes_the_website_alone() {
    let h = Harness::new("").await;
    let owner = |text: &str| message(TOPIC, OWNER, text, None);
    for (command, said) in [
        ("/a 55", "⧉ Access given ⟩ 55"),
        ("/ua 55 -web", "⧉ Has no web sign-in ⟩ 55"),
        ("/a 55 -web", "⧉ Access and web sign-in given ⟩ 55"),
        ("/a -web 55", "⧉ Already has web sign-in ⟩ 55"),
        ("/a 55", "⧉ Already has access ⟩ 55"),
        ("/a -web", "⧉ Web sign-in is for one person, not for a group ⟩ -100|7"),
        ("/a -100123 -web", "⧉ Web sign-in is for one person, not for a group ⟩ -100123"),
        ("/a 101 -web", "⧉ Sudo users and the owner always have web sign-in ⟩ 101"),
    ] {
        let run = if command.starts_with("/ua") { super::unauthorize } else { super::authorize };
        assert_eq!(text(&h, run, owner(command)).await, said, "{command}");
    }
    let listed = text(&h, super::users, owner("/users")).await;
    assert!(listed.contains("55 ⟩ User  ·  web sign-in"), "{listed}");
    let removed = "⧉ Web sign-in removed, the bot still works ⟩ 55";
    assert_eq!(text(&h, super::unauthorize, owner("/ua 55 -web")).await, removed);
    assert_eq!(text(&h, super::authorize, owner("/a 55")).await, "⧉ Already has access ⟩ 55");
}
