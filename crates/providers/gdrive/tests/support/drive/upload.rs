//! The fake Drive's upload half: folders, resumable sessions, permissions, deletes. `answer`, `chunk`; `Map`, `map`:
//! settings; `uploader`: `DriveUpload` on the fake.

use rmlx_provider_gdrive::DriveUpload;
use rmlx_types::{Destination, OptionValue, Settings, UploadJob, Uploaded, Uploader};

use super::*;

#[derive(Debug, Default)]
pub struct Uploads {
    sessions: HashMap<String, (Value, Vec<u8>)>,
    next: usize,
    pub fail_puts: usize,
    pub stall_puts: bool,
    pub puts: usize,
    pub permissions: Vec<(String, Value)>,
}

pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a HashMap<String, String>,
    pub bearer: &'a str,
    pub body: Vec<u8>,
}

pub fn quoted(q: &str, prefix: &str) -> Option<String> {
    let (_, rest) = q.split_once(prefix)?;
    let (mut out, mut chars) = (String::new(), rest.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?),
            '\'' => return Some(out),
            c => out.push(c),
        }
    }
    None
}

pub(super) fn answer(state: &Mutex<State>, request: Request<'_>, content_range: &str) -> Reply {
    let mut guard = state.lock().unwrap();
    let state = &mut *guard;
    state.seen.push(request.bearer.to_owned());
    if state.limited.contains(request.bearer) {
        return error(403, "userRateLimitExceeded", "User Rate Limit Exceeded.");
    }
    let uploads = &mut state.uploads;
    match (request.method, request.path) {
        ("POST", "/drive/v3/files") => {
            let id = add(state, serde_json::from_slice(&request.body).unwrap(), Vec::new());
            Reply::Json(200, json!({"id": id}))
        }
        ("POST", "/upload/drive/v3/files") => {
            uploads.next += 1;
            let session = format!("s{}", uploads.next);
            uploads.sessions.insert(session.clone(), (serde_json::from_slice(&request.body).unwrap(), Vec::new()));
            let location = format!("Location: {}/upload/drive/v3/files?upload_id={session}", state.base);
            Reply::Bytes(200, vec![location], Vec::new())
        }
        ("PUT", "/upload/drive/v3/files") => chunk(state, &request.query["upload_id"], content_range, request.body),
        ("POST", path) if path.ends_with("/copy") => {
            let id = path.trim_start_matches("/drive/v3/files/").trim_end_matches("/copy").to_owned();
            let Some(node) = state.nodes.get(&id).cloned() else {
                return error(404, "notFound", &format!("File not found: {id}."));
            };
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            state.uploads.next += 1;
            let made = format!("copy{}", state.uploads.next);
            state.nodes.insert(
                made.clone(),
                Node {
                    name: node.name.clone(),
                    mime: node.mime.clone(),
                    parent: body["parents"][0].as_str().map(Into::into),
                    body: node.body.clone(),
                    shortcut: node.shortcut.clone(),
                },
            );
            if let Some(cancel) = state.cancel_on_copy.take() {
                cancel.fire();
            }
            Reply::Json(200, json!({"id": made, "name": node.name, "mimeType": node.mime}))
        }
        ("POST", path) if path.ends_with("/permissions") => {
            let id = path.trim_start_matches("/drive/v3/files/").trim_end_matches("/permissions").to_owned();
            uploads.permissions.push((id, serde_json::from_slice(&request.body).unwrap()));
            Reply::Json(200, json!({"id": "permission"}))
        }
        ("DELETE", path) => {
            let id = path.trim_start_matches("/drive/v3/files/").to_owned();
            if !state.nodes.contains_key(&id) {
                return error(404, "notFound", &format!("File not found: {id}."));
            }
            let mut gone = vec![id];
            while let Some(id) = gone.pop() {
                state.nodes.remove(&id);
                gone.extend(state.nodes.iter().filter(|(_, n)| n.parent.as_ref() == Some(&id)).map(|(k, _)| k.clone()));
            }
            Reply::Bytes(204, Vec::new(), Vec::new())
        }
        (method, path) => error(400, "badRequest", &format!("{method} {path}")),
    }
}

fn add(state: &mut State, meta: Value, body: Vec<u8>) -> String {
    state.uploads.next += 1;
    let id = format!("up{}", state.uploads.next);
    let node = Node {
        name: meta["name"].as_str().unwrap().into(),
        mime: meta["mimeType"].as_str().unwrap().into(),
        parent: meta["parents"][0].as_str().map(Into::into),
        body,
        shortcut: None,
    };
    state.nodes.insert(id.clone(), node);
    id
}

fn chunk(state: &mut State, session: &str, content_range: &str, body: Vec<u8>) -> Reply {
    let (span, total) = content_range.trim_start_matches("bytes ").split_once('/').unwrap();
    let total: usize = total.parse().unwrap();
    let uploads = &mut state.uploads;
    let held = &mut uploads.sessions.get_mut(session).unwrap().1;
    if span != "*" {
        uploads.puts += 1;
        if uploads.stall_puts {
            return Reply::Stall(2);
        }
        if span.split('-').next().unwrap().parse::<usize>().unwrap() != held.len() {
            return error(400, "badContentRange", "a chunk must start where Drive's copy ends");
        }
        if uploads.fail_puts > 0 {
            uploads.fail_puts -= 1;
            held.extend_from_slice(&body[..body.len() / 2]);
            return error(503, "backendError", "Backend Error");
        }
        held.extend_from_slice(&body);
    }
    if held.len() < total {
        let range = held.len().checked_sub(1).map(|end| format!("Range: bytes=0-{end}"));
        return Reply::Bytes(308, range.into_iter().collect(), Vec::new());
    }
    let (meta, body) = uploads.sessions.remove(session).unwrap();
    let id = add(state, meta, body);
    Reply::Json(200, json!({"id": id}))
}

#[derive(Debug, Default)]
pub struct Map(pub HashMap<&'static str, OptionValue>);

impl Settings for Map {
    fn get(&self, key: &str) -> Option<OptionValue> {
        self.0.get(key).cloned()
    }

    fn own_value(&self, key: &str) -> Option<OptionValue> {
        self.get(key)
    }
}

pub fn map<const N: usize>(pairs: [(&'static str, &str); N]) -> Map {
    Map(pairs.into_iter().map(|(k, v)| (k, OptionValue::Str(v.into()))).collect())
}

pub fn uploader(drive: &FakeDrive, settings: Map) -> DriveUpload {
    DriveUpload::new(Arc::new(settings), true).api(&drive.url).chunk(1 << 20)
}

#[async_trait]
impl Uploader for OnFake {
    fn accepts(&self, dest: &Destination) -> Accept {
        uploader(&self.drive, Map::default()).accepts(dest)
    }

    async fn upload(&self, job: &UploadJob, ctx: &TaskCtx) -> Result<Uploaded, TaskError> {
        let ctx = TaskCtx { files: self.stored.clone(), ..ctx.clone() };
        uploader(&self.drive, Map::default()).upload(job, &ctx).await
    }
}
