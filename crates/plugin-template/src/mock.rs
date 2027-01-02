//! A plugin loaded with fake imports, one fresh instance per call as in the real host. `Mock::load`: rejects bad
//! manifests and unoffered imports; `invoke`, `press`, `accepts`, `resolve`, `release`, `upload`, `kinds`, `search`,
//! `handles`, `extract`, `formats`, `compress`, `download`: call one export each.

use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rmlx_plugin_api::host::command::CommandPre;
use rmlx_plugin_api::host::compressor::CompressorPre;
use rmlx_plugin_api::host::downloader::DownloaderPre;
use rmlx_plugin_api::host::extractor::ExtractorPre;
use rmlx_plugin_api::host::fs::Mode;
use rmlx_plugin_api::host::resolver::ResolverPre;
use rmlx_plugin_api::host::search::SearchPre;
use rmlx_plugin_api::host::types::{
    ArchiveFormat, ButtonPress, CompressJob, Error, ExtractJob, Hit, Invocation, Query, Reply, Resolution, Response,
    SearchKind, Source, TaskFile, UploadJob, Uploaded,
};
use rmlx_plugin_api::host::uploader::UploaderPre;
use rmlx_plugin_api::host::{command, compressor, downloader, extractor, resolver, search, uploader};
use rmlx_plugin_api::manifest::{API, Manifest, PluginKind};
use wasmtime::component::{Component, HasSelf, InstancePre, Linker};
use wasmtime::{Engine, Store};

use crate::fakes::Fakes;
use crate::imports::State;

/// One plugin, loaded with an outside world you control.
///
/// Load it, say in [`fakes`](Self::fakes) what the outside answers, call the plugin, then look at the result and at
/// what `fakes` recorded. As in the bot, each call runs in a new instance: a `static` in the plugin doesn't survive,
/// but `fakes.kv` and the files in the two folders do.
///
/// # Two results
///
/// Most calls give a result in a result. The outer one is the sandbox's: an error there means the plugin crashed, or
/// the call couldn't be made at all, such as for a file that doesn't exist or a plugin of another kind. The inner one
/// is the plugin's own `Result`. So:
///
/// | You expect | Write |
/// |---|---|
/// | Success | `.await.unwrap().unwrap()` |
/// | An error from the plugin | `.await.unwrap().unwrap_err()` |
///
/// `accepts`, `release`, `kinds`, `handles` and `formats` have only the outer one, because the plugin can't return an
/// error there.
///
/// # Await every call to its end
///
/// `fakes` moves into the sandbox during a call and comes back at its end. A call that is dropped halfway, such as by a
/// timeout around it, takes `fakes` with it: load a new `Mock` after that. Nothing stops a plugin that loops for ever.
///
/// # Example
///
/// ```no_run
/// # use rmlx_plugin_template::Mock;
/// # async fn test(mut mock: Mock) {
/// use rmlx_plugin_template::types::Invocation;
///
/// let call = Invocation { command: "hello".into(), args: "you".into(), user: 1, attachment: None };
/// let reply = mock.invoke(&call, None).await.unwrap().unwrap();
/// assert_eq!(reply.text, "Hello <b>you</b>");
/// mock.check_command(&call).await.unwrap();
/// # }
/// ```
pub struct Mock {
    engine: Engine,
    pre: InstancePre<State>,
    pub(crate) manifest: Manifest,
    /// What the outside answers, and what the plugin did. Set it before a call and read it after.
    pub fakes: Fakes,
    root: PathBuf,
}

type Call<T> = wasmtime::Result<Result<T, Error>>;

macro_rules! call {
    ($self:ident, $pre:ident, |$plugin:ident, $store:ident| $body:expr) => {{
        let mut $store = $self.store();
        let out = async {
            let $plugin = $pre::new($self.pre.clone())?.instantiate_async(&mut $store).await?;
            $body.await
        }
        .await;
        $self.fakes = $store.into_data().fakes;
        out
    }};
}

