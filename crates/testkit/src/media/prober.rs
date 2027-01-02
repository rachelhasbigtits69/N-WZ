//! Contract suite for `Prober`; a probe must write nothing. `prober_contract!`: nothing written, missing file fails;
//! `FakeProber`: reports empty media.

use std::ffi::OsString;
use std::path::Path;
use std::{fs, io};

use async_trait::async_trait;
use rmlx_types::{MediaInfo, Prober, Provider, TaskError};

use crate::fake::Flaw;
use crate::{Check, Env, rules};

#[macro_export]
macro_rules! prober_contract {
    ($new:expr, $file:expr) => {
        $crate::__contract!(prober_contract, media::prober, $new, $file; writes_nothing, a_missing_file_is_an_error);
    };
}

pub async fn writes_nothing(p: &dyn Prober, env: &Env, file: &Path) -> Check {
    let before = listing(&env.folder()).map_err(|e| e.to_string())?;
    p.probe(file).await.map_err(|e| e.to_string())?;
    let after = listing(&env.folder()).map_err(|e| e.to_string())?;
    if before != after {
        return Err(format!("probing wrote to its task folder: {before:?} became {after:?}"));
    }
    rules::stays_in_folder(env, [])
}

pub async fn a_missing_file_is_an_error(p: &dyn Prober, env: &Env, _: &Path) -> Check {
    match p.probe(&env.folder().join("missing.mkv")).await {
        Ok(_) => Err("probing a missing file succeeded".into()),
        Err(_) => Ok(()),
    }
}

fn listing(folder: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(folder)?.map(|e| e.map(|e| e.file_name())).collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

#[derive(Debug, Default)]
pub struct FakeProber {
    flaw: Flaw,
}

impl Provider for FakeProber {
    fn id(&self) -> &str {
        "fake-prober"
    }
}

#[async_trait]
impl Prober for FakeProber {
    async fn probe(&self, file: &Path) -> Result<MediaInfo, TaskError> {
        let found = fs::metadata(file).map(drop);
        if self.flaw == Flaw::WritesOutside {
            let _ = fs::write(file.with_extension("probe"), "");
        }
        match found {
            Err(e) if self.flaw != Flaw::SwallowsErrors => Err(TaskError::failed("probe.failed", e.to_string())),
            _ => Ok(MediaInfo::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn check_flawed(flaw: Flaw, rule: impl AsyncFnOnce(&dyn Prober, &Env, &Path) -> Check) -> String {
        let env = Env::start().await.unwrap();
        let file = env.folder().join(env.file("a.mkv", 64).unwrap().path);
        rule(&FakeProber { flaw }, &env, &file).await.unwrap_err()
    }

    #[tokio::test]
    async fn the_suite_catches_each_broken_prober() {
        assert!(check_flawed(Flaw::WritesOutside, writes_nothing).await.contains("wrote"));
        assert!(check_flawed(Flaw::SwallowsErrors, a_missing_file_is_an_error).await.contains("missing"));
    }
}
