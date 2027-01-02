//! Chooses the `rclone.conf` for a path: `mrcc:` is the user's own, otherwise the bot's, which needs owner authority.
//! `Target::parse`; `Config::open`, `load`: copy it into the task folder, deleted on drop; `reach`, `private`: refuse a
//! remote of the user's own config on a server they may not reach; `remotes`, `remote`, `get`: read it; `Debug` never
//! shows values.

use std::path::PathBuf;

use rmlx_types::options::rclone_conf;
use rmlx_types::{FileScope, OptionValue, Role, StoredFile, TaskCtx, TaskError, UserId};

pub(crate) const OWN: &str = "mrcc:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub own: bool,
    pub remote: String,
    pub path: String,
}

impl Target {
    #[must_use]
    pub fn parse(link: &str) -> Option<Self> {
        let (own, rest) = link.strip_prefix(OWN).map_or((false, link), |rest| (true, rest));
        let (remote, path) = rest.split_once(':')?;
        (!remote.is_empty()).then(|| Self { own, remote: remote.to_owned(), path: path.to_owned() })
    }
}

type Section = (String, Vec<(String, String)>);

pub(crate) struct Config {
    pub path: PathBuf,
    sections: Vec<Section>,
}

impl Config {
    pub(crate) async fn open(ctx: &TaskCtx, own: bool, owner_cloud: bool, owner: UserId) -> Result<Self, TaskError> {
        let (scope, name) = if own {
            (FileScope::Own, file_name(true, owner))
        } else if owner_cloud {
            (FileScope::Bot, file_name(false, owner))
        } else {
            return Err(TaskError::with_args("gate.owner_cloud", &[("prefix", OWN)], "the bot's rclone.conf"));
        };
        let Some(path) = ctx.files.copy_in(StoredFile::RcloneConf, scope).await? else {
            return Err(TaskError::with_args("dl_rclone.no_config", &[("path", name.as_str())], "not stored"));
        };
        let mut config = Self { sections: Vec::new(), path };
        let text = tokio::fs::read_to_string(&config.path).await.map_err(|e| {
            TaskError::with_args("dl_rclone.no_config", &[("path", name.as_str())], format!("unreadable: {e}"))
        })?;
        if own {
            rclone_conf::check(&text).map_err(|option| refused(&option))?;
        }
        config.sections = sections(&text);
        Ok(config)
    }

    pub async fn load(
        ctx: &TaskCtx,
        target: &Target,
        owner_cloud: bool,
        owner: UserId,
        role: Role,
    ) -> Result<Self, TaskError> {
        let config = Self::open(ctx, target.own, owner_cloud, owner).await?;
        if config.remote(&target.remote).is_none() {
            let name = file_name(target.own, owner);
            let args = [("path", name.as_str()), ("remote", target.remote.as_str())];
            return Err(TaskError::with_args("dl_rclone.no_remote", &args, "no such section"));
        }
        config.reach(ctx, target, role).await?;
        Ok(config)
    }

    pub async fn reach(&self, ctx: &TaskCtx, target: &Target, role: Role) -> Result<(), TaskError> {
        if !target.own {
            return Ok(());
        }
        let text = tokio::fs::read_to_string(&self.path).await.map_err(|e| {
            TaskError::with_args("dl_rclone.no_config", &[("path", "rclone.conf")], format!("unreadable: {e}"))
        })?;
        match private(&text, &target.remote, role, ctx.settings.get("ALLOW_PRIVATE_URLS")).await {
            Some(option) => Err(refused(&option)),
            None => Ok(()),
        }
    }

    pub(crate) fn remotes(&self) -> impl Iterator<Item = &str> {
        self.sections.iter().map(|(name, _)| name.as_str())
    }

    #[must_use]
    pub fn remote(&self, name: &str) -> Option<&[(String, String)]> {
        self.sections.iter().find(|(section, _)| section == name).map(|(_, keys)| keys.as_slice())
    }

    #[must_use]
    pub fn get(&self, remote: &str, key: &str) -> Option<&str> {
        self.remote(remote)?.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<_> = self.sections.iter().map(|(name, _)| name).collect();
        f.debug_struct("Config").field("path", &self.path).field("sections", &names).finish()
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        _ = std::fs::remove_file(&self.path);
    }
}

fn refused(option: &str) -> TaskError {
    TaskError::with_args("gate.option_refused", &[("option", option)], "rclone.conf")
}

async fn private(conf: &str, remote: &str, role: Role, allowed: Option<OptionValue>) -> Option<String> {
    for (option, host) in rclone_conf::hosts(conf, remote).ok()? {
        let Ok(url) = rmlx_net::Url::parse(&format!("http://{host}/")) else { return Some(option) };
        if rmlx_net::check_link(&url, role, allowed == Some(OptionValue::Bool(true))).await.is_err() {
            return Some(option);
        }
    }
    None
}

fn file_name(own: bool, owner: UserId) -> String {
    if own { format!("rclone/{}.conf", owner.0) } else { "rclone.conf".to_owned() }
}