impl Mock {
    /// Loads a built plugin with the text of its `plugin.toml`, and makes its two folders in the system's temporary
    /// folder. They are deleted when the `Mock` is dropped.
    ///
    /// The kind of plugin and its permissions come from the manifest. To test a refusal, load it with a changed
    /// manifest.
    ///
    /// ```no_run
    /// use std::path::Path;
    /// use rmlx_plugin_template::{Mock, build};
    ///
    /// let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    /// let wasm = build(&project.join("Cargo.toml"), "hello").unwrap();
    /// let manifest = std::fs::read_to_string(project.join("plugin.toml")).unwrap();
    /// let mock = Mock::load(&wasm, &manifest).unwrap();
    /// ```
    ///
    /// # Errors
    ///
    /// When the manifest breaks a rule, asks for another `api` than this crate's, the file isn't a WebAssembly
    /// component, or the plugin uses a function its kind doesn't have, such as `ai` in a plugin that isn't a command. A
    /// wrong `kind` in the manifest is noticed here only in that last case. Otherwise the plugin loads and its calls
    /// fail.
    pub fn load(wasm: &Path, manifest: &str) -> wasmtime::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let manifest = Manifest::parse(manifest)?;
        if !API.accepts(manifest.api) {
            wasmtime::bail!("api {} is not this host's {API}", manifest.api);
        }
        let engine = Engine::default();
        let component = Component::from_file(&engine, wasm)?;
        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
        let link = &mut linker;
        match manifest.kind {
            PluginKind::Command => command::Command::add_to_linker::<_, HasSelf<State>>(link, |s| s)?,
            PluginKind::Resolver => resolver::Resolver::add_to_linker::<_, HasSelf<State>>(link, |s| s)?,
            PluginKind::Uploader => uploader::Uploader::add_to_linker::<_, HasSelf<State>>(link, |s| s)?,
            PluginKind::Search => search::Search::add_to_linker::<_, HasSelf<State>>(link, |s| s)?,
            PluginKind::Extractor => extractor::Extractor::add_to_linker::<_, HasSelf<State>>(link, |s| s)?,
            PluginKind::Compressor => compressor::Compressor::add_to_linker::<_, HasSelf<State>>(link, |s| s)?,
            PluginKind::Downloader => downloader::Downloader::add_to_linker::<_, HasSelf<State>>(link, |s| s)?,
        }
        let pre = linker.instantiate_pre(&component)?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("rmlx-mock-{}-{id}", std::process::id()));
        let fakes = Fakes { task_folder: root.join("task"), data_folder: root.join("data"), ..Fakes::default() };
        std::fs::create_dir_all(&fakes.task_folder)?;
        std::fs::create_dir_all(&fakes.data_folder)?;
        Ok(Self { engine, pre, manifest, fakes, root })
    }

    /// The manifest it was loaded with.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn store(&mut self) -> Store<State> {
        let defaults =
            self.manifest.config_schema.iter().filter_map(|(k, s)| Some((k.clone(), s.default.clone()?))).collect();
        let state = State::new(mem::take(&mut self.fakes), self.manifest.permissions.clone(), defaults);
        Store::new(&self.engine, state)
    }

    fn task_files(store: &mut Store<State>, paths: &[&str]) -> wasmtime::Result<Vec<TaskFile>> {
        let folder = store.data().fakes.task_folder.clone();
        let mut files = Vec::new();
        for path in paths {
            let full = folder.join(path);
            let size = std::fs::metadata(&full)?.len();
            files.push(TaskFile { file: store.data_mut().open(&full, Mode::Read)?, path: (*path).into(), size });
        }
        Ok(files)
    }

    /// Sends a command: calls `invoke` of a command plugin.
    ///
    /// `attachment` is a file anywhere on this machine. The plugin gets it as `invocation.attachment`, open for
    /// reading, with its name and size, and no permission is needed. It is always the whole file: the manifest's
    /// `whole_up_to` and `head` aren't applied. The `attachment` you put in `invocation` yourself is used only when
    /// this argument is `None`.
    pub async fn invoke(&mut self, invocation: &Invocation, attachment: Option<&Path>) -> Call<Reply> {
        call!(self, CommandPre, |plugin, store| async {
            let mut invocation = invocation.clone();
            if let Some(path) = attachment {
                let size = std::fs::metadata(path)?.len();
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let file = store.data_mut().open(path, Mode::Read)?;
                invocation.attachment = Some(rmlx_plugin_api::host::types::Attachment { file, name, size });
            }
            plugin.call_invoke(&mut store, &invocation).await
        })
    }

    /// Presses a button: calls `press` of a command plugin with the button's data and the user who pressed it.
    pub async fn press(&mut self, press: &ButtonPress) -> Call<Response> {
        call!(self, CommandPre, |plugin, store| plugin.call_press(&mut store, press))
    }

    /// Asks whether a resolver or downloader plugin takes `source`: its priority, or `None`.
    ///
    /// The plugin is always asked. In the bot, a resolver is asked only about links whose host is in the manifest's
    /// `domains`.
    pub async fn accepts(&mut self, source: &Source) -> wasmtime::Result<Option<u8>> {
        match self.manifest.kind {
            PluginKind::Downloader => {
                call!(self, DownloaderPre, |plugin, store| plugin.call_accepts(&mut store, source))
            }
            _ => call!(self, ResolverPre, |plugin, store| plugin.call_accepts(&mut store, source)),
        }
    }

    /// Turns a link into what the bot can download: calls `resolve` of a resolver plugin.
    pub async fn resolve(&mut self, source: &Source) -> Call<Resolution> {
        call!(self, ResolverPre, |plugin, store| plugin.call_resolve(&mut store, source))
    }

    /// Tells a resolver plugin that a download failed: calls `release` with the `release` text of an earlier
    /// [`Resolution`](crate::types::Resolution).
    pub async fn release(&mut self, handle: &str) -> wasmtime::Result<()> {
        call!(self, ResolverPre, |plugin, store| plugin.call_release(&mut store, handle))
    }

    /// Uploads files: calls `upload` of an uploader plugin.
    ///
    /// `files` are paths in the [task folder](Fakes::task_folder), written there before the call. `name` is the task's
    /// name. `destination` is what the bot's settings say for this host, usually `None`.
    ///
    /// ```no_run
    /// # use rmlx_plugin_template::Mock;
    /// # async fn test(mut mock: Mock) {
    /// std::fs::write(mock.fakes.task_folder.join("a.txt"), "hello").unwrap();
    /// let uploaded = mock.upload(&["a.txt"], "My files", None).await.unwrap().unwrap();
    /// assert_eq!(uploaded.links.len(), 1);
    /// # }
    /// ```
    ///
    /// A path that doesn't exist is an error of the outer result: the plugin isn't called.
    pub async fn upload(&mut self, files: &[&str], name: &str, destination: Option<&str>) -> Call<Uploaded> {
        call!(self, UploaderPre, |plugin, store| async {
            let files = Self::task_files(&mut store, files)?;
            let job = UploadJob { files, name: name.into(), destination: destination.map(String::from) };
            plugin.call_upload(&mut store, &job).await
        })
    }

    /// Asks a search plugin what it can search for.
    pub async fn kinds(&mut self) -> wasmtime::Result<Vec<SearchKind>> {
        call!(self, SearchPre, |plugin, store| plugin.call_kinds(&mut store))
    }

    /// Searches: calls `search` of a search plugin. All hits come back, also those over `query.limit`, which the bot
    /// would cut.
    pub async fn search(&mut self, query: &Query) -> Call<Vec<Hit>> {
        call!(self, SearchPre, |plugin, store| plugin.call_search(&mut store, query))
    }

    /// Asks whether an extractor plugin takes `file`, a path in the [task folder](Fakes::task_folder): its priority, or
    /// `None`.
    ///
    /// The file must exist, and the plugin gets it open for reading. In the bot it gets only the name and the size, so
    /// don't read it in `handles`.
    pub async fn handles(&mut self, file: &str) -> wasmtime::Result<Option<u8>> {
        call!(self, ExtractorPre, |plugin, store| async {
            let file = Self::task_files(&mut store, &[file])?.remove(0);
            plugin.call_handles(&mut store, &file).await
        })
    }

    /// Unpacks `file` into the folder `into`: calls `extract` of an extractor plugin. Both are paths in the [task
    /// folder](Fakes::task_folder).
    ///
    /// Make the folder `into` first; the mock doesn't. `limit` is always `None`.
    pub async fn extract(&mut self, file: &str, into: &str, password: Option<&str>) -> Call<Vec<TaskFile>> {
        call!(self, ExtractorPre, |plugin, store| async {
            let archive = Self::task_files(&mut store, &[file])?.remove(0);
            let job = ExtractJob { archive, into: into.into(), password: password.map(String::from), limit: None };
            plugin.call_extract(&mut store, &job).await
        })
    }

    /// Asks a compressor plugin which archive formats it makes.
    pub async fn formats(&mut self) -> wasmtime::Result<Vec<ArchiveFormat>> {
        call!(self, CompressorPre, |plugin, store| plugin.call_formats(&mut store))
    }

    /// Packs `source`, a file or folder, into the file `output`: calls `compress` of a compressor plugin. All paths are
    /// in the [task folder](Fakes::task_folder).
    ///
    /// `files` are the files of `source`, open for reading. Give none, as the bot does. `volume_size` is always `None`.
    pub async fn compress(
        &mut self,
        files: &[&str],
        source: &str,
        output: &str,
        format: ArchiveFormat,
        password: Option<&str>,
    ) -> Call<Vec<TaskFile>> {
        call!(self, CompressorPre, |plugin, store| async {
            let files = Self::task_files(&mut store, files)?;
            let (source, output, password) = (source.into(), output.into(), password.map(String::from));
            let job = CompressJob { files, source, output, format, password, volume_size: None };
            plugin.call_compress(&mut store, &job).await
        })
    }

    /// Downloads `source` into the [task folder](Fakes::task_folder): calls `download` of a downloader plugin.
    ///
    /// The files come back as the plugin names them. The bot also checks that each one is there; do that in the test.
    pub async fn download(&mut self, source: &Source) -> Call<Vec<TaskFile>> {
        call!(self, DownloaderPre, |plugin, store| plugin.call_download(&mut store, source))
    }
}

impl std::fmt::Debug for Mock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mock").field("plugin", &self.manifest.name).field("fakes", &self.fakes).finish_non_exhaustive()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
