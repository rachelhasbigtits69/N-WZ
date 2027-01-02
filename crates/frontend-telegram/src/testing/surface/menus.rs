//! Permission tests of the `/bsetting` keys and private files by role, other users' `/usetting` menus and `sel`
//! presses.

use std::time::Duration;

use rmlx_types::{Role, Settings, TaskId, UserId};

use super::{Caller, GROUP};
use crate::client::transport::{Callback, Incoming, Message, MessageRef};
use crate::dispatch::callback::Menu;
use crate::dispatch::router::Router;
use crate::testing::{Harness, OWNER, harness, submit, user};

const MENU: MessageRef = MessageRef { chat: GROUP, id: 50 };
const OWNER_ONLY: &str = "Only the owner can do this.";
const NOT_YOURS: &str = "Only the person who started this can use it.";
const NOT_FOR_YOU: &str = "Only the person who started this task can do that.";
const STRANGER: i64 = 106;

const KEYS: &[(&str, Role)] = &[("SUDO_USERS", Role::Owner), ("QUEUE_ALL", Role::Sudo)];

const FILES: &[(&str, Role)] = &[
    ("config.toml", Role::Owner),
    ("token.pickle", Role::Owner),
    ("rclone.conf", Role::Owner),
    ("accounts.zip", Role::Owner),
    ("cookies.txt", Role::Owner),
    (".netrc", Role::Owner),
    ("shortener.txt", Role::Owner),
    ("terabox.txt", Role::Owner),
    ("categories.txt", Role::Sudo),
    ("list_drives.txt", Role::Sudo),
];

fn open(h: &Harness, area: &'static str, owner: Option<UserId>) {
    let expires = h.ctx.clock.now() + Duration::from_secs(60);
    h.ctx.menus.open(MENU.chat.chat, MENU.id, Menu { area, owner, expires });
}

async fn fire(h: &Harness, incoming: Incoming, reply: Option<Message>) -> String {
    if let Some(mut task) = Router::new().handle(&h.ctx, incoming).await {
        let finish = async {
            while let Some(m) = &reply
                && h.ctx.waiters.offer(m.clone()).is_some()
            {
                tokio::task::yield_now().await;
            }
            (&mut task).await
        };
        if tokio::time::timeout(Duration::from_secs(5), finish).await.is_err() {
            task.abort();
        }
    }
    format!("{:?}", h.fake.take())
}

async fn press_as(h: &Harness, from: i64, data: &str, reply: Option<Message>) -> String {
    fire(h, Incoming::Callback(Callback { id: 9, from: user(from), message: MENU, data: data.into() }), reply).await
}

async fn say_as(h: &Harness, from: i64, text: &str) -> String {
    let mut message = Message::new(MessageRef { chat: GROUP, id: 5 }, text);
    message.sender = Some(user(from));
    fire(h, Incoming::Message(message), None).await
}

const ROLES: [(Caller, Role); 2] = [(Caller::Owner, Role::Owner), (Caller::Sudo, Role::Sudo)];

async fn key_mismatches(keys: &[(&str, Role)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for &(key, least) in keys {
        for (caller, role) in &ROLES {
            let h = Harness::new("SUDO_USERS = [7]\nQUEUE_ALL = 3").await;
            let id = caller.enter(&h).await.unwrap();
            open(&h, "botset", None);
            let before = h.ctx.config.get(key);
            let mut typed = Message::new(MessageRef { chat: GROUP, id: 60 }, "9");
            typed.sender = Some(user(id));
            let shown = press_as(&h, id, &format!("botset:edit:{key}"), Some(typed)).await;
            let changed = h.ctx.config.get(key) != before;
            if changed != (*role >= least) {
                wrong.push(format!("edit {key} as {caller:?}: changed {changed}, {shown}"));
            }
        }
    }
    wrong
}

async fn file_mismatches(files: &[(&str, Role)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for &(name, least) in files {
        for (caller, role) in &ROLES {
            let h = Harness::new("").await;
            let id = caller.enter(&h).await.unwrap();
            open(&h, "botset", None);
            let mut upload = Message::new(MessageRef { chat: GROUP, id: 60 }, format!("{name}\nx"));
            upload.sender = Some(user(id));
            let shown = press_as(&h, id, "botset:pnew", Some(upload)).await;
            if shown.contains(OWNER_ONLY) != (role < &least) {
                wrong.push(format!("{name} as {caller:?}: {shown}"));
            }
        }
    }
    wrong
}

fn assert_none(wrong: &[String]) {
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn bsetting_keys_are_edited_only_by_their_role() {
    assert_none(&key_mismatches(KEYS).await);
}

#[tokio::test]
async fn private_files_are_stored_only_by_their_role() {
    assert_none(&file_mismatches(FILES).await);
}

#[tokio::test]
async fn another_users_usetting_menu_is_not_yours_to_anyone() {
    let h = Harness::new("").await;
    let (user_id, _) = (Caller::User.enter(&h).await.unwrap(), Caller::Sudo.enter(&h).await.unwrap());
    let sent = say_as(&h, user_id, "/usetting").await;
    assert!(sent.contains("Send"), "{sent}");
    let opener = h.actor(user_id).await.user;
    open(&h, "userset", Some(opener));
    for from in [OWNER, 102, STRANGER] {
        let shown = press_as(&h, from, "userset:x", None).await;
        assert!(shown.contains(NOT_YOURS), "{from}: {shown}");
    }
    assert!(!press_as(&h, user_id, "userset:x", None).await.contains(NOT_YOURS));
}

async fn held_task(h: &Harness) -> (TaskId, i64) {
    let owner = h.actor(OWNER).await;
    let user_id = Caller::User.enter(h).await.unwrap();
    Caller::Sudo.enter(h).await;
    let stranger = h.actor(STRANGER).await.user;
    h.ctx.core.authorize_user(&owner, None, stranger).await.unwrap();
    (submit(h, h.actor(user_id).await, GROUP, 6, "magnet:hold").await, user_id)
}

#[tokio::test]
async fn sel_presses_and_sel_id_on_a_task_are_its_owners_or_sudos() {
    for (from, allowed) in [(103, true), (102, true), (OWNER, true), (STRANGER, false)] {
        let h = harness("").await;
        let (id, _) = held_task(&h).await;
        let shown = say_as(&h, from, &format!("/sel_{}", id.0)).await;
        assert_eq!(!shown.contains(NOT_FOR_YOU), allowed, "/sel_{} from {from}: {shown}", id.0);
        open(&h, "sel", None);
        press_as(&h, from, &format!("sel:cancel:{}", id.0), None).await;
        let gone = h.ctx.core.task(id).is_none_or(|t| t.state.is_terminal());
        assert_eq!(gone, allowed, "sel:cancel from {from}");
    }
}

#[tokio::test]
async fn making_a_value_editable_by_a_lower_role_fails_the_tables() {
    let wrong = key_mismatches(&[("SUDO_USERS", Role::Sudo)]).await;
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(wrong[0].starts_with("edit SUDO_USERS as Sudo"), "{wrong:?}");
    let wrong = file_mismatches(&[("config.toml", Role::Sudo)]).await;
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(wrong[0].starts_with("config.toml as Sudo"), "{wrong:?}");
}