fn sections(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', ';'])) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.trim().to_owned(), Vec::new()));
        } else if let (Some((key, value)), Some((_, keys))) = (line.split_once('='), sections.last_mut()) {
            keys.push((key.trim().to_lowercase(), value.trim().to_owned()));
        }
    }
    sections
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use rmlx_types::{FileScope, OptionValue, Role, StoredFile, TaskError, TaskFiles, UserId};

    use super::{Config, Target};

    struct Files {
        dir: PathBuf,
        conf: Option<&'static str>,
        asked: Mutex<Vec<FileScope>>,
    }

    #[test]
    fn a_config_never_shows_its_secrets() {
        let secret = r#"{"access_token":"ya29.secret","refresh_token":"1//secret"}"#;
        let config = super::Config {
            path: std::path::PathBuf::from("does-not-exist.conf"),
            sections: vec![("gd".into(), vec![("type".into(), "drive".into()), ("token".into(), secret.into())])],
        };
        let shown = format!("{config:?}");
        assert!(shown.contains("gd") && !shown.contains("secret"), "{shown}");
    }

    #[async_trait]
    impl TaskFiles for Files {
        async fn copy_in(&self, _: StoredFile, scope: FileScope) -> Result<Option<PathBuf>, TaskError> {
            self.asked.lock().unwrap().push(scope);
            let path = self.dir.join("rclone.conf");
            Ok(self.conf.map(|conf| std::fs::write(&path, conf).map(|()| path).unwrap()))
        }
    }

    async fn load(
        link: &str,
        conf: Option<&'static str>,
        owner_cloud: bool,
    ) -> (Result<Config, TaskError>, Vec<FileScope>) {
        let env = rmlx_testkit::Env::start().await.unwrap();
        let files = Arc::new(Files { dir: env.folder(), conf, asked: Mutex::default() });
        let ctx = rmlx_types::TaskCtx { files: files.clone(), ..env.ctx() };
        let out = Config::load(&ctx, &Target::parse(link).unwrap(), owner_cloud, UserId(7), Role::User).await;
        let asked = files.asked.lock().unwrap().clone();
        (out, asked)
    }

    fn key(out: Result<Config, TaskError>) -> (String, Vec<(String, String)>) {
        match out {
            Err(TaskError::Failed { key, args, .. }) => (key, args),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn a_users_config_never_reaches_a_private_server() {
        for lines in
            ["type = http\nurl = http://169.254.169.254/", "type = s3\nendpoint = localhost:9000", "type = sia"]
        {
            let conf = format!("[nas]\n{lines}\n");
            let private =
                async |role, allowed| super::private(&conf, "nas", role, Some(OptionValue::Bool(allowed))).await;
            assert!(private(Role::User, false).await.is_some(), "{lines}");
            assert_eq!(private(Role::User, true).await, None);
            assert_eq!(private(Role::Owner, false).await, None);
        }
        let nas = "[nas]\ntype = sftp\nhost = 192.168.1.5\n";
        let (refusal, args) = key(load("mrcc:nas:x", Some(nas), false).await.0);
        assert_eq!((refusal.as_str(), args[0].1.as_str()), ("gate.option_refused", "nas.host"));
        let mixed = "[nas]\ntype = sftp\nhost = 192.168.1.5\n[gd]\ntype = drive\n[cr]\ntype = crypt\nremote = nas:x\n";
        assert!(load("mrcc:gd:x", Some(mixed), false).await.0.is_ok(), "another remote's server doesn't matter");
        assert_eq!(key(load("mrcc:cr:x", Some(mixed), false).await.0).1[0].1, "nas.host");
        assert!(load("nas:x", Some(nas), true).await.0.is_ok(), "the owner's config may name a private server");
    }

    #[tokio::test]
    async fn a_typed_path_names_only_a_section_of_the_config() {
        let conf = "[gd]\ntype = drive\n";
        for path in
            ["mrcc:gd,root_folder_id=x:a", "mrcc:gd,global.metadata_mapper=id:a", "mrcc::local:/etc", "mrcc:/etc:a"]
        {
            match Target::parse(path) {
                Some(target) => {
                    assert_ne!(target.remote, "gd");
                    assert_eq!(key(load(path, Some(conf), false).await.0).0, "dl_rclone.no_remote", "{path}");
                }
                None => assert!(path.starts_with("mrcc::")),
            }
        }
    }

    #[test]
    fn mrcc_is_the_users_own_and_the_rest_the_bots() {
        assert_eq!(Target::parse("mrcc:gd:a/b"), Some(Target { own: true, remote: "gd".into(), path: "a/b".into() }));
        assert_eq!(Target::parse("gd:").map(|t| t.own), Some(false));
        assert_eq!(Target::parse("rcl"), None);
        assert_eq!(Target::parse("mrcc::x"), None);
    }

    #[tokio::test]
    async fn the_config_path_follows_the_prefix_and_the_authority() {
        let conf = "[gd]\ntype = drive\nTeam_Drive = 0A\n";
        let (out, asked) = load("mrcc:gd:x", Some(conf), false).await;
        assert_eq!(out.unwrap().get("gd", "team_drive"), Some("0A"));
        assert_eq!(asked, [FileScope::Own]);
        let (out, asked) = load("gd:x", Some(conf), true).await;
        assert!(out.is_ok());
        assert_eq!(asked, [FileScope::Bot]);

        let (out, asked) = load("gd:x", Some(conf), false).await;
        assert_eq!(key(out).0, "gate.owner_cloud");
        assert!(asked.is_empty());
        let (key_, args) = key(load("mrcc:gd:x", None, false).await.0);
        assert_eq!((key_.as_str(), args[0].1.as_str()), ("dl_rclone.no_config", "rclone/7.conf"));
        let (key_, args) = key(load("mrcc:other:x", Some(conf), false).await.0);
        assert_eq!((key_.as_str(), args[1].1.as_str()), ("dl_rclone.no_remote", "other"));
    }
}
