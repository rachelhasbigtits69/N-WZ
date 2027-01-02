//! The provider registry, one per provider trait: selection by `Accept`, engine hints and config disabling. `register`,
//! `disable_lacking`: switch off providers missing tools; `pick`: a named provider wins but must accept, else highest
//! `Accept`, first registered on a tie; `downloader`, `uploader`: choose for a task; `plugin`: a downloader plugin that
//! takes the source goes before every engine nobody named; `built_in`: the engine without one; `route`: the preferred
//! engine with fallback; `check_options`: validates provider options.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::Arc;

use rmlx_types::{
    Accept, Destination, Downloader, EngineHint, Provider, SchemaError, Settings, Source, TaskSpec, Uploader,
};
use thiserror::Error;
use tracing::info;

use crate::access::gates::switches;

mod route;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RegistryError {
    #[error("no provider accepts the task")]
    NoneAccepts,
    #[error("provider `{0}` is unknown or disabled")]
    Unavailable(String),
    #[error("provider `{0}` doesn't accept the task")]
    Refused(String),
    #[error("options for `{provider}`: {error}")]
    Options { provider: String, error: SchemaError },
}

impl RegistryError {
    #[must_use]
    pub const fn key(&self) -> &'static str {
        match self {
            Self::NoneAccepts => "registry.none_accepts",
            Self::Unavailable(_) => "registry.unavailable",
            Self::Refused(_) => "registry.refused",
            Self::Options { .. } => "registry.bad_options",
        }
    }
}

pub struct Registry<T: ?Sized> {
    providers: Vec<Arc<T>>,
    disabled: HashSet<String>,
}

impl<T: Provider + ?Sized> fmt::Debug for Registry<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<_> = self.providers.iter().map(|p| p.id()).collect();
        f.debug_struct("Registry").field("providers", &ids).field("disabled", &self.disabled).finish()
    }
}

impl<T: Provider + ?Sized> Registry<T> {
    pub fn new(disabled: impl IntoIterator<Item = String>) -> Self {
        Self { providers: Vec::new(), disabled: disabled.into_iter().collect() }
    }

    pub fn register(&mut self, provider: Arc<T>) {
        self.providers.push(provider);
    }

    pub fn disable_lacking(&mut self, tools: &rmlx_tools::Registry) -> BTreeMap<String, Vec<String>> {
        let missing: BTreeMap<_, _> = self.providers.iter().filter_map(|p| lacking(&**p, tools)).collect();
        self.disabled.extend(missing.keys().cloned());
        missing
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.providers.iter().map(|p| p.id())
    }

    pub fn enabled(&self) -> impl DoubleEndedIterator<Item = &Arc<T>> {
        self.providers.iter().filter(|p| !self.disabled.contains(p.id()))
    }

    pub fn pick(&self, named: Option<&str>, accept: impl Fn(&T) -> Accept) -> Result<Arc<T>, RegistryError> {
        if let Some(name) = named {
            let provider =
                self.enabled().find(|p| p.id() == name).ok_or_else(|| RegistryError::Unavailable(name.into()))?;
            if accept(provider) == Accept::No {
                return Err(RegistryError::Refused(name.into()));
            }
            return Ok(Arc::clone(provider));
        }
        self.enabled()
            .map(|p| (accept(p), p))
            .filter(|(offer, _)| *offer != Accept::No)
            .rev()
            .max_by_key(|(offer, _)| *offer)
            .map(|(_, p)| Arc::clone(p))
            .ok_or(RegistryError::NoneAccepts)
    }
}

impl Registry<dyn Downloader> {
    pub fn downloader(&self, spec: &TaskSpec, settings: &dyn Settings) -> Result<Arc<dyn Downloader>, RegistryError> {
        self.plugin(spec).map_or_else(|| self.built_in(spec, settings), Ok)
    }

    pub fn plugin(&self, spec: &TaskSpec) -> Option<Arc<dyn Downloader>> {
        let asked = spec.opts.stream.is_some() || spec.opts.debrid || spec.opts.real_debrid;
        if asked || spec.engine != EngineHint::Auto {
            return None;
        }
        self.pick(None, |d| if d.plugin() { d.accepts(&spec.source, &spec.engine) } else { Accept::No }).ok()
    }

