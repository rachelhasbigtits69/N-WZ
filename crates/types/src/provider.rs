//! Provider traits implemented by built-ins and plugins, one job each. `Provider`, `Downloader`, `Uploader`, `Search`:
//! core traits; `TorrentControl`: pause, select, rename; `DaemonOptions`: live daemon settings; `Accept`: routing
//! priority; `Query`, `Hit`: search data.

pub(crate) mod ai;
pub(crate) mod archive;
pub(crate) mod clone;
pub(crate) mod command;
pub(crate) mod ctx;
pub(crate) mod download;
pub(crate) mod media;
pub(crate) mod prompt;
pub(crate) mod remote;
pub(crate) mod resolve;
pub(crate) mod stored;
pub(crate) mod stream;
pub(crate) mod update;
pub(crate) mod upload;

pub use ai::*;
pub use archive::*;
pub use clone::*;
pub use command::*;
pub use ctx::*;
pub use download::*;
pub use media::*;
pub use prompt::*;
pub use remote::*;
pub use resolve::*;
pub use stored::*;
pub use stream::*;
pub use update::*;
pub use upload::*;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::schema::Schema;
use crate::task::leech::BOT_PART_LIMIT;
use crate::task::progress::TorrentStats;
use crate::task::spec::{Destination, EngineHint, Source};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Accept {
    No,
    Yes(u8),
}

pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    fn options(&self) -> Schema {
        Schema::default()
    }
    fn requires(&self) -> &[&str] {
        &[]
    }
    fn plugin(&self) -> bool {
        false
    }
}

#[async_trait]
pub trait TorrentControl: Send + Sync {
    async fn stats(&self, ctx: &TaskCtx) -> Result<TorrentStats, TaskError>;
    async fn pause(&self, ctx: &TaskCtx) -> Result<(), TaskError>;
    async fn resume(&self, ctx: &TaskCtx) -> Result<(), TaskError>;
    async fn files(&self, ctx: &TaskCtx) -> Result<Vec<PromptFile>, TaskError>;
    async fn select(&self, ctx: &TaskCtx, wanted: &[usize]) -> Result<(), TaskError>;
    fn renames(&self) -> bool {
        false
    }
    async fn rename(&self, ctx: &TaskCtx, renames: &[Rename]) -> Result<(), TaskError> {
        let _ = (ctx, renames);
        Err(TaskError::failed("prompt.rename_unsupported", "this engine can't rename"))
    }
}

#[async_trait]
pub trait DaemonOptions: Send + Sync {
    async fn current(&self) -> Result<Vec<(String, String)>, TaskError>;
    async fn apply(&self, options: &[(String, String)]) -> Result<(), TaskError>;
    async fn sync(&self) -> Result<(), TaskError> {
        Err(TaskError::failed("registry.unsupported", "this daemon has no sync"))
    }
}

#[async_trait]
pub trait Downloader: Provider {
    fn accepts(&self, source: &Source, hint: &EngineHint) -> Accept;
    async fn download(&self, job: &DownloadJob, ctx: &TaskCtx) -> Result<Downloaded, TaskError>;
    fn torrent(&self) -> Option<&dyn TorrentControl> {
        None
    }
    fn daemon_options(&self) -> Option<&dyn DaemonOptions> {
        None
    }
    fn adds_stopped(&self) -> bool {
        false
    }
}

