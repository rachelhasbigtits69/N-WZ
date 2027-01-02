//! The resolve step before the downloader: AllDebrid, Seedr and direct-link resolvers; the task keeps its source, so
//! restarts resolve again. `resolve`: picks and runs a resolver; `Releases`: gives each handle back once; `unforced`:
//! AllDebrid and Seedr only when flagged, and Real-Debrid gets a torrent only with `-rd`; `torrent_file`: fetches a
//! `.torrent`; `is_page`: HEAD says it is a page; `needs`: names a missing plugin; `folder`: resolves nested links to
//! a depth limit; `direct`: one or several files.

pub(crate) mod direct;
mod needs;

use std::sync::Arc;
use std::time::Duration;

use rmlx_types::{
    Accept, DirectFile, EngineHint, OptionValue, Resolution, Resolved, Resolver, Role, Secret, Source, TaskCtx,
    TaskError, TaskSpec,
};
use tracing::{info, warn};

use crate::registry::Registry;

const ALLDEBRID: &str = "alldebrid";
const REAL_DEBRID: &str = "real_debrid";
pub(crate) const SEEDR: &str = "seedr";
const DEPTH: usize = 3;
const HEAD_TIMEOUT: Duration = Duration::from_secs(15);
const TORRENT_TIMEOUT: Duration = Duration::from_secs(60);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub(crate) struct Fetch {
    pub spec: TaskSpec,
    pub files: Vec<DirectFile>,
}

#[derive(Default)]
pub(crate) struct Releases(Vec<(Arc<dyn Resolver>, String)>);

impl Releases {
    pub(crate) async fn release(self) {
        for (resolver, handle) in self.0 {
            if tokio::time::timeout(RELEASE_TIMEOUT, resolver.release(&handle)).await.is_err() {
                warn!(resolver = resolver.id(), "release timed out");
            }
        }
    }
}

pub(crate) async fn resolve(
    resolvers: &Registry<dyn Resolver>,
    spec: &TaskSpec,
    role: Role,
    ctx: &TaskCtx,
    releases: &mut Releases,
) -> Result<Fetch, TaskError> {
    let named = match () {
        () if spec.opts.debrid => Some(ALLDEBRID),
        () if spec.opts.real_debrid => Some(REAL_DEBRID),
        () => None,
    };
    let debrid = named.filter(|_| match spec.source {
        Source::Url(_) => spec.engine == EngineHint::Auto,
        Source::Magnet(_) | Source::TorrentFile(_) => true,
        _ => false,
    });
    let resolved = if let Some(id) = debrid {
        let resolver = resolvers.pick(Some(id), |r| r.accepts(&spec.source)).map_err(|e| needs::debrid(id, &e))?;
        call(resolver, &spec.source, ctx, releases).await?
    } else if spec.engine == EngineHint::Named(SEEDR.into()) {
        let seedr = resolvers
            .pick(Some(SEEDR), |r| r.accepts(&spec.source))
            .map_err(|e| TaskError::with_args("pipeline.debrid", &[("id", SEEDR)], e.to_string()))?;
        let Resolution { resolved, release } = seedr.resolve(&spec.source, ctx).await?;
        releases.0.extend(release.map(|handle| (seedr, handle)));
        Some(resolved)
    } else if let (EngineHint::Auto, Source::Url(url)) = (&spec.engine, &spec.source)
        && let Ok(resolver) = resolvers.pick(None, |r| unforced(r, &spec.source))
        && is_page(url, role, ctx).await
    {
        call(resolver, &spec.source, ctx, releases).await?
    } else if let (EngineHint::Auto, Source::Url(url)) = (&spec.engine, &spec.source)
        && let Some(missing) = needs::page(url.expose())
        && resolvers.pick(None, |r| unforced(r, &spec.source)).is_err()
        && is_page(url, role, ctx).await
    {
        return Err(missing);
    } else {
        None
    };
    let mut fetch = Fetch { spec: spec.clone(), files: Vec::new() };
    let source = match resolved {
        None => return Ok(fetch),
        Some(Resolved::Direct(files)) => return direct(fetch, files),
        Some(Resolved::Folder(links)) => return direct(fetch, folder(resolvers, links, ctx, releases).await?),
        Some(Resolved::Magnet(magnet)) => Source::Magnet(magnet),
        Some(Resolved::Torrent(bytes)) => Source::TorrentFile(bytes),
        Some(Resolved::Nzb(bytes)) => Source::NzbFile(bytes),
    };
    fetch.spec.source = source;
    fetch.spec.engine = EngineHint::Auto;
    Ok(fetch)
}

fn unforced(resolver: &dyn Resolver, source: &Source) -> Accept {
    if resolver.id() == ALLDEBRID || resolver.id() == SEEDR { Accept::No } else { resolver.accepts(source) }
}