    pub fn built_in(&self, spec: &TaskSpec, settings: &dyn Settings) -> Result<Arc<dyn Downloader>, RegistryError> {
        let torrent = matches!(spec.source, Source::Magnet(_) | Source::TorrentFile(_));
        let named = match (&spec.source, &spec.engine) {
            _ if torrent && spec.opts.stream.is_some() => Some("torrent"),
            (Source::Ext { provider, .. }, _) | (_, EngineHint::Named(provider)) => Some(provider.as_str()),
            _ => None,
        };
        let auto =
            named.is_none() && matches!(spec.source, Source::Url(_) | Source::Magnet(_) | Source::TorrentFile(_));
        let named = named.or_else(|| self.route(&spec.source, settings));
        let chosen = self.pick(named, |d| {
            if named.is_none() && d.plugin() || auto && switches::command(d.id(), settings).is_err() {
                return Accept::No;
            }
            d.accepts(&spec.source, &spec.engine)
        })?;
        check_options(&*chosen, spec)?;
        Ok(chosen)
    }
}

impl Registry<dyn Downloader> {
    fn route(&self, source: &Source, settings: &dyn Settings) -> Option<&'static str> {
        let (id, fallback) = route::preferred(source, settings)?;
        let on = |id: &str| self.enabled().any(|p| p.id() == id) && switches::command(id, settings).is_ok();
        if on(id) {
            return Some(id);
        }
        if let Some(fallback) = fallback.filter(|f| on(f)) {
            info!(engine = id, fallback, "the configured engine is off or lacks its tool: using the built-in one");
            return Some(fallback);
        }
        self.providers.iter().any(|p| p.id() == id).then_some(id)
    }
}

impl Registry<dyn Uploader> {
    pub fn uploader(&self, spec: &TaskSpec) -> Result<Arc<dyn Uploader>, RegistryError> {
        let named = match &spec.dest {
            Destination::Ext { provider, .. } => Some(provider.as_str()),
            _ => None,
        };
        let chosen = self.pick(named, |u| u.accepts(&spec.dest))?;
        check_options(&*chosen, spec)?;
        Ok(chosen)
    }
}

pub fn lacking<T: Provider + ?Sized>(provider: &T, tools: &rmlx_tools::Registry) -> Option<(String, Vec<String>)> {
    let lacks: Vec<String> =
        provider.requires().iter().filter(|tool| tools.find(tool).is_none()).map(|&tool| tool.to_owned()).collect();
    (!lacks.is_empty()).then(|| (provider.id().to_owned(), lacks))
}

