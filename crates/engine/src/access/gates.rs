//! Admission gates for tasks: limits, user interval, size and storage. `GateHook`: frontend checks like force-sub;
//! `Gates::hooks` may wait; `Gates::limits` never waits, so callers can hold a lock from counting to adding;
//! `check_size`, `check_storage`: once the size is known. Sudo and owner skip limits, but `DISABLE_*` switches stop
//! every role.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use rmlx_types::{Destination, EngineHint, OptionValue, Role, Settings, Source, TaskError, TaskSpec, UserId};

use crate::runtime::queue::count;

pub mod switches;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub key: &'static str,
    pub args: Vec<(&'static str, String)>,
    pub links: Vec<(String, String)>,
}

impl Refusal {
    pub(crate) fn new(key: &'static str, args: &[(&'static str, String)]) -> Self {
        Self { key, args: args.to_vec(), links: Vec::new() }
    }
}

impl From<Refusal> for TaskError {
    fn from(refusal: Refusal) -> Self {
        let args = refusal.args.into_iter().map(|(name, value)| (name.into(), value)).collect();
        Self::Failed { key: refusal.key.into(), args, detail: "refused by a gate".into(), links: Vec::new() }
    }
}

#[async_trait]
pub trait GateHook: Send + Sync {
    async fn check(&self, spec: &TaskSpec, role: Role) -> Result<(), Refusal>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    pub bot: usize,
    pub user: usize,
}

pub struct Gates {
    hooks: Vec<Arc<dyn GateHook>>,
    last_task: Mutex<HashMap<UserId, Instant>>,
}

impl fmt::Debug for Gates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gates").field("hooks", &self.hooks.len()).finish_non_exhaustive()
    }
}

impl Gates {
    #[must_use]
    pub fn new(hooks: Vec<Arc<dyn GateHook>>) -> Self {
        Self { hooks, last_task: Mutex::default() }
    }

    pub async fn admit(
        &self,
        spec: &TaskSpec,
        role: Role,
        settings: &dyn Settings,
        load: Load,
        now: Instant,
    ) -> Result<(), Refusal> {
        self.hooks(spec, role).await?;
        self.limits(spec, role, settings, load, now)
    }

    pub async fn hooks(&self, spec: &TaskSpec, role: Role) -> Result<(), Refusal> {
        for hook in &self.hooks {
            hook.check(spec, role).await?;
        }
        Ok(())
    }

    pub fn limits(
        &self,
        spec: &TaskSpec,
        role: Role,
        settings: &dyn Settings,
        load: Load,
        now: Instant,
    ) -> Result<(), Refusal> {
        switches::check(&spec.into(), settings)?;
        if role >= Role::Sudo {
            return Ok(());
        }
        let interval = Duration::from_secs(count(settings, "USER_TIME_INTERVAL") as u64);
        let mut last_task = self.last_task.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(waited) = last_task.get(&spec.owner).map(|at| now.saturating_duration_since(*at))
            && waited < interval
        {
            let wait = (interval - waited).as_secs().max(1);
            let args = [("seconds", wait.to_string()), ("interval", interval.as_secs().to_string())];
            return Err(Refusal::new("gate.time_interval", &args));
        }
        for (key, running, refusal) in
            [("BOT_MAX_TASKS", load.bot, "gate.bot_max_tasks"), ("USER_MAX_TASKS", load.user, "gate.user_max_tasks")]
        {
            let limit = count(settings, key);
            if limit > 0 && running >= limit {
                return Err(Refusal::new(refusal, &[("limit", limit.to_string())]));
            }
        }
        last_task.insert(spec.owner, now);
        Ok(())
    }
}

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

pub(crate) fn limit(settings: &dyn Settings, key: &str) -> Option<(f64, u64)> {
    let gigabytes = match settings.get(key)? {
        OptionValue::Float(g) => g,
        OptionValue::Int(g) => g as f64,
        _ => return None,
    };
    (gigabytes > 0.0).then_some((gigabytes, (gigabytes * GIB) as u64))
}