#[async_trait]
pub trait Uploader: Provider {
    fn accepts(&self, dest: &Destination) -> Accept;
    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError>;
    async fn preflight(&self, _job: &UploadJob, _stored: &dyn StoredLookup) -> Result<(), TaskError> {
        Ok(())
    }
    fn part_limit(&self, _job: &UploadJob) -> u64 {
        BOT_PART_LIMIT
    }
    async fn existing(&self, _name: &str, _job: &UploadJob, _ctx: &TaskCtx) -> Result<Vec<Link>, TaskError> {
        Ok(Vec::new())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SearchKind {
    Torrent,
    Nzb,
    Drive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    pub text: String,
    pub kind: SearchKind,
    pub site: Option<String>,
    pub limit: u32,
    #[serde(default)]
    pub mode: QueryMode,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueryMode {
    #[default]
    Search,
    Trending,
    Recent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub name: String,
    pub link: String,
    pub size: Option<u64>,
    pub seeders: Option<u32>,
    #[serde(default)]
    pub leechers: Option<u32>,
    #[serde(default)]
    pub page: Option<String>,
    #[serde(default)]
    pub magnet: Option<String>,
    #[serde(default)]
    pub extra: Vec<(String, String)>,
}

#[async_trait]
pub trait Search: Provider {
    fn kinds(&self) -> &[SearchKind];
    async fn search(&self, query: Query) -> Result<Vec<Hit>, TaskError>;
    async fn sites(&self) -> Result<Vec<String>, TaskError> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::ids::TaskId;
    use crate::provider::prompt::{Answer, AskError, Asker, Prompt};
    use crate::schema::Role;
    use crate::task::options::OptionValue;
    use crate::task::progress::Progress;

    #[test]
    fn accept_orders_by_priority_and_no_never_wins() {
        let mut offers = [Accept::Yes(3), Accept::No, Accept::Yes(9), Accept::Yes(0)];
        offers.sort();
        assert_eq!(offers, [Accept::No, Accept::Yes(0), Accept::Yes(3), Accept::Yes(9)]);
    }

    #[derive(Debug)]
    struct Fake;

    impl Provider for Fake {
        fn id(&self) -> &str {
            "fake"
        }
    }

    #[async_trait]
    impl Resolver for Fake {
        fn accepts(&self, _: &Source) -> Accept {
            Accept::Yes(1)
        }
        async fn resolve(&self, _: &Source, _: &TaskCtx) -> Result<Resolution, TaskError> {
            Ok(Resolved::Direct(vec![]).into())
        }
    }

    #[async_trait]
    impl Search for Fake {
        fn kinds(&self) -> &[SearchKind] {
            &[SearchKind::Torrent]
        }
        async fn search(&self, _: Query) -> Result<Vec<Hit>, TaskError> {
            Ok(vec![])
        }
    }

    #[async_trait]
    impl Cloner for Fake {
        fn accepts(&self, _: &Source, _: &Destination) -> Accept {
            Accept::Yes(1)
        }
        async fn copy(&self, _: &CloneJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
            Ok(Uploaded::default())
        }
    }

    #[async_trait]
    impl Remote for Fake {
        fn accepts(&self, _: &RemoteRef) -> bool {
            true
        }
        async fn count(&self, _: &RemoteRef, _: &TaskCtx) -> Result<Count, TaskError> {
            Ok(Count::default())
        }
        async fn delete(&self, _: &RemoteRef, _: &TaskCtx) -> Result<(), TaskError> {
            Ok(())
        }
        async fn search(&self, _: &RemoteQuery, _: &TaskCtx) -> Result<Vec<Entry>, TaskError> {
            Ok(vec![])
        }
        async fn browse(&self, _: &RemoteRef, _: EntryKind, _: Role, _: &TaskCtx) -> Result<Vec<Entry>, TaskError> {
            Ok(vec![])
        }
    }

    #[async_trait]
    impl Account for Fake {
        async fn details(&self, _: &dyn Settings) -> Result<Vec<(String, String)>, TaskError> {
            Ok(vec![])
        }
    }

    #[async_trait]
    impl SeedrLinks for Fake {
        async fn links(
            &self,
            _: &str,
            _: &dyn Settings,
            _: &(dyn Fn(String) + Send + Sync),
        ) -> Result<Vec<Link>, TaskError> {
            Ok(vec![])
        }
    }

    #[async_trait]
    impl Command for Fake {
        fn spec(&self) -> CommandSpec {
            CommandSpec {
                description: String::new(),
                usage: String::new(),
                name: "fake".into(),
                aliases: vec![],
                role: Role::User,
                pending: None,
                needs_input: false,
                attachment: None,
                ai: false,
            }
        }
        async fn run(&self, _: Invocation) -> Result<Reply, TaskError> {
            Ok(Reply::default())
        }
        async fn press(&self, _: Press) -> Result<Response, TaskError> {
            Ok(Response { actions: vec![Action::Delete], ..Response::default() })
        }
    }

    #[test]
    fn every_trait_is_usable_as_a_trait_object() {
        let fake = Fake;
        let _: [&dyn Provider; 6] = [
            &fake as &dyn Resolver,
            &fake as &dyn Search,
            &fake as &dyn Command,
            &fake as &dyn Cloner,
            &fake as &dyn Remote,
            &fake as &dyn Account,
        ];
        let _: &dyn SeedrLinks = &fake;
        assert_eq!(fake.requires(), &[] as &[&str]);
    }

    struct NoSettings;
    impl Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    struct Never;
    #[async_trait]
    impl Asker for Never {
        async fn ask(&self, _: TaskId, _: Prompt) -> Result<Answer, AskError> {
            std::future::pending().await
        }
    }

    fn ctx() -> TaskCtx {
        TaskCtx {
            id: TaskId(1),
            progress: Arc::new(Progress::default()),
            cancel: CancellationToken::new(),
            folder: "downloads/1".into(),
            settings: Arc::new(NoSettings),
            asker: Arc::new(Never),
            files: Arc::new(crate::NoFiles),
            leech: None,
            media: None,
            prober: None,
            sessions: None,
        }
    }

    struct NoRename;

    #[async_trait]
    impl TorrentControl for NoRename {
        async fn stats(&self, _: &TaskCtx) -> Result<TorrentStats, TaskError> {
            Ok(TorrentStats::default())
        }
        async fn pause(&self, _: &TaskCtx) -> Result<(), TaskError> {
            Ok(())
        }
        async fn resume(&self, _: &TaskCtx) -> Result<(), TaskError> {
            Ok(())
        }
        async fn files(&self, _: &TaskCtx) -> Result<Vec<PromptFile>, TaskError> {
            Ok(Vec::new())
        }
        async fn select(&self, _: &TaskCtx, _: &[usize]) -> Result<(), TaskError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_default_rename_refuses() {
        let engine = NoRename;
        assert!(!engine.renames());
        assert_eq!(
            engine.rename(&ctx(), &[]).await,
            Err(TaskError::failed("prompt.rename_unsupported", "this engine can't rename"))
        );
    }
}