fn check_options<T: Provider + ?Sized>(provider: &T, spec: &TaskSpec) -> Result<(), RegistryError> {
    let id = provider.id();
    let none = BTreeMap::new();
    provider
        .options()
        .validate(spec.opts.provider.get(id).unwrap_or(&none))
        .map_err(|error| RegistryError::Options { provider: id.into(), error })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use async_trait::async_trait;
    use rmlx_types::{
        Accept, Destination, DownloadJob, Downloaded, Downloader, EngineHint, Field, FileSet, Kind, OptionValue,
        Origin, Provider, Schema, SchemaError, Secret, Source, TaskCtx, TaskError, TaskOptions, TaskSpec, UploadJob,
        Uploaded, Uploader, UserId,
    };

    use super::{Registry, RegistryError};

    struct Fake {
        id: &'static str,
        offer: Accept,
    }

    impl Provider for Fake {
        fn id(&self) -> &str {
            self.id
        }
        fn options(&self) -> Schema {
            let field = Field { name: "speed".into(), kind: Kind::Bool, required: false, description: String::new() };
            Schema { fields: vec![field] }
        }
        fn requires(&self) -> &[&str] {
            if self.id == "high" { &["aria2c"] } else { &[] }
        }
        fn plugin(&self) -> bool {
            self.id == "plugged"
        }
    }

    #[async_trait]
    impl Downloader for Fake {
        fn accepts(&self, _: &Source, _: &EngineHint) -> Accept {
            self.offer
        }
        async fn download(&self, _: &DownloadJob, _: &TaskCtx) -> Result<Downloaded, TaskError> {
            Ok(Downloaded::from(FileSet::default()))
        }
    }

    #[async_trait]
    impl Uploader for Fake {
        fn accepts(&self, _: &Destination) -> Accept {
            self.offer
        }
        async fn upload(&self, _: &UploadJob, _: &TaskCtx) -> Result<Uploaded, TaskError> {
            Ok(Uploaded::default())
        }
    }

    fn registry(disabled: &[&str]) -> Registry<dyn Downloader> {
        let mut registry = Registry::<dyn Downloader>::new(disabled.iter().map(|&d| d.into()));
        for (id, offer) in
            [("low", Accept::Yes(1)), ("high", Accept::Yes(5)), ("tie", Accept::Yes(5)), ("no", Accept::No)]
        {
            registry.register(Arc::new(Fake { id, offer }));
        }
        registry
    }

    fn spec(source: Source, engine: EngineHint) -> TaskSpec {
        TaskSpec {
            owner: UserId(1),
            origin: Origin::Api { token: 1 },
            source,
            engine,
            opts: TaskOptions::default(),
            dest: Destination::Mega,
        }
    }

    fn url() -> Source {
        Source::Url(Secret::new("https://example.com/f"))
    }

    struct NoSettings;

    impl rmlx_types::Settings for NoSettings {
        fn get(&self, _: &str) -> Option<OptionValue> {
            None
        }
    }

    fn picked(registry: &Registry<dyn Downloader>, spec: &TaskSpec) -> Result<String, RegistryError> {
        registry.downloader(spec, &NoSettings).map(|d| d.id().to_owned())
    }

    #[test]
    fn highest_priority_wins_and_the_first_registered_breaks_a_tie() {
        assert_eq!(picked(&registry(&[]), &spec(url(), EngineHint::Auto)).as_deref(), Ok("high"));
    }

    #[test]
    fn a_downloader_plugin_goes_first_unless_the_user_named_something() {
        let mut r = registry(&[]);
        r.register(Arc::new(Fake { id: "plugged", offer: Accept::Yes(1) }));
        assert_eq!(picked(&r, &spec(url(), EngineHint::Auto)).as_deref(), Ok("plugged"));
        assert_eq!(picked(&r, &spec(url(), EngineHint::Named("low".into()))).as_deref(), Ok("low"));
        let mut streamed = spec(url(), EngineHint::Auto);
        streamed.opts.debrid = true;
        assert_eq!(picked(&r, &streamed).as_deref(), Ok("high"));
        let built_in = r.built_in(&spec(url(), EngineHint::Auto), &NoSettings).map(|d| d.id().to_owned());
        assert_eq!(built_in.as_deref(), Ok("high"));
    }

    #[test]
    fn a_hint_overrides_priority_but_not_a_refusal() {
        let r = registry(&[]);
        assert_eq!(picked(&r, &spec(url(), EngineHint::Named("low".into()))).as_deref(), Ok("low"));
        assert_eq!(picked(&r, &spec(url(), EngineHint::Named("no".into()))), Err(RegistryError::Refused("no".into())));
        let ext = Source::Ext { provider: "low".into(), params: BTreeMap::new() };
        assert_eq!(picked(&r, &spec(ext, EngineHint::Auto)).as_deref(), Ok("low"));
    }

    #[test]
    fn a_provider_lacking_its_tool_is_disabled_and_reported() {
        let mut r = registry(&[]);
        let tools = rmlx_tools::Registry::discover(rmlx_tools::registry::Roots::default()).unwrap();
        let missing = r.disable_lacking(&tools);
        assert_eq!(missing, BTreeMap::from([("high".to_owned(), vec!["aria2c".to_owned()])]));
        assert_eq!(picked(&r, &spec(url(), EngineHint::Auto)).as_deref(), Ok("tie"));
    }

    #[test]
    fn a_disabled_provider_is_never_picked() {
        let r = registry(&["high", "low"]);
        assert_eq!(picked(&r, &spec(url(), EngineHint::Auto)).as_deref(), Ok("tie"));
        let unavailable = Err(RegistryError::Unavailable("low".into()));
        assert_eq!(picked(&r, &spec(url(), EngineHint::Named("low".into()))), unavailable);
        let ext = Source::Ext { provider: "low".into(), params: BTreeMap::new() };
        assert_eq!(picked(&r, &spec(ext, EngineHint::Auto)), unavailable);
        assert_eq!(
            picked(&registry(&["high", "tie", "low"]), &spec(url(), EngineHint::Auto)),
            Err(RegistryError::NoneAccepts)
        );
    }

    #[test]
    fn bad_options_for_the_chosen_provider_are_refused() {
        let mut task = spec(url(), EngineHint::Auto);
        task.opts.provider.insert("high".into(), BTreeMap::from([("speed".into(), OptionValue::Bool(true))]));
        assert!(registry(&[]).downloader(&task, &NoSettings).is_ok());
        task.opts.provider.insert("high".into(), BTreeMap::from([("speed".into(), OptionValue::Int(3))]));
        let error = RegistryError::Options { provider: "high".into(), error: SchemaError::WrongType("speed".into()) };
        assert_eq!(picked(&registry(&[]), &task), Err(error));
    }

    #[test]
    fn an_ext_destination_names_its_uploader() {
        let mut registry = Registry::<dyn Uploader>::new([]);
        registry.register(Arc::new(Fake { id: "gofile", offer: Accept::Yes(1) }));
        registry.register(Arc::new(Fake { id: "tg", offer: Accept::Yes(9) }));
        let mut task = spec(url(), EngineHint::Auto);
        task.dest = Destination::Ext { provider: "gofile".into(), params: BTreeMap::new() };
        assert_eq!(registry.uploader(&task).map(|u| u.id().to_owned()).as_deref(), Ok("gofile"));
    }
}