#[must_use]
pub fn size_keys(spec: &TaskSpec, settings: &dyn Settings) -> Vec<&'static str> {
    let named = |engine: &str| matches!(&spec.engine, EngineHint::Named(e) if e == engine);
    let own = match spec.source {
        _ if named("ytdlp") => Some("YTDLP_LIMIT"),
        _ if spec.engine == EngineHint::Clone => Some("CLONE_LIMIT"),
        _ if named("seedr") => Some("SEEDR_LIMIT"),
        _ if named("jdownloader") => Some("JD_LIMIT"),
        _ if named("sabnzbd") => Some("NZB_LIMIT"),
        _ if switches::Task::from(spec).torrent() => Some("TORRENT_LIMIT"),
        Source::Url(_) => Some("DIRECT_LIMIT"),
        Source::Magnet(_) | Source::TorrentFile(_) => Some("TORRENT_LIMIT"),
        Source::NzbFile(_) => Some("NZB_LIMIT"),
        Source::DlcFile(_) => Some("JD_LIMIT"),
        Source::RclonePath(_) => Some("RC_DL_LIMIT"),
        Source::GDriveId(_) => Some("GD_DL_LIMIT"),
        Source::MegaLink(_) => Some("MEGA_LIMIT"),
        Source::TgMessage { .. } | Source::TgPublic { .. } | Source::Bulk(_) | Source::Ext { .. } => None,
    };
    let source = Some(own.filter(|key| limit(settings, key).is_some()).unwrap_or("DIRECT_LIMIT"));
    let leech = matches!(spec.dest, Destination::Telegram { .. }).then_some("LEECH_LIMIT");
    let archive = spec.opts.compress.is_some().then_some("ARCHIVE_LIMIT");
    let extract = spec.opts.extract.is_some().then_some("EXTRACT_LIMIT");
    [source, leech, archive, extract].into_iter().flatten().collect()
}

fn name(key: &str) -> &'static str {
    match key {
        "TORRENT_LIMIT" => "Torrent",
        "MEGA_LIMIT" => "MEGA",
        "GD_DL_LIMIT" => "Google Drive",
        "CLONE_LIMIT" => "Clone",
        "JD_LIMIT" => "JDownloader",
        "NZB_LIMIT" => "Usenet",
        "SEEDR_LIMIT" => "Seedr",
        "RC_DL_LIMIT" => "Cloud",
        "YTDLP_LIMIT" => "yt-dlp",
        "LEECH_LIMIT" => "Leech",
        "ARCHIVE_LIMIT" => "Zip",
        "EXTRACT_LIMIT" => "Unpack",
        "STORAGE_LIMIT" => "Free disk space",
        _ => "Direct link",
    }
}

fn breached(refusal: &'static str, key: &str, gigabytes: f64, bytes: u64) -> Refusal {
    let args = [("name", name(key).to_owned()), ("limit", gigabytes.to_string()), ("bytes", bytes.to_string())];
    Refusal::new(refusal, &args)
}

pub fn check_size(settings: &dyn Settings, role: Role, keys: &[&str], size: u64) -> Result<(), Refusal> {
    if role >= Role::Sudo {
        return Ok(());
    }
    for key in keys {
        if let Some((gigabytes, bytes)) = limit(settings, key)
            && size >= bytes
        {
            return Err(breached("gate.size_limit", key, gigabytes, bytes));
        }
    }
    Ok(())
}

pub(crate) fn kept_space(settings: &dyn Settings) -> u64 {
    limit(settings, "STORAGE_LIMIT").map_or(0, |(_, bytes)| bytes)
}

