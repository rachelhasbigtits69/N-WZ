//! Tests of who may use the bot session, the owner's cloud storage and upload destinations.

use rmlx_types::{
    Authority, BotReads, ChatRef, Destination, EngineHint, OptionValue, Origin, RemoteRef, Role, Settings, Source,
    TaskOptions, TaskSpec, TgReaders, UserId,
};

use super::{authority, check, destination, own_tokens, remote};

struct Own {
    session: bool,
}

impl Settings for Own {
    fn get(&self, key: &str) -> Option<OptionValue> {
        match key {
            "USER_SESSION" if self.session => Some(OptionValue::Str("1BVts...".into())),
            "USER_SESSION_CHATS" => {
                Some(OptionValue::List(vec![OptionValue::Str("-1001".into()), OptionValue::Str("@Shared".into())]))
            }
            _ => None,
        }
    }
}

fn spec(source: Source) -> TaskSpec {
    TaskSpec {
        owner: UserId(5),
        origin: Origin::Api { token: 1 },
        source,
        engine: EngineHint::Auto,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

fn private(chat: i64) -> Source {
    Source::TgMessage { chat: ChatRef { chat, thread: None }, message: 1, last: None }
}

#[test]
fn the_bot_session_reads_for_sudo_or_a_listed_chat_and_a_user_has_their_own() {
    let reads = |source: Source, role, session| authority(&spec(source), role, Some(77), &Own { session }).telegram;
    let member = BotReads::Member(77);
    let readers = |bot, bot_session, own_session| TgReaders { bot, bot_session, own_session };
    for role in [Role::Sudo, Role::Owner] {
        assert_eq!(reads(private(-1002), role, false), readers(BotReads::Any, true, true));
    }
    assert_eq!(reads(private(-1002), Role::User, false), readers(member, false, false));
    assert_eq!(reads(private(-1002), Role::User, true), readers(member, false, true));
    assert_eq!(reads(private(-1001), Role::User, false), readers(BotReads::Any, true, false));
    let public = Source::TgPublic { username: "shared".into(), message: 1, last: None };
    assert_eq!(reads(public, Role::User, true), readers(BotReads::Any, true, true));
}

#[test]
fn the_bot_reads_a_users_task_chat_and_otherwise_only_as_that_member() {
    let bot = |chat, origin, telegram| {
        authority(&TaskSpec { origin, ..spec(private(chat)) }, Role::User, telegram, &Own { session: false })
            .telegram
            .bot
    };
    let at = |chat| ChatRef { chat, thread: Some(3) };
    let here = || Origin::Telegram { chat: at(-1009), message: 4 };
    assert_eq!(bot(-1009, here(), Some(77)), BotReads::Any, "a reply or a link in the group itself");
    assert_eq!(bot(-1008, here(), Some(77)), BotReads::Member(77));
    assert_eq!(bot(88, here(), Some(77)), BotReads::Member(77), "someone else's private chat");
    let feed = Origin::Rss { title: String::new(), chat: Some(at(-1008)), message: 1 };
    assert_eq!(bot(-1008, feed, Some(77)), BotReads::Member(77));
    assert_eq!(bot(-1008, Origin::Api { token: 1 }, None), BotReads::Public);
}

#[test]
fn a_user_reads_only_their_own_cloud_storage() {
    let refused = |source: &str, role| {
        let source = if source.contains(':') && !source.starts_with("mtp:") {
            Source::RclonePath(source.into())
        } else {
            Source::GDriveId(source.into())
        };
        check(&spec(source), role).err().map(|r| r.args[0].1.clone())
    };
    assert_eq!(refused("remote:path", Role::User).as_deref(), Some("mrcc:"));
    assert_eq!(refused("mrcc:remote:path", Role::User), None);
    assert_eq!(refused("1AbCdEfGhIjKlMnOpQrStUvWxYz012345", Role::User).as_deref(), Some("mtp:"));
    assert_eq!(refused("mtp:1AbCdEfGhIjKlMnOpQrStUvWxYz012345", Role::User), None);
    for role in [Role::Sudo, Role::Owner] {
        assert_eq!(refused("remote:path", role), None);
        assert_eq!(refused("1AbCdEfGhIjKlMnOpQrStUvWxYz012345", role), None);
    }
    let cloud = |role| authority(&spec(Source::RclonePath("remote:path".into())), role, None, &Own { session: false });
    assert_eq!(cloud(Role::Sudo), Authority::ALL);
    assert!(!cloud(Role::User).owner_cloud);
}

#[test]
fn a_users_remote_tool_reaches_only_their_own_storage() {
    let none = Own { session: false };
    for (target, prefix) in
        [(RemoteRef::Drive("tp:abc".into()), "mtp:"), (RemoteRef::Rclone("remote:x".into()), "mrcc:")]
    {
        let mut target = target;
        assert_eq!(remote(&mut target, Role::User, &none).unwrap_err().args[0].1, prefix);
    }
    for own in [RemoteRef::Drive("mtp:abc".into()), RemoteRef::Rclone("mrcc:remote:x".into())] {
        let mut own = own;
        assert!(remote(&mut own, Role::User, &none).is_ok(), "{own:?}");
    }
    let mut owners = RemoteRef::Drive("tp:abc".into());
    assert!(remote(&mut owners, Role::Sudo, &none).is_ok());
    for role in [Role::User, Role::Sudo, Role::Owner] {
        let mut bare = RemoteRef::Drive("abc".into());
        remote(&mut bare, role, &Tokens).unwrap();
        assert_eq!(bare, RemoteRef::Drive("mtp:abc".into()), "{role:?}");
        let mut bare = RemoteRef::Rclone("remote:x".into());
        remote(&mut bare, role, &Tokens).unwrap();
        assert_eq!(bare, RemoteRef::Rclone("mrcc:remote:x".into()), "{role:?}");
    }
}

struct Bot;

impl Settings for Bot {
    fn get(&self, key: &str) -> Option<OptionValue> {
        let text = |v: &str| Some(OptionValue::Str(v.into()));
        match key {
            "GDRIVE_ID" => text("0AbCdEfGhIjKlMnOpQr"),
            "RCLONE_PATH" => text("gd:Mirrors"),
            "UPLOAD_PATHS" => text("{'films': 's3:films', 'tv': '1TvTvTvTvTvTvTvTvTv'}"),
            _ => None,
        }
    }
}

struct Tokens;

impl Settings for Tokens {
    fn get(&self, key: &str) -> Option<OptionValue> {
        (key == "USER_TOKENS").then_some(OptionValue::Bool(true))
    }
}

#[test]
fn user_tokens_make_bare_paths_and_ids_the_users_own() {
    let mut rc = TaskSpec {
        dest: Destination::Rclone { path: Some("remote:up".into()) },
        ..spec(Source::RclonePath("remote:a".into()))
    };
    own_tokens(&mut rc, &Tokens);
    assert_eq!(
        (&rc.source, &rc.dest),
        (&Source::RclonePath("mrcc:remote:a".into()), &Destination::Rclone { path: Some("mrcc:remote:up".into()) })
    );
    assert!(check(&rc, Role::User).is_ok());
    let mut gd = spec(Source::GDriveId("sa:1abc".into()));
    own_tokens(&mut gd, &Tokens);
    assert_eq!(gd.source, Source::GDriveId("sa:1abc".into()), "a prefix stays");
    let mut off = spec(Source::GDriveId("1abc".into()));
    own_tokens(&mut off, &Own { session: false });
    assert_eq!(off.source, Source::GDriveId("1abc".into()));
}

#[test]
fn a_user_uploads_to_the_owners_storage_only_where_the_owner_set_it_up() {
    let drives = ["1CaTeGoRyCaTeGoRyXx".to_owned()];
    let refused = |dest: Destination, role| {
        let spec = TaskSpec { dest, ..spec(Source::Magnet("m".into())) };
        destination(&spec, role, &Bot, &drives).err().map(|r| r.args[0].1.clone())
    };
    let drive = |id: &str| Destination::GDrive { id: Some(id.into()), index: None };
    let rclone = |path: &str| Destination::Rclone { path: Some(path.into()) };
    let allowed = [
        drive("0AbCdEfGhIjKlMnOpQr"),
        drive("tp:0AbCdEfGhIjKlMnOpQr"),
        drive("1CaTeGoRyCaTeGoRyXx"),
        drive("1TvTvTvTvTvTvTvTvTv"),
        drive("mtp:9zzzzzzzzzzzzzzzzzz"),
        rclone("gd:Mirrors"),
        rclone("gd:Mirrors/sub"),
        rclone("s3:films"),
        rclone("mrcc:mine:x"),
        Destination::GDrive { id: None, index: None },
        Destination::Rclone { path: None },
    ];
    for dest in allowed {
        assert_eq!(refused(dest.clone(), Role::User), None, "{dest:?}");
    }
    for (dest, named) in [
        (drive("9zzzzzzzzzzzzzzzzzz"), "9zzzzzzzzzzzzzzzzzz"),
        (rclone("gd:Mirrors2"), "gd:Mirrors2"),
        (rclone("gd:Mirrors/../Private"), "gd:Mirrors/../Private"),
    ] {
        assert_eq!(refused(dest.clone(), Role::User).as_deref(), Some(named));
        assert_eq!(refused(dest, Role::Sudo), None);
    }
}
