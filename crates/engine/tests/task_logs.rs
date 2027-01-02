//! Tests that every line a task logs carries its task id, provider and step.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rmlx_engine::access::auth::Auth;
use rmlx_engine::access::gates::Gates;
use rmlx_engine::clock::SystemClock;
use rmlx_engine::config::settings::Config;
use rmlx_engine::core::{Core, Parts};
use rmlx_engine::registry::Registry;
use rmlx_engine::runtime::events::Events;
use rmlx_engine::runtime::pipeline::{NoAdvisor, Pipeline};
use rmlx_store::{Identity, Store};
use rmlx_types::{
    Accept, Actor, BasicAuth, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Event, FileSet,
    OptionValue, Origin, Provider, Secret, Settings, Source, Surface, TaskCtx, TaskError, TaskOptions, TaskSpec,
    UploadJob, Uploaded, Uploader, UserId, settings,
};

struct Fake(Arc<dyn Store>);

impl Provider for Fake {
    fn id(&self) -> &str {
        "fake"
    }
}

#[async_trait]
impl Downloader for Fake {
    fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
        Accept::Yes(1)
    }
    async fn download(&self, job: &DownloadJob, _: &TaskCtx) -> Result<Downloaded, TaskError> {
        self.0.close().await;
        tracing::info!(?job, "fetched");
        Ok(FileSet::default().into())
    }
}

#[async_trait]
impl Uploader for Fake {
    fn accepts(&self, _: &Destination) -> Accept {
        Accept::Yes(1)
    }
    async fn upload(&self, _: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
        tracing::info!("sent");
        Ok(Uploaded::default())
    }
}

#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn every_line_inside_a_task_span_names_the_task_provider_and_step() {
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    store.save(&Identity { id: "telegram:101".into(), user: UserId(1) }).await.unwrap();
    let master = "5ec2e7".repeat(10) + "abcd";
    let env = HashMap::from([("OWNER_ID".to_owned(), "101".to_owned()), ("MASTER_KEY".to_owned(), master.clone())]);
    let config = Arc::new(Config::load(Arc::clone(&store), settings(), "", &env).await.unwrap());
    let fake = Arc::new(Fake(Arc::clone(&store)));
    let mut downloaders = Registry::<dyn Downloader>::new([]);
    downloaders.register(Arc::clone(&fake) as _);
    let mut uploaders = Registry::<dyn Uploader>::new([]);
    uploaders.register(fake);
    let core = Core::new(Parts {
        store: Arc::clone(&store),
        auth: Auth::new(Arc::clone(&store), Arc::clone(&config) as Arc<dyn Settings>, Arc::new(SystemClock)),
        config,
        gates: Gates::new(vec![]),
        resolvers: rmlx_engine::registry::Registry::new([]),
        downloaders,
        uploaders,
        cloners: rmlx_engine::registry::Registry::new([]),
        search: rmlx_engine::registry::Registry::new([]),
        remotes: rmlx_engine::registry::Registry::new([]),
        accounts: rmlx_engine::registry::Registry::new([]),
        seedr_links: None,
        pipeline: Pipeline::new(vec![], Arc::new(NoAdvisor)),
        media: rmlx_engine::core::Media::default(),
        events: Arc::new(Events::new(64)),
        prompt_timeout: Duration::from_secs(60),
        downloads: dir.path().join("downloads"),
        clock: Arc::new(SystemClock),
    })
    .unwrap();

    let owner = Actor { user: UserId(1), surface: Surface::Api };
    let hash = "sealed-telegram-hash-0451";
    core.set_bot_setting(&owner, None, "TELEGRAM_HASH", Some(OptionValue::Str(hash.into()))).await.unwrap();
    let mut rx = core.events();
    let spec = TaskSpec {
        owner: UserId(1),
        origin: Origin::Api { token: 1 },
        source: Source::Url(Secret::new("https://u:pw-0451@files.example/f.bin?key=q-0451")),
        engine: EngineHint::Auto,
        opts: TaskOptions {
            auth: Some(BasicAuth { user: Some("u".into()), password: Some(Secret::new("ap-0451")) }),
            headers: vec![("Cookie".into(), Secret::new("sid=h-0451"))],
            ..TaskOptions::default()
        },
        dest: Destination::Mega,
    };
    core.submit(&owner, None, spec).await.unwrap();
    let mut events = String::new();
    let done = async {
        loop {
            let event = rx.recv().await.unwrap();
            events.push_str(&format!("{event:?}\n"));
            if matches!(*event, Event::TaskDone { .. }) {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), done).await.unwrap();

    let text = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    let logged = |needle: &str| text.lines().find(|l| l.contains(needle)).unwrap_or_else(|| panic!("{needle}: {text}"));
    for secret in [master.as_str(), hash, "pw-0451", "q-0451", "ap-0451", "h-0451"] {
        assert!(!text.contains(secret), "a secret was logged: {text}");
        assert!(!events.contains(secret), "a secret reached an event: {events}");
    }
    assert!(logged("fetched").contains("provider=fake step=download"), "{text}");
    assert!(logged("fetched").contains("Url(***)"), "the job, secrets and all, was logged: {text}");
    assert!(logged("sent").contains("provider=fake step=upload"), "{text}");
    assert!(logged("WARN").contains("task{task=1 "), "a failed persist is logged in its task: {text}");
    for line in text.lines().filter(|l| l.contains("task{")) {
        for field in ["task=", "provider=", "step="] {
            assert!(line.contains(field), "{field} missing from {line}");
        }
    }
}
