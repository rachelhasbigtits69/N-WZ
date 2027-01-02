//! What a frontend builds and the core runs. `TaskSpec`; `Origin`: where it started; `Source`: links kept secret;
//! `Destination`, `EngineHint`; `TgTarget`: parses chat targets; `CloneFilter`, `CloneKinds`: what to clone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::{ChatRef, UserId};
use crate::secret::Secret;
use crate::task::options::{OptionValue, TaskOptions};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    Telegram {
        chat: ChatRef,
        message: i64,
    },
    Web {
        session: Secret,
    },
    Rss {
        #[serde(default)]
        title: String,
        #[serde(default)]
        chat: Option<ChatRef>,
        #[serde(default)]
        message: i64,
    },
    Api {
        token: u64,
    },
}

impl Origin {
    #[must_use]
    pub const fn telegram(&self) -> Option<(ChatRef, i64)> {
        match self {
            Self::Telegram { chat, message } | Self::Rss { chat: Some(chat), message, .. } => Some((*chat, *message)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Url(Secret),
    Magnet(String),
    TorrentFile(Vec<u8>),
    NzbFile(Vec<u8>),
    DlcFile(Vec<u8>),
    TgMessage {
        chat: ChatRef,
        message: i64,
        #[serde(default)]
        last: Option<i64>,
    },
    TgPublic {
        username: String,
        message: i64,
        #[serde(default)]
        last: Option<i64>,
    },
    RclonePath(String),
    GDriveId(String),
    MegaLink(Secret),
    Bulk(Vec<Source>),
    Ext {
        provider: String,
        params: BTreeMap<String, OptionValue>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineHint {
    #[default]
    Auto,
    Named(String),
    Clone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Destination {
    Telegram {
        chat: Option<TgTarget>,
        copy: Option<TgTarget>,
        pm: Option<i64>,
    },
    GDrive {
        id: Option<String>,
        index: Option<String>,
    },
    Rclone {
        path: Option<String>,
    },
    Named(String),
    Mega,
    YouTube,
    TgClone {
        #[serde(default)]
        chats: Vec<TgTarget>,
        #[serde(default)]
        filter: CloneFilter,
        #[serde(default)]
        forward: bool,
        #[serde(default)]
        pm: Option<i64>,
    },
    Hosts(Vec<String>),
    Ext {
        provider: String,
        params: BTreeMap<String, OptionValue>,
    },
}

impl Destination {
    #[must_use]
    pub const fn leech() -> Self {
        Self::Telegram { chat: None, copy: None, pm: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TgTarget {
    Chat(ChatRef),
    Username { name: String, thread: Option<i64> },
    Pm,
    Named(String),
}

impl TgTarget {
    #[must_use]
    pub fn parse(value: &str) -> Self {
        let (chat, thread) = value.split_once('|').unwrap_or((value, ""));
        let (chat, thread) = (chat.trim(), thread.trim());
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let thread = if digits(thread) { thread.parse().ok() } else { None };
        if digits(chat.strip_prefix('-').unwrap_or(chat))
            && let Ok(chat) = chat.parse()
        {
            return Self::Chat(ChatRef { chat, thread });
        }
        Self::Username { name: chat.trim_start_matches('@').into(), thread }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneFilter {
    pub kinds: CloneKinds,
    pub excluded: Vec<String>,
    pub include_name: Option<String>,
    pub exclude_name: Option<String>,
    pub include_caption: Option<String>,
    pub exclude_caption: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloneKinds {
    #[default]
    All,
    Doc,
    Med,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskSpec {
    pub owner: UserId,
    pub origin: Origin,
    pub source: Source,
    pub engine: EngineHint,
    pub opts: TaskOptions,
    pub dest: Destination,
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use proptest::prelude::*;

    use super::{CloneFilter, CloneKinds, Destination, EngineHint, Origin, Source, TaskSpec, TgTarget};
    use crate::ids::{ChatRef, UserId};
    use crate::secret::Secret;
    use crate::task::options::{Archive, OptionValue, Screenshots, Seed, TaskOptions};

    fn spec(url: String, name: String, password: String, split: u64, multi: u32) -> TaskSpec {
        let params = BTreeMap::from([(
            "folder".to_owned(),
            OptionValue::List(vec![OptionValue::Str(name.clone()), OptionValue::Int(7)]),
        )]);
        TaskSpec {
            owner: UserId(42),
            origin: Origin::Telegram { chat: ChatRef { chat: -100, thread: Some(3) }, message: 9 },
            source: Source::Bulk(vec![Source::Url(Secret::new(url)), Source::Magnet("magnet:?xt=urn:btih:abc".into())]),
            engine: EngineHint::Named("aria2".into()),
            opts: TaskOptions {
                name: Some(name),
                split_size: Some(split),
                multi,
                compress: Some(Archive { password: Some(Secret::new(password)) }),
                seed: Some(Seed { ratio: Some(1.5), minutes: None }),
                screenshots: Some(Screenshots::default()),
                ..TaskOptions::default()
            },
            dest: Destination::Ext { provider: "gofile".into(), params },
        }
    }

    #[test]
    fn each_tg_target_round_trips() {
        use super::TgTarget;
        let targets = [
            TgTarget::Chat(ChatRef { chat: -100, thread: Some(5) }),
            TgTarget::Username { name: "chan".into(), thread: None },
            TgTarget::Pm,
            TgTarget::Named("films".into()),
        ];
        for target in targets {
            let dest = Destination::Telegram { chat: Some(target.clone()), copy: Some(target), pm: Some(7) };
            assert_eq!(serde_json::from_str::<Destination>(&serde_json::to_string(&dest).unwrap()).unwrap(), dest);
        }
    }

    proptest! {
        #[test]
        fn task_spec_round_trips_through_serde(
            url in ".*", name in ".*", password in ".*", split in any::<u64>(), multi in any::<u32>()
        ) {
            let original = spec(url, name, password, split, multi);
            let json = serde_json::to_string(&original).expect("serializes");
            let back: TaskSpec = serde_json::from_str(&json).expect("deserializes");
            prop_assert_eq!(back, original);
        }
    }

    #[test]
    fn debug_output_hides_links_and_passwords() {
        let task = spec("https://u:hunter2@example.com/f".into(), "n".into(), "zip-pass".into(), 1, 0);
        let printed = format!("{task:?}");
        assert!(!printed.contains("hunter2") && !printed.contains("zip-pass"), "{printed}");
    }

    #[test]
    fn every_new_destination_and_hint_round_trips() {
        let mut task = spec("https://x/f".into(), "n".into(), "pw".into(), 1, 0);
        task.engine = EngineHint::Clone;
        for dest in [
            Destination::Hosts(vec!["gofile".into(), "pixeldrain".into()]),
            Destination::TgClone {
                chats: vec![TgTarget::Named("films".into())],
                filter: CloneFilter {
                    kinds: CloneKinds::Med,
                    excluded: vec!["mkv".into()],
                    include_name: Some("^a".into()),
                    ..CloneFilter::default()
                },
                forward: true,
                pm: Some(5),
            },
        ] {
            task.dest = dest;
            let json = serde_json::to_string(&task).unwrap();
            assert_eq!(serde_json::from_str::<TaskSpec>(&json).unwrap(), task);
        }
        task.dest = Destination::Mega;
        task.origin =
            Origin::Rss { title: "news".into(), chat: Some(ChatRef { chat: -100, thread: None }), message: 7 };
        let json = serde_json::to_string(&task).unwrap();
        assert_eq!(serde_json::from_str::<TaskSpec>(&json).unwrap(), task);
        assert_eq!(task.origin.telegram(), Some((ChatRef { chat: -100, thread: None }, 7)));
    }

    #[test]
    fn a_stored_spec_from_before_phase_8_still_loads() {
        let task = spec("https://x/f".into(), "n".into(), "pw".into(), 1, 0);
        let mut json = serde_json::to_value(&task).unwrap();
        json["dest"] = serde_json::json!({"TgClone": {"chat": {"chat": -100, "thread": null}}});
        json["origin"] = serde_json::json!({"Rss": {"feed": 4}});
        json["opts"].as_object_mut().unwrap().remove("sync");
        let loaded: TaskSpec = serde_json::from_value(json).unwrap();
        assert_eq!(
            loaded.dest,
            Destination::TgClone { chats: vec![], filter: CloneFilter::default(), forward: false, pm: None }
        );
        assert_eq!(loaded.origin, Origin::Rss { title: String::new(), chat: None, message: 0 });
        assert_eq!(loaded.origin.telegram(), None, "an old record has no message to answer in");
    }
}
