//! End-to-end test that a plugin breaking host rules answers `plugin_failed`, is logged, and leaves the bot running.

use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};

use tracing_subscriber::fmt::MakeWriter;

use super::{Bot, fixture_zip};

type Buffer = Arc<Mutex<Vec<u8>>>;

#[derive(Clone)]
struct Logs(Buffer);

impl Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut out = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        out.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl MakeWriter<'_> for Logs {
    type Writer = Logs;

    fn make_writer(&self) -> Logs {
        self.clone()
    }
}

fn since(logs: &Buffer, from: usize) -> String {
    let out = logs.lock().unwrap_or_else(PoisonError::into_inner);
    String::from_utf8_lossy(out.get(from..).unwrap_or_default()).into_owned()
}

#[tokio::test]
async fn a_plugin_refused_four_ways_replies_plugin_failed_and_the_bot_keeps_going() {
    let logs: Buffer = Arc::default();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(Logs(Arc::clone(&logs))).finish();
    let _kept = tracing::subscriber::set_default(subscriber);

    let dir = tempfile::tempdir().unwrap();
    let store = rmlx_store::open(dir.path(), None, "rmlx").await.unwrap();
    let bot = Bot::start(&store, dir.path()).await;
    bot.send(1, "/plugins", None).await;
    let menu = bot.shows("Installed").await;
    bot.press(menu, "plugins:upload").await;
    bot.shows("Send a plugin file").await;
    bot.send(2, "", Some(fixture_zip("probe"))).await;
    bot.shows("⧉ probe ⟩").await;
    bot.press(menu, "plugins:approve:probe").await;
    bot.shows("State ⬟ On").await;
    bot.restart().await;

    let bot = Bot::start(&store, dir.path()).await;
    let mut last = 0;
    let rules = [
        (3, "http https://undeclared.test/", "undeclared.test is not a host the plugin declared"),
        (4, "http http://localhost:1/", "is a private or reserved address"),
        (5, "read ../escape.txt", "leaves the folder"),
        (6, "run helper", "run:helper is not granted"),
    ];
    for (id, args, rule) in rules {
        let from = logs.lock().unwrap_or_else(PoisonError::into_inner).len();
        bot.send(id, &format!("/probe {args}"), None).await;
        let at = bot.shows("The probe plugin couldn't answer.").await;
        assert_ne!(at.id, last, "each refusal answers in its own message: {at:?}");
        last = at.id;
        let logged = since(&logs, from);
        assert!(logged.contains("plugin=\"probe\""), "no plugin in {logged}");
        assert!(logged.contains("plugin_refused"), "no refusal in {logged}");
        assert!(logged.contains(rule), "no rule in {logged}");
    }
    bot.send(7, "/probe echo still here", None).await;
    bot.shows("still here").await;
    bot.restart().await;
}
