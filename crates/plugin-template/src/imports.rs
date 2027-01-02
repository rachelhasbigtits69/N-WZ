//! The mock imports, checked against manifest permissions as the real host checks grants. `State`: fakes, permissions
//! and open files; implements `http`, `run`, `fs`, `kv`, `config`, `log`, `task`; `host_of`, `join`: URL helpers for
//! host checks and redirects.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use rmlx_plugin_api::host::{config, fs as wfs, http, kv, log, run, task, types};
use rmlx_plugin_api::manifest::{Permission, Value};
use types::{Error, ErrorKind, FileHandle};
use wasmtime::component::ResourceTable;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::fakes::Fakes;

const KV_LIMIT: usize = 1 << 20;
const READ_LIMIT: u32 = 1 << 20;

type Answer<T> = wasmtime::Result<Result<T, Error>>;

pub(crate) struct State {
    pub(crate) fakes: Fakes,
    pub(crate) permissions: Vec<Permission>,
    pub(crate) defaults: Vec<(String, Value)>,
    files: Vec<Option<(PathBuf, File)>>,
    wasi: WasiCtx,
    table: ResourceTable,
}

pub(crate) fn error(kind: ErrorKind, key: &str, detail: impl Into<String>) -> Error {
    Error { kind, key: key.into(), args: Vec::new(), detail: detail.into() }
}

fn refused(detail: impl Into<String>) -> Error {
    error(ErrorKind::Refused, "plugin_refused", detail)
}

fn cancelled() -> Error {
    error(ErrorKind::Cancelled, "cancelled", "the task was cancelled")
}

