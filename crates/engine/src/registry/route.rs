//! Which downloader a link goes to when no command names one, in WZML-X's order. `preferred`: the source's provider
//! and its fallback when switched off or lacking its tool.

use rmlx_types::{OptionValue, Settings, Source};

pub(super) fn preferred(source: &Source, settings: &dyn Settings) -> Option<(&'static str, Option<&'static str>)> {
    let engine = |key: &str, builtin: &'static str| match settings.get(key) {
        Some(OptionValue::Str(engine)) if engine == "aria2" => ("aria2", Some(builtin)),
        _ => (builtin, None),
    };
    Some(match source {
        Source::TgMessage { .. } | Source::TgPublic { .. } => ("tg-transfer", None),
        Source::DlcFile(_) => ("jdownloader", None),
        Source::NzbFile(_) => ("sabnzbd", None),
        Source::RclonePath(_) => ("rclone", None),
        Source::GDriveId(_) => ("gdrive", None),
        Source::MegaLink(_) => ("mega", None),
        Source::Magnet(_) | Source::TorrentFile(_) => engine("DEFAULT_TORRENT_ENGINE", "torrent"),
        Source::Url(_) => engine("DEFAULT_DIRECT_ENGINE", "http"),
        Source::Bulk(_) | Source::Ext { .. } => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use rmlx_types::{
        Accept, ChatRef, Destination, DownloadJob, Downloaded, Downloader, EngineHint, OptionValue, Origin, Provider,
        Secret, Settings, Source, TaskCtx, TaskError, TaskOptions, TaskSpec, UserId,
    };

    use crate::registry::{Registry, RegistryError};

    struct Engine(&'static str);

    impl Provider for Engine {
        fn id(&self) -> &str {
            self.0
        }
    }

    #[async_trait]
    impl Downloader for Engine {
        fn accepts(&self, source: &Source, _: &EngineHint) -> Accept {
            let takes = match self.0 {
                "http" => matches!(source, Source::Url(_)),
                "torrent" => matches!(source, Source::Magnet(_) | Source::TorrentFile(_)),
                "aria2" => matches!(source, Source::Url(_) | Source::Magnet(_) | Source::TorrentFile(_)),
                "tg-transfer" => matches!(source, Source::TgMessage { .. } | Source::TgPublic { .. }),
                "rclone" => matches!(source, Source::RclonePath(_)),
                "gdrive" => matches!(source, Source::GDriveId(_)),
                _ => false,
            };
            if takes { Accept::Yes(1) } else { Accept::No }
        }
        async fn download(&self, _: &DownloadJob, _: &TaskCtx) -> Result<Downloaded, TaskError> {
            Err(TaskError::Cancelled)
        }
    }

    struct Engines(&'static str);

    impl Settings for Engines {
        fn get(&self, key: &str) -> Option<OptionValue> {
            key.starts_with("DEFAULT_").then(|| OptionValue::Str(self.0.into()))
        }
    }

    struct Aria2Off(bool);

    impl Settings for Aria2Off {
        fn get(&self, key: &str) -> Option<OptionValue> {
            match key {
                "DISABLE_ARIA2" => Some(OptionValue::Bool(self.0)),
                _ => key.starts_with("DEFAULT_").then(|| OptionValue::Str("aria2".into())),
            }
        }
    }

    #[test]
    fn a_switched_off_engine_is_passed_over_when_picked_by_itself() {
        let mut registry = Registry::<dyn Downloader>::new([]);
        for id in ["aria2", "http", "torrent"] {
            registry.register(Arc::new(Engine(id)));
        }
        let table = [
            (Source::Url(Secret::new("https://a/b")), "http"),
            (Source::Magnet("magnet:?xt=urn:btih:a".into()), "torrent"),
            (Source::TorrentFile(vec![1]), "torrent"),
        ];
        for (source, builtin) in table {
            let spec = TaskSpec {
                owner: UserId(1),
                origin: Origin::Api { token: 1 },
                source,
                engine: EngineHint::Auto,
                opts: TaskOptions::default(),
                dest: Destination::Mega,
            };
            let picked = |off| registry.downloader(&spec, &Aria2Off(off)).map(|d| d.id().to_owned());
            assert_eq!((picked(false), picked(true)), (Ok("aria2".into()), Ok(builtin.into())));
        }
        let mut only = Registry::<dyn Downloader>::new([]);
        only.register(Arc::new(Engine("aria2")));
        let spec = TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source: Source::Magnet("magnet:?xt=urn:btih:a".into()),
            engine: EngineHint::Auto,
            opts: TaskOptions::default(),
            dest: Destination::Mega,
        };
        assert!(only.downloader(&spec, &Aria2Off(true)).is_err(), "no other engine: aria2 stays unused");
    }

    #[test]
    fn each_source_goes_where_wzml_x_sends_it() {
        let registry = |disabled: &[&str]| {
            let mut registry = Registry::<dyn Downloader>::new(disabled.iter().map(|&d| d.to_owned()));
            for id in ["aria2", "http", "torrent", "tg-transfer", "rclone", "gdrive"] {
                registry.register(Arc::new(Engine(id)));
            }
            registry
        };
        let chat = ChatRef { chat: -100, thread: None };
        let table: [(Source, &str, &str, &str); 10] = [
            (Source::Url(Secret::new("https://a/b")), "http", "aria2", "http"),
            (Source::Magnet("magnet:?xt=urn:btih:a".into()), "torrent", "aria2", "torrent"),
            (Source::TorrentFile(vec![1]), "torrent", "aria2", "torrent"),
            (Source::TgMessage { chat, message: 1, last: None }, "tg-transfer", "tg-transfer", "tg-transfer"),
            (
                Source::TgPublic { username: "a".into(), message: 1, last: None },
                "tg-transfer",
                "tg-transfer",
                "tg-transfer",
            ),
            (Source::RclonePath("gd:a".into()), "rclone", "rclone", "rclone"),
            (Source::GDriveId("abc".into()), "gdrive", "gdrive", "gdrive"),
            (Source::MegaLink(Secret::new("https://mega.nz/a")), "none", "none", "none"),
            (Source::DlcFile(vec![1]), "none", "none", "none"),
            (Source::NzbFile(vec![1]), "none", "none", "none"),
        ];
        for (source, builtin, aria2, off) in table {
            let spec = TaskSpec {
                owner: UserId(1),
                origin: Origin::Api { token: 1 },
                source: source.clone(),
                engine: EngineHint::Auto,
                opts: TaskOptions::default(),
                dest: Destination::Mega,
            };
            let picked =
                |registry: &Registry<dyn Downloader>, engines| match registry.downloader(&spec, &Engines(engines)) {
                    Ok(d) => d.id().to_owned(),
                    Err(RegistryError::NoneAccepts) => "none".to_owned(),
                    Err(e) => format!("{e:?}"),
                };
            let got = (
                picked(&registry(&[]), "builtin"),
                picked(&registry(&[]), "aria2"),
                picked(&registry(&["aria2"]), "aria2"),
            );
            assert_eq!(got, (builtin.into(), aria2.into(), off.into()), "{source:?}");
        }
    }
}