pub fn check_storage(settings: &dyn Settings, role: Role, size: u64, free: u64, archive: bool) -> Result<(), Refusal> {
    if role >= Role::Sudo {
        return Ok(());
    }
    let Some((gigabytes, keep)) = limit(settings, "STORAGE_LIMIT") else { return Ok(()) };
    let need = if archive { size.saturating_mul(2) } else { size };
    if free.saturating_sub(need) < keep {
        return Err(breached("gate.storage_limit", "STORAGE_LIMIT", gigabytes, keep));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use rmlx_types::{
        ChatRef, Destination, EngineHint, OptionValue, Origin, Role, Secret, Settings, Source, TaskOptions, TaskSpec,
        UserId,
    };

    use super::{GateHook, Gates, Load, Refusal, check_size, check_storage, size_keys};
    use crate::config::i18n::I18n;

    struct Values(HashMap<&'static str, OptionValue>);

    impl Settings for Values {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.get(key).cloned()
        }
    }

    fn settings(values: &[(&'static str, OptionValue)]) -> Values {
        Values(values.iter().cloned().collect())
    }

    fn spec(owner: u64) -> TaskSpec {
        TaskSpec {
            owner: UserId(owner),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("magnet:?xt=urn:btih:abc".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest: Destination::Mega,
        }
    }

    fn rendered(result: Result<(), Refusal>) -> (&'static str, String) {
        let refusal = result.expect_err("refused");
        let args: Vec<_> = refusal.args.iter().map(|(n, v)| (*n, v.as_str())).collect();
        (refusal.key, I18n::embedded().expect("loads").text("en", refusal.key, &args).expect("renders"))
    }

    const IDLE: Load = Load { bot: 0, user: 0 };

    #[tokio::test]
    async fn task_limits_refuse_with_their_keys() {
        let gates = Gates::new(vec![]);
        let s = settings(&[("BOT_MAX_TASKS", OptionValue::Int(5)), ("USER_MAX_TASKS", OptionValue::Int(2))]);
        let now = Instant::now();
        let (key, text) = rendered(gates.admit(&spec(1), Role::User, &s, Load { bot: 5, user: 0 }, now).await);
        assert_eq!(key, "gate.bot_max_tasks");
        assert!(text.contains('5'), "{text}");
        let (key, text) = rendered(gates.admit(&spec(2), Role::User, &s, Load { bot: 4, user: 2 }, now).await);
        assert_eq!(key, "gate.user_max_tasks");
        assert!(text.contains('2'), "{text}");
        assert_eq!(gates.admit(&spec(3), Role::User, &s, Load { bot: 4, user: 1 }, now).await, Ok(()));
        let full = Load { bot: 9, user: 9 };
        assert_eq!(gates.admit(&spec(4), Role::Sudo, &s, full, now).await, Ok(()), "sudo skips limits");
        assert_eq!(gates.admit(&spec(5), Role::Owner, &s, full, now).await, Ok(()));
        let off = settings(&[("DISABLE_TORRENTS", OptionValue::Bool(true))]);
        let refused = gates.admit(&spec(6), Role::Sudo, &off, IDLE, now).await;
        assert_eq!(refused.map_err(|r| r.key), Err("gate.torrents_disabled"), "a switch stops sudo too");
    }

    #[tokio::test]
    async fn a_user_waits_the_time_interval_between_tasks() {
        let gates = Gates::new(vec![]);
        let s = settings(&[("USER_TIME_INTERVAL", OptionValue::Int(60))]);
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(gates.admit(&spec(1), Role::User, &s, IDLE, start).await, Ok(()));
        let (key, text) = rendered(gates.admit(&spec(1), Role::User, &s, IDLE, at(20)).await);
        assert_eq!(key, "gate.time_interval");
        assert!(text.contains("40"), "{text}");
        assert_eq!(gates.admit(&spec(2), Role::User, &s, IDLE, at(20)).await, Ok(()));
        assert_eq!(gates.admit(&spec(1), Role::User, &s, IDLE, at(60)).await, Ok(()));
    }

    struct ForceSub;

    #[async_trait]
    impl GateHook for ForceSub {
        async fn check(&self, spec: &TaskSpec, _: Role) -> Result<(), Refusal> {
            match spec.owner {
                UserId(1) => Err(Refusal { key: "frontend.force_sub", args: vec![], links: vec![] }),
                _ => Ok(()),
            }
        }
    }

    #[tokio::test]
    async fn a_frontend_hook_can_refuse() {
        let gates = Gates::new(vec![Arc::new(ForceSub)]);
        let s = settings(&[]);
        let refused = gates.admit(&spec(1), Role::User, &s, IDLE, Instant::now()).await;
        assert_eq!(refused.map_err(|r| r.key), Err("frontend.force_sub"));
        assert_eq!(gates.admit(&spec(2), Role::User, &s, IDLE, Instant::now()).await, Ok(()));
    }

    #[test]
    fn size_and_storage_limits_refuse_with_their_keys() {
        const GIB: u64 = 1 << 30;
        let s = settings(&[
            ("TORRENT_LIMIT", OptionValue::Float(2.0)),
            ("LEECH_LIMIT", OptionValue::Float(1.5)),
            ("STORAGE_LIMIT", OptionValue::Float(10.0)),
        ]);
        assert_eq!(check_size(&s, Role::User, &["TORRENT_LIMIT"], 2 * GIB - 1), Ok(()));
        assert_eq!(rendered(check_size(&s, Role::User, &["TORRENT_LIMIT"], 2 * GIB)).0, "gate.size_limit", "as WZML-X");
        let (key, text) = rendered(check_size(&s, Role::User, &["TORRENT_LIMIT", "LEECH_LIMIT"], 2 * GIB - 1));
        assert_eq!(key, "gate.size_limit");
        assert!(text.contains("1.5"), "{text}");
        assert_eq!(check_size(&s, Role::User, &["DIRECT_LIMIT"], 100 * GIB), Ok(()));
        assert_eq!(check_storage(&s, Role::User, 5 * GIB, 15 * GIB, false), Ok(()));
        let (key, text) = rendered(check_storage(&s, Role::User, 5 * GIB, 15 * GIB, true));
        assert_eq!(key, "gate.storage_limit");
        assert!(text.contains("10"), "{text}");
        assert_eq!(check_storage(&settings(&[]), Role::User, 5 * GIB, 0, true), Ok(()));
        assert_eq!(check_size(&s, Role::Sudo, &["LEECH_LIMIT"], 100 * GIB), Ok(()));
        assert_eq!(check_storage(&s, Role::Owner, 5 * GIB, 0, true), Ok(()));
    }

    #[test]
    fn size_keys_follow_the_source_and_destination() {
        let torrent = settings(&[("TORRENT_LIMIT", OptionValue::Float(1.0))]);
        assert_eq!(size_keys(&spec(1), &torrent), ["TORRENT_LIMIT"]);
        let leech = TaskSpec { dest: Destination::leech(), ..spec(1) };
        assert_eq!(size_keys(&leech, &torrent), ["TORRENT_LIMIT", "LEECH_LIMIT"]);
        let limits = settings(&[("TORRENT_LIMIT", OptionValue::Float(1.0)), ("DIRECT_LIMIT", OptionValue::Float(9.0))]);
        for (link, engine, key) in [
            ("https://a.test/x.torrent", EngineHint::Auto, "TORRENT_LIMIT"),
            ("https://a.test/x", EngineHint::Named("qbittorrent".into()), "TORRENT_LIMIT"),
            ("https://a.test/x.mkv", EngineHint::Auto, "DIRECT_LIMIT"),
        ] {
            let link = TaskSpec { source: Source::Url(Secret::new(link)), engine, ..spec(1) };
            assert_eq!(size_keys(&link, &limits), [key]);
        }
        let ytdlp = TaskSpec { engine: EngineHint::Named("ytdlp".into()), ..spec(1) };
        let limited = settings(&[("YTDLP_LIMIT", OptionValue::Float(1.0))]);
        assert_eq!(size_keys(&ytdlp, &limited), ["YTDLP_LIMIT"]);
        assert_eq!(size_keys(&ytdlp, &torrent), ["DIRECT_LIMIT"]);
        let jd = TaskSpec { engine: EngineHint::Named("jdownloader".into()), ..spec(1) };
        let jd_limit = settings(&[("JD_LIMIT", OptionValue::Float(1.0))]);
        assert_eq!(size_keys(&jd, &jd_limit), ["JD_LIMIT"]);
    }

    #[test]
    fn a_leech_under_its_limit_is_still_held_to_the_archive_limit() {
        let s = settings(&[("LEECH_LIMIT", OptionValue::Float(4.0)), ("ARCHIVE_LIMIT", OptionValue::Float(1.0))]);
        let opts = TaskOptions { compress: Some(Default::default()), ..TaskOptions::default() };
        let zip = TaskSpec { dest: Destination::leech(), opts, ..spec(1) };
        let refusal = check_size(&s, Role::User, &size_keys(&zip, &s), 2 << 30).expect_err("over ARCHIVE_LIMIT");
        let arg = |name| refusal.args.iter().find(|(k, _)| *k == name).map(|(_, v)| v.as_str());
        assert_eq!((arg("name"), arg("bytes")), (Some("Zip"), Some("1073741824")));
    }

    #[test]
    fn a_source_without_its_own_limit_falls_back_to_direct_limit() {
        let tg = TaskSpec {
            source: Source::TgMessage { chat: ChatRef { chat: 1, thread: None }, message: 1, last: None },
            ..spec(1)
        };
        for unset in [settings(&[]), settings(&[("TORRENT_LIMIT", OptionValue::Float(0.0))])] {
            assert_eq!(size_keys(&spec(1), &unset), ["DIRECT_LIMIT"]);
            assert_eq!(size_keys(&tg, &unset), ["DIRECT_LIMIT"]);
        }
        let direct = settings(&[("DIRECT_LIMIT", OptionValue::Float(1.0))]);
        let refused = check_size(&direct, Role::User, &size_keys(&spec(1), &direct), 50 << 30);
        assert_eq!(refused.map_err(|r| r.key), Err("gate.size_limit"));
    }
}