fn io(e: &std::io::Error) -> Error {
    error(ErrorKind::Failed, "plugin_failed", e.to_string())
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = if host.starts_with('[') { host.split_inclusive(']').next()? } else { host.split(':').next()? };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn join(base: &str, location: &str) -> String {
    if location.contains("://") {
        return location.into();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    if let Some(target) = location.strip_prefix("//") {
        return format!("{scheme}://{target}");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if location.starts_with('/') {
        return format!("{scheme}://{authority}{location}");
    }
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    format!("{scheme}://{}/{location}", path.rsplit_once('/').map_or(authority, |(folder, _)| folder))
}

impl State {
    pub(crate) fn new(fakes: Fakes, permissions: Vec<Permission>, defaults: Vec<(String, Value)>) -> Self {
        Self {
            fakes,
            permissions,
            defaults,
            files: Vec::new(),
            wasi: WasiCtx::builder().build(),
            table: ResourceTable::new(),
        }
    }

    pub(crate) fn open(&mut self, path: &Path, mode: wfs::Mode) -> std::io::Result<FileHandle> {
        let file = match mode {
            wfs::Mode::Read => File::open(path)?,
            wfs::Mode::Write => File::create(path)?,
            wfs::Mode::Append => OpenOptions::new().append(true).create(true).open(path)?,
        };
        self.files.push(Some((path.to_path_buf(), file)));
        Ok(u32::try_from(self.files.len() - 1).unwrap_or(u32::MAX))
    }

    pub(crate) fn path(&self, handle: FileHandle) -> Option<&Path> {
        self.files.get(handle as usize)?.as_ref().map(|(path, _)| path.as_path())
    }

    fn file(&mut self, handle: FileHandle) -> Result<&mut File, Error> {
        let open = self.files.get_mut(handle as usize).and_then(Option::as_mut);
        open.map(|(_, file)| file).ok_or_else(|| refused(format!("file handle {handle} is not open")))
    }

    fn inside(&self, folder: wfs::Folder, path: &str) -> Result<PathBuf, Error> {
        let (permission, root) = match folder {
            wfs::Folder::Task => (Permission::FsTask, &self.fakes.task_folder),
            wfs::Folder::PluginData => (Permission::FsPluginData, &self.fakes.data_folder),
        };
        if !self.permissions.contains(&permission) {
            return Err(refused(format!("{permission} is not in the manifest")));
        }
        if !Path::new(path).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err(refused(format!("{path:?} leaves the folder")));
        }
        Ok(root.join(path))
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}

impl types::Host for State {}

impl http::Host for State {
    async fn send(&mut self, request: http::Request) -> Answer<http::Response> {
        if self.fakes.cancelled {
            return Ok(Err(cancelled()));
        }
        let (mut method, mut url) = (request.method, request.url.clone());
        let mut hops = 0;
        let answer = loop {
            let declared = host_of(&url).is_some_and(|host| self.permissions.iter().any(|p| p.allows_host(&host)));
            if !declared {
                return Ok(Err(refused(format!("{url} is not a declared host"))));
            }
            self.fakes.requests.push(format!("{method:?} {url}").to_uppercase());
            let Some(answer) = self.fakes.answers.iter().find(|a| a.method == method && a.url == url).cloned() else {
                return Ok(Err(error(ErrorKind::NotFound, "plugin_failed", format!("no answer recorded for {url}"))));
            };
            let location = answer.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("location"));
            match location {
                Some((_, to)) if request.follow_redirects && (300..400).contains(&answer.status) && hops < 10 => {
                    url = join(&url, to);
                    if !matches!(answer.status, 307 | 308) && method != http::Method::Head {
                        method = http::Method::Get;
                    }
                    hops += 1;
                }
                _ => break answer,
            }
        };
        if let http::Body::File(handle) = request.body
            && let Err(e) = self.file(handle)
        {
            return Ok(Err(e));
        }
        let body =
            if !request.follow_redirects && (300..400).contains(&answer.status) { Vec::new() } else { answer.body };
        let received = body.len() as u64;
        let body = match (request.save_to, request.sink) {
            (Some(handle), _) => match self.file(handle).map(|file| file.write_all(&body)) {
                Ok(Ok(())) => Vec::new(),
                Ok(Err(e)) => return Ok(Err(io(&e))),
                Err(e) => return Ok(Err(e)),
            },
            (None, http::Sink::Discard) => Vec::new(),
            (None, http::Sink::Bytes) => body,
        };
        Ok(Ok(http::Response {
            status: answer.status,
            url: answer.url,
            headers: answer.headers,
            body,
            received,
            elapsed_ms: 0,
        }))
    }
}

impl run::Host for State {
    async fn spawn(
        &mut self,
        tool: String,
        args: Vec<run::Arg>,
        _: types::ProgressSpec,
        _: Option<u32>,
    ) -> Answer<run::Output> {
        if self.fakes.cancelled {
            return Ok(Err(cancelled()));
        }
        if !self.permissions.contains(&Permission::Run(tool.clone())) {
            return Ok(Err(refused(format!("run:{tool} is not in the manifest"))));
        }
        let mut words = Vec::new();
        for arg in args {
            words.push(match arg {
                run::Arg::Text(text) => text,
                run::Arg::File(handle) => match self.path(handle) {
                    Some(path) => path.display().to_string(),
                    None => return Ok(Err(refused(format!("file handle {handle} is not open")))),
                },
            });
        }
        let Some(script) = self.fakes.tools.get(&tool).cloned() else {
            return Ok(Err(error(ErrorKind::NotFound, "plugin_tool_missing", format!("{tool} is not installed"))));
        };
        self.fakes.runs.push((tool, words));
        Ok(Ok(run::Output { code: script.code, stdout: script.stdout, stderr: script.stderr }))
    }
}

impl wfs::Host for State {
    async fn open(&mut self, folder: wfs::Folder, path: String, mode: wfs::Mode) -> Answer<FileHandle> {
        Ok(self.inside(folder, &path).and_then(|path| State::open(self, &path, mode).map_err(|e| io(&e))))
    }

    async fn read(&mut self, handle: FileHandle, max: u32) -> Answer<Vec<u8>> {
        let mut buf = vec![0; max.min(READ_LIMIT) as usize];
        Ok(self.file(handle).and_then(|file| file.read(&mut buf).map_err(|e| io(&e))).map(|n| {
            buf.truncate(n);
            buf
        }))
    }

    async fn write(&mut self, handle: FileHandle, data: Vec<u8>) -> Answer<()> {
        Ok(self.file(handle).and_then(|file| file.write_all(&data).map_err(|e| io(&e))))
    }

    async fn close(&mut self, handle: FileHandle) -> wasmtime::Result<()> {
        if let Some(open) = self.files.get_mut(handle as usize) {
            *open = None;
        }
        Ok(())
    }

    async fn list(&mut self, folder: wfs::Folder, path: String) -> Answer<Vec<wfs::Entry>> {
        let entries = self.inside(folder, &path).and_then(|dir| {
            let read = fs::read_dir(dir).map_err(|e| io(&e))?;
            let mut entries = Vec::new();
            for entry in read {
                let entry = entry.map_err(|e| io(&e))?;
                let meta = entry.metadata().map_err(|e| io(&e))?;
                let name = entry.file_name().to_string_lossy().into_owned();
                entries.push(wfs::Entry { name, size: meta.len(), dir: meta.is_dir() });
            }
            Ok(entries)
        });
        Ok(entries)
    }

    async fn remove(&mut self, folder: wfs::Folder, path: String) -> Answer<()> {
        Ok(self.inside(folder, &path).and_then(|path| {
            let removed = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
            removed.map_err(|e| io(&e))
        }))
    }
}

impl kv::Host for State {
    async fn get(&mut self, key: String) -> Answer<Option<String>> {
        Ok(Ok(self.fakes.kv.get(&key).cloned()))
    }

    async fn set(&mut self, key: String, value: String) -> Answer<()> {
        let others: usize = self.fakes.kv.iter().filter(|(k, _)| **k != key).map(|(k, v)| k.len() + v.len()).sum();
        if others + key.len() + value.len() > KV_LIMIT {
            return Ok(Err(error(ErrorKind::TooLarge, "plugin_kv_full", "the plugin's storage is over 1 MiB")));
        }
        self.fakes.kv.insert(key, value);
        Ok(Ok(()))
    }

    async fn delete(&mut self, key: String) -> Answer<()> {
        self.fakes.kv.remove(&key);
        Ok(Ok(()))
    }
}

impl config::Host for State {
    async fn get(&mut self, key: String) -> wasmtime::Result<Option<config::Value>> {
        let default = self.defaults.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
        Ok(self.fakes.settings.get(&key).or(default).map(|value| match value.clone() {
            Value::Boolean(b) => config::Value::Boolean(b),
            Value::Integer(n) => config::Value::Integer(n),
            Value::Float(n) => config::Value::Float(n),
            Value::Text(text) => config::Value::Text(text),
            Value::List(items) => config::Value::List(items),
        }))
    }
}

impl log::Host for State {
    async fn log(&mut self, level: log::Level, message: String) -> wasmtime::Result<()> {
        self.fakes.logs.push((level, message));
        Ok(())
    }
}

impl task::Host for State {
    async fn progress(&mut self, done: u64, total: Option<u64>) -> wasmtime::Result<()> {
        self.fakes.progress.push((done, total));
        Ok(())
    }

    async fn ask(&mut self, key: String, options: Vec<String>) -> Answer<u32> {
        if self.fakes.cancelled {
            return Ok(Err(cancelled()));
        }
        Ok(match self.fakes.choices.pop_front() {
            Some(choice) if (choice as usize) < options.len() => Ok(choice),
            Some(choice) => Err(error(ErrorKind::Failed, "plugin_failed", format!("{key}: no option {choice}"))),
            None => Err(error(ErrorKind::Timeout, "prompt.timeout", format!("{key}: no answer"))),
        })
    }

    async fn cancelled(&mut self) -> wasmtime::Result<bool> {
        Ok(self.fakes.cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::host_of;

    #[test]
    fn hosts_come_out_of_urls() {
        assert_eq!(host_of("https://User@Www.IMDB.com:443/find?q=1").as_deref(), Some("www.imdb.com"));
        assert_eq!(host_of("http://[::1]:80/").as_deref(), Some("[::1]"));
        assert_eq!(host_of("imdb.com/x"), None);
    }
}
