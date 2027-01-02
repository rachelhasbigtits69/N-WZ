//! Per-world checks plugin authors run against the mock, mirroring the real host's testkit rules.
//! `buttons_carry_its_name`, `progress_never_goes_backwards`, `task_rules`: shared rules; `check_command`,
//! `check_resolver`, `check_uploader`, `check_search`, `check_extractor`, `check_compressor`, `check_downloader`: one
//! per world.

use rmlx_plugin_api::host::types::{
    Action, ArchiveFormat, Button, ButtonPress, Error, ErrorKind, Invocation, Query, Reply, Source,
};

use crate::mock::Mock;

const MAX_DATA: usize = 64;

type Check = Result<(), String>;

fn word(w: &str) -> bool {
    !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn plugin_error<T>(rule: &str, out: wasmtime::Result<Result<T, Error>>) -> Result<T, String> {
    match out {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(format!("{rule}: the plugin failed: {} ({})", e.key, e.detail)),
        Err(trap) => Err(format!("{rule}: the call trapped: {trap:?}")),
    }
}

fn ends_cancelled<T>(out: wasmtime::Result<Result<T, Error>>) -> Check {
    match out {
        Ok(Err(e)) if e.kind == ErrorKind::Cancelled => Ok(()),
        Ok(Ok(_)) => Err("stops_on_cancel: a cancelled task ended in success".into()),
        Ok(Err(e)) => Err(format!("stops_on_cancel: a cancelled task ended in {}, not cancelled", e.key)),
        Err(trap) => Err(format!("stops_on_cancel: the call trapped: {trap:?}")),
    }
}

impl Mock {
    fn buttons_carry_its_name(&self, buttons: &[Vec<Button>]) -> Check {
        for data in buttons.iter().flatten().filter(|b| b.url.is_none()).map(|b| &b.data) {
            let mut parts = data.splitn(3, ':');
            let ok = parts.next() == Some(self.manifest.name.as_str())
                && parts.next().is_some_and(word)
                && data.len() <= MAX_DATA;
            if !ok {
                return Err(format!(
                    "buttons_carry_its_name: {data:?} must be `{}:<action>[:<args>]` within {MAX_DATA} bytes",
                    self.manifest.name
                ));
            }
        }
        Ok(())
    }

    fn progress_never_goes_backwards(&self) -> Check {
        let done = self.fakes.progress.iter().map(|(done, _)| *done);
        match done.clone().zip(done.skip(1)).find(|(a, b)| b < a) {
            Some((from, to)) => Err(format!("progress_never_goes_backwards: from {from} to {to}")),
            None => Ok(()),
        }
    }

    async fn task_rules<T>(
        &mut self,
        mut call: impl AsyncFnMut(&mut Self) -> wasmtime::Result<Result<T, Error>>,
    ) -> Check {
        self.fakes.progress.clear();
        plugin_error("runs", call(self).await)?;
        self.progress_never_goes_backwards()?;
        self.fakes.cancelled = true;
        let out = call(self).await;
        self.fakes.cancelled = false;
        ends_cancelled(out)
    }

    /// Checks a command plugin: runs `invocation`, checks the data of every button and presses every button of the
    /// reply that isn't a link. The buttons of the answers to those presses are checked too, but not pressed.
    ///
    /// Record answers for the presses as well as for the command. An attachment can't be given here.
    ///
    /// # Errors
    ///
    /// The name of the rule that was broken and why: `runs`, `press` or `buttons_carry_its_name`. The guide's [checks
    /// page](crate::guide::checks) explains each rule.
    pub async fn check_command(&mut self, invocation: &Invocation) -> Check {
        let reply: Reply = plugin_error("runs", self.invoke(invocation, None).await)?;
        self.buttons_carry_its_name(&reply.buttons)?;
        for button in reply.buttons.iter().flatten().filter(|b| b.url.is_none()) {
            let press = ButtonPress { data: button.data.clone(), user: invocation.user };
            let response = plugin_error("press", self.press(&press).await)?;
            for action in response.actions {
                if let Action::Edit(reply) | Action::Send(reply) = action {
                    self.buttons_carry_its_name(&reply.buttons)?;
                }
            }
        }
        Ok(())
    }

    /// Checks a resolver plugin: it must take `source` and resolve it, with progress that never goes down. Then it does
    /// it again as a cancelled task, which must end in an error with the kind `Cancelled`. It leaves
    /// [`cancelled`](crate::Fakes::cancelled) at `false`.
    ///
    /// # Errors
    ///
    /// The name of the rule that was broken and why: `accepts_its_source`, `runs`, `progress_never_goes_backwards` or
    /// `stops_on_cancel`. The guide's [checks page](crate::guide::checks) explains each rule.
    pub async fn check_resolver(&mut self, source: &Source) -> Check {
        if self.accepts(source).await.map_err(|e| format!("accepts_its_source: {e:?}"))?.is_none() {
            return Err("accepts_its_source: it refuses the source its check runs on".into());
        }
        self.task_rules(async |mock| mock.resolve(source).await).await
    }

    /// Checks an uploader plugin: it must upload `files`, paths in the [task folder](crate::Fakes::task_folder), with
    /// progress that never goes down. The task's name is `task`. Then it does it again as a cancelled task, which must
    /// end in an error with the kind `Cancelled`. It leaves [`cancelled`](crate::Fakes::cancelled) at `false`.
    ///
    /// # Errors
    ///
    /// The name of the rule that was broken and why: `runs`, `progress_never_goes_backwards` or `stops_on_cancel`. The
    /// guide's [checks page](crate::guide::checks) explains each rule.
    pub async fn check_uploader(&mut self, files: &[&str], destination: Option<&str>) -> Check {
        self.task_rules(async |mock| mock.upload(files, "task", destination).await).await
    }

    /// Checks a search plugin: `kinds` must list the kind of `query`, and `search` must work and return at most
    /// `query.limit` hits. For the last rule, use a limit below the number of results you recorded.
    ///
    /// # Errors
    ///
    /// The name of the rule that was broken and why: `lists_its_kind`, `runs` or `at_most_the_hits_asked`. The guide's
    /// [checks page](crate::guide::checks) explains each rule.
    pub async fn check_search(&mut self, query: &Query) -> Check {
        if !self.kinds().await.map_err(|e| format!("lists_its_kind: {e:?}"))?.contains(&query.kind) {
            return Err(format!("lists_its_kind: it doesn't list {:?}, the kind its check runs on", query.kind));
        }
        let hits = plugin_error("runs", self.search(query).await)?;
        if hits.len() > query.limit as usize {
            return Err(format!("at_most_the_hits_asked: asked for {}, got {}", query.limit, hits.len()));
        }
        Ok(())
    }

    /// Checks an extractor plugin: it must take `archive`, a path in the [task folder](crate::Fakes::task_folder), and
    /// unpack it into the folder `extracted`, with progress that never goes down. Make that folder first. Then it does
    /// it again as a cancelled task, which must end in an error with the kind `Cancelled`. It leaves
    /// [`cancelled`](crate::Fakes::cancelled) at `false`.
    ///
    /// # Errors
    ///
    /// The name of the rule that was broken and why: `handles_its_archive`, `runs`, `progress_never_goes_backwards` or
    /// `stops_on_cancel`. The guide's [checks page](crate::guide::checks) explains each rule.
    pub async fn check_extractor(&mut self, archive: &str, password: Option<&str>) -> Check {
        if self.handles(archive).await.map_err(|e| format!("handles_its_archive: {e:?}"))?.is_none() {
            return Err("handles_its_archive: it refuses the archive its check runs on".into());
        }
        self.task_rules(async |mock| mock.extract(archive, "extracted", password).await).await
    }

    /// Checks a compressor plugin: `formats` must list `format`, and it must pack `source` into the file `packed`,
    /// without a password and with progress that never goes down. Paths are in the [task
    /// folder](crate::Fakes::task_folder). Then it does it again as a cancelled task, which must end in an error with
    /// the kind `Cancelled`. It leaves [`cancelled`](crate::Fakes::cancelled) at `false`.
    ///
    /// # Errors
    ///
    /// The name of the rule that was broken and why: `lists_its_format`, `runs`, `progress_never_goes_backwards` or
    /// `stops_on_cancel`. The guide's [checks page](crate::guide::checks) explains each rule.
    pub async fn check_compressor(&mut self, files: &[&str], source: &str, format: ArchiveFormat) -> Check {
        if !self.formats().await.map_err(|e| format!("lists_its_format: {e:?}"))?.contains(&format) {
            return Err(format!("lists_its_format: it doesn't list {format:?}, the format its check runs on"));
        }
        self.task_rules(async |mock| mock.compress(files, source, "packed", format, None).await).await
    }

    /// Checks a downloader plugin: it must take `source` and download it, with progress that never goes down. Then it
    /// does it again as a cancelled task, which must end in an error with the kind `Cancelled`. It leaves
    /// [`cancelled`](crate::Fakes::cancelled) at `false`.
    ///
    /// # Errors
    ///
    /// The name of the rule that was broken and why: `accepts_its_source`, `runs`, `progress_never_goes_backwards` or
    /// `stops_on_cancel`. The guide's [checks page](crate::guide::checks) explains each rule.
    pub async fn check_downloader(&mut self, source: &Source) -> Check {
        if self.accepts(source).await.map_err(|e| format!("accepts_its_source: {e:?}"))?.is_none() {
            return Err("accepts_its_source: it refuses the source its check runs on".into());
        }
        self.task_rules(async |mock| mock.download(source).await).await
    }
}