pub(crate) async fn torrent_file(url: &str, role: Role, ctx: &TaskCtx) -> Result<Vec<u8>, TaskError> {
    let fetched = tokio::time::timeout(TORRENT_TIMEOUT, get_torrent(url, role, ctx)).await;
    let timeout = |_| TaskError::with_args("pipeline.resolve_failed", &[("error", "timed out")], "timed out");
    fetched.map_err(timeout)?
}

async fn get_torrent(url: &str, role: Role, ctx: &TaskCtx) -> Result<Vec<u8>, TaskError> {
    const MAX: usize = 16 << 20;
    let failed = |e: String| TaskError::with_args("pipeline.resolve_failed", &[("error", &e)], e.clone());
    let private = ctx.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    let client = rmlx_net::Client::guarded(role, private).map_err(|e| failed(e.to_string()))?;
    let mut response = client.get(url).await.map_err(|e| failed(e.to_string()))?;
    if !response.status().is_success() {
        return Err(failed(format!("HTTP {}", response.status().as_u16())));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| failed(rmlx_net::Error::from(e).to_string()))? {
        if body.len() + chunk.len() > MAX {
            return Err(failed("not a .torrent file".into()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn call(
    resolver: Arc<dyn Resolver>,
    source: &Source,
    ctx: &TaskCtx,
    releases: &mut Releases,
) -> Result<Option<Resolved>, TaskError> {
    match resolver.resolve(source, ctx).await {
        Ok(Resolution { resolved, release }) => {
            releases.0.extend(release.map(|handle| (Arc::clone(&resolver), handle)));
            Ok(Some(resolved))
        }
        Err(TaskError::Failed { detail, .. }) if detail.starts_with("ERROR:") => {
            Err(TaskError::with_args("pipeline.resolve_failed", &[("error", &detail)], detail.clone()))
        }
        Err(TaskError::Cancelled) => Err(TaskError::Cancelled),
        Err(error) => {
            info!(resolver = resolver.id(), %error, "keeping the link");
            Ok(None)
        }
    }
}

async fn is_page(url: &Secret, role: Role, ctx: &TaskCtx) -> bool {
    let private = ctx.settings.get("ALLOW_PRIVATE_URLS") == Some(OptionValue::Bool(true));
    let Ok(client) = rmlx_net::Client::guarded(role, private) else { return true };
    let content_type = match tokio::time::timeout(HEAD_TIMEOUT, client.head(url.expose())).await {
        Ok(Ok(response)) => response.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_owned),
        _ => None,
    };
    content_type.is_none_or(|t| t.starts_with("text/html") || t.starts_with("text/plain"))
}

async fn folder(
    resolvers: &Registry<dyn Resolver>,
    links: Vec<Secret>,
    ctx: &TaskCtx,
    releases: &mut Releases,
) -> Result<Vec<DirectFile>, TaskError> {
    let mut files = Vec::new();
    let mut todo: Vec<_> = links.into_iter().rev().map(|link| (link, 1)).collect();
    while let Some((link, depth)) = todo.pop() {
        let source = Source::Url(link);
        let resolved = match resolvers.pick(None, |r| unforced(r, &source)) {
            Ok(resolver) => call(resolver, &source, ctx, releases).await?,
            Err(_) => None,
        };
        match resolved {
            None => {
                let Source::Url(url) = source else { continue };
                files.push(DirectFile { url, headers: Vec::new(), name: None, size: None, path: None });
            }
            Some(Resolved::Direct(more)) => files.extend(more),
            Some(Resolved::Folder(more)) if depth < DEPTH => {
                todo.extend(more.into_iter().rev().map(|l| (l, depth + 1)))
            }
            Some(Resolved::Folder(_)) => return Err(TaskError::failed("pipeline.resolve_depth", "folders too deep")),
            Some(_) => return Err(TaskError::failed("pipeline.resolve_mixed", "a torrent or NZB in a folder")),
        }
    }
    Ok(files)
}

fn direct(mut fetch: Fetch, mut files: Vec<DirectFile>) -> Result<Fetch, TaskError> {
    let first = files.first().ok_or_else(|| TaskError::failed("pipeline.resolve_empty", "no files"))?;
    fetch.spec.source = Source::Url(first.url.clone());
    fetch.spec.engine = EngineHint::Auto;
    match files.pop() {
        Some(file) if files.is_empty() && file.path.is_none() => {
            fetch.spec.opts.headers.extend(file.headers);
            fetch.spec.opts.name = fetch.spec.opts.name.or(direct::name(file.name)?);
        }
        Some(file) => {
            files.push(file);
            fetch.files = files;
        }
        None => {}
    }
    Ok(fetch)
}

#[cfg(test)]
mod tests;
