//! Tests that each link routes to the right provider and that submit refusals hold for each role.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::SystemClock;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, CoreError, Parts};
use rmlx_engine::registry::RegistryError;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_store::{Identity, User};
use rmlx_types::{
    Actor, ChatRef, Destination, EngineHint, OptionValue, Origin, Role, Secret, Settings, Source, Surface, TaskOptions,
    TaskSpec, UserId,
};

use super::{host, tools};

const EVERY_TOOL: [&str; 11] = [
    "aria2c",
    "qbittorrent-nox",
    "yt-dlp",
    "ffmpeg",
    "ffprobe",
    "rclone",
    "7z",
    "java",
    "sabnzbd",
    "unrar",
    "JDownloader.jar",
];

struct Engines(&'static str);

impl Settings for Engines {
    fn get(&self, key: &str) -> Option<OptionValue> {
        key.starts_with("DEFAULT_").then(|| OptionValue::Str(self.0.into()))
    }
}

fn spec(owner: UserId, source: Source, engine: EngineHint) -> TaskSpec {
    TaskSpec {
        owner,
        origin: Origin::Api { token: 1 },
        source,
        engine,
        opts: TaskOptions::default(),
        dest: Destination::Mega,
    }
}

#[test]
fn every_link_goes_where_wzml_x_sends_it() {
    let dir = tempfile::tempdir().unwrap();
    let all = super::super::build(&host(tools(dir.path(), &EVERY_TOOL)), None, &HashSet::new(), Default::default());
    assert!(all.missing.keys().all(|p| p == "MEGA"), "{:?}", all.missing);
    let no_aria2: Vec<_> = EVERY_TOOL.into_iter().filter(|t| *t != "aria2c").collect();
    let lacking = tempfile::tempdir().unwrap();
    let off = super::super::build(&host(tools(lacking.path(), &no_aria2)), None, &HashSet::new(), Default::default());
    assert_eq!(off.missing.keys().filter(|p| *p != "MEGA").collect::<Vec<_>>(), ["aria2"]);
    let chat = ChatRef { chat: -100_123, thread: None };
    let named = |id: &str| EngineHint::Named(id.into());
    let table = [
        (Source::Url(Secret::new("https://a.test/b.bin")), EngineHint::Auto, "http", "aria2", "http"),
        (Source::Magnet("magnet:?xt=urn:btih:a".into()), EngineHint::Auto, "torrent", "aria2", "torrent"),
        (Source::TorrentFile(vec![1]), EngineHint::Auto, "torrent", "aria2", "torrent"),
        (
            Source::Magnet("magnet:?xt=urn:btih:a".into()),
            named("qbittorrent"),
            "qbittorrent",
            "qbittorrent",
            "qbittorrent",
        ),
        (Source::Url(Secret::new("https://a.test/watch")), named("ytdlp"), "ytdlp", "ytdlp", "ytdlp"),
        (
            Source::TgMessage { chat, message: 1, last: None },
            EngineHint::Auto,
            "tg-transfer",
            "tg-transfer",
            "tg-transfer",
        ),
        (
            Source::TgPublic { username: "a".into(), message: 1, last: None },
            EngineHint::Auto,
            "tg-transfer",
            "tg-transfer",
            "tg-transfer",
        ),
        (Source::RclonePath("gd:a".into()), EngineHint::Auto, "rclone", "rclone", "rclone"),
        (Source::GDriveId("1abc".into()), EngineHint::Auto, "gdrive", "gdrive", "gdrive"),
        (Source::MegaLink(Secret::new("https://mega.nz/a")), EngineHint::Auto, "none", "none", "none"),
        (Source::DlcFile(vec![1]), EngineHint::Auto, "jdownloader", "jdownloader", "jdownloader"),
        (Source::NzbFile(vec![1]), EngineHint::Auto, "sabnzbd", "sabnzbd", "sabnzbd"),
    ];
    for (source, hint, builtin, aria2, lacking) in table {
        let spec = spec(UserId(1), source, hint);
        let picked =
            |built: &super::super::Providers, engines| match built.downloaders.downloader(&spec, &Engines(engines)) {
                Ok(d) => d.id().to_owned(),
                Err(RegistryError::Refused(id)) => id,
                Err(RegistryError::NoneAccepts | RegistryError::Unavailable(_)) => "none".to_owned(),
                Err(e) => format!("{e:?}"),
            };
        let got = (picked(&all, "builtin"), picked(&all, "aria2"), picked(&off, "aria2"));
        assert_eq!(got, (builtin.into(), aria2.into(), lacking.into()), "{:?} {:?}", spec.source, spec.engine);
    }
}

const OWNER: UserId = UserId(101);
const SUDO: UserId = UserId(102);
const USER: UserId = UserId(103);

#[tokio::test]
async fn a_users_owner_cloud_links_are_refused_at_submit() {
    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    for (id, sudo) in [(SUDO, true), (USER, false)] {
        let user = User {
            id,
            authorized: !sudo,
            sudo,
            web: !sudo,
            blacklist: None,
            settings: BTreeMap::new(),
            session: None,
            verified: None,
        };
        store.save(&user).await.unwrap();
    }
    store.save(&Identity { id: format!("telegram:{}", OWNER.0), user: OWNER }).await.unwrap();
    let env = HashMap::from([("OWNER_ID".to_owned(), OWNER.0.to_string())]);
    let config = Arc::new(Config::load(Arc::clone(&store), rmlx_types::settings(), "", &env).await.unwrap());
    let built = super::super::build(&host(tools(dir.path(), &EVERY_TOOL)), None, &HashSet::new(), Default::default());
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::new(SystemClock)),
        config,
        gates: Gates::new(vec![]),
        downloaders: built.downloaders,
        uploaders: built.uploaders,
        resolvers: built.resolvers,
        cloners: built.cloners,
        search: built.search,
        remotes: built.remotes,
        accounts: built.accounts,
        seedr_links: built.seedr_links,
        pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
        media: built.media,
        events: Arc::new(Events::new(64)),
        prompt_timeout: Duration::from_secs(60),
        downloads: dir.path().join("downloads"),
        clock: Arc::new(SystemClock),
    })
    .unwrap();
    let sources = [Source::RclonePath("remote:path".into()), Source::GDriveId("1abc".into())];
    for (user, role) in [(USER, Role::User), (SUDO, Role::Sudo), (OWNER, Role::Owner)] {
        for source in sources.clone() {
            let actor = Actor { user, surface: Surface::Api };
            let submitted = core.submit(&actor, None, spec(user, source.clone(), EngineHint::Auto)).await;
            match (role, submitted) {
                (Role::User, Err(CoreError::Refused(refusal))) => assert_eq!(refusal.key, "gate.owner_cloud"),
                (Role::Sudo | Role::Owner, Ok(id)) => core.cancel(&actor, None, id).await.unwrap(),
                (role, got) => panic!("{role:?} {source:?}: {got:?}"),
            }
        }
    }
    let actor = Actor { user: USER, surface: Surface::Api };
    for own in [Source::RclonePath("mrcc:mine:path".into()), Source::GDriveId("mtp:1abc".into())] {
        let id = core.submit(&actor, None, spec(USER, own, EngineHint::Auto)).await.unwrap();
        core.cancel(&actor, None, id).await.unwrap();
    }
}
