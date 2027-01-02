//! Contract suite for `Resolver`. `resolver_contract!`: acceptance, progress, cancel and confinement rules;
//! `FakeResolver`: resolves fake links and magnets directly.

use async_trait::async_trait;
use rmlx_types::{Accept, DirectFile, Provider, Resolution, Resolved, Resolver, Source, TaskCtx, TaskError};

use crate::fake::{Flaw, accept, write_file};
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! resolver_contract {
    ($new:expr, $link:expr) => {
        $crate::__contract!(resolver_contract, transfer::resolver, $new, $link;
            accepts_its_source, progress_never_goes_backwards, stops_within_2s_of_cancel, writes_only_inside_its_folder);
    };
}

pub async fn accepts_its_source(r: &dyn Resolver, _: &Env, source: &Source) -> Check {
    match r.accepts(source) {
        Accept::No => Err(format!("{} refuses the source its suite runs on", r.id())),
        Accept::Yes(_) => Ok(()),
    }
}

pub async fn progress_never_goes_backwards(r: &dyn Resolver, env: &Env, source: &Source) -> Check {
    let ctx = env.ctx();
    rules::monotonic(&ctx, r.resolve(source, &ctx)).await?.map(drop).map_err(|e| e.to_string())
}

pub async fn stops_within_2s_of_cancel(r: &dyn Resolver, env: &Env, source: &Source) -> Check {
    let ctx = env.ctx();
    rules::stops_on_cancel(&ctx, r.resolve(source, &ctx)).await
}

pub async fn writes_only_inside_its_folder(r: &dyn Resolver, env: &Env, source: &Source) -> Check {
    let ctx = env.ctx();
    r.resolve(source, &ctx).await.map_err(|e| e.to_string())?;
    rules::stays_in_folder(env, [])
}

#[derive(Debug, Default)]
pub struct FakeResolver {
    flaw: Flaw,
}

impl Provider for FakeResolver {
    fn id(&self) -> &str {
        "fake-resolver"
    }
}

#[async_trait]
impl Resolver for FakeResolver {
    fn accepts(&self, source: &Source) -> Accept {
        match source {
            Source::Url(url) if url.expose().starts_with("fake://") => accept(self.flaw),
            Source::Magnet(_) => accept(self.flaw),
            _ => Accept::No,
        }
    }

    async fn resolve(&self, source: &Source, ctx: &TaskCtx) -> Result<Resolution, TaskError> {
        write_file(ctx, "page.html", self.flaw).await?;
        let resolved = match source {
            Source::Url(url) => Resolved::Direct(vec![DirectFile {
                url: url.clone(),
                headers: vec![],
                name: None,
                size: None,
                path: None,
            }]),
            Source::Magnet(magnet) => Resolved::Magnet(magnet.clone()),
            _ => return Err(TaskError::failed("fake.refused", "not a source it takes")),
        };
        Ok(resolved.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use rmlx_types::Secret;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Resolver, &Env, &Source) -> Check) -> Check {
        let env = Env::start().await.unwrap();
        rule(&FakeResolver { flaw }, &env, &Source::Url(Secret::new("fake://file"))).await
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_resolver() {
        let backwards = check_flawed(Flaw::ProgressBackwards, progress_never_goes_backwards).await;
        assert!(backwards.unwrap_err().contains("backwards"));
        let outside = check_flawed(Flaw::WritesOutside, writes_only_inside_its_folder).await;
        assert!(outside.unwrap_err().contains("outside"));
        let deaf = check_flawed(Flaw::IgnoresCancel, stops_within_2s_of_cancel).await;
        assert!(deaf.unwrap_err().contains("2 s"));
        let lingering = check_flawed(Flaw::LeavesWorker, stops_within_2s_of_cancel).await;
        assert!(lingering.unwrap_err().contains("still working"));
        assert!(check_flawed(Flaw::RefusesInput, accepts_its_source).await.unwrap_err().contains("refuses"));
    }

    #[tokio::test]
    async fn a_magnet_reaches_accepts() {
        let env = Env::start().await.unwrap();
        accepts_its_source(&FakeResolver::default(), &env, &Source::Magnet("magnet:?xt=urn:btih:abc".into()))
            .await
            .unwrap();
    }
}
