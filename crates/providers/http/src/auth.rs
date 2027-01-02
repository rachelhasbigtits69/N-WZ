//! Builds each request's headers from `-h`, Basic auth, the link's userinfo or `.netrc`; values are sensitive and
//! never logged. `headers`, `take_userinfo`; `netrc`: read and deleted at once; `login_for`: matching machine or
//! default.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::percent_decode_str;
use rmlx_net::Url;
use rmlx_net::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use rmlx_types::{DownloadJob, FileScope, StoredFile, TaskCtx, TaskError};

const AGENT: &str = "Wget/1.12";

pub(crate) async fn headers(job: &DownloadJob, url: &mut Url, ctx: &TaskCtx) -> Result<HeaderMap, TaskError> {
    let bad = || TaskError::failed("dl_http.bad_header", "a -h header isn't a valid HTTP header");
    let mut map = HeaderMap::new();
    for (name, value) in &job.opts.headers {
        let name = HeaderName::from_bytes(name.trim().as_bytes()).map_err(|_| bad())?;
        let mut value = HeaderValue::from_str(value.expose().trim()).map_err(|_| bad())?;
        value.set_sensitive(true);
        map.append(name, value);
    }
    if !map.contains_key(USER_AGENT) {
        map.insert(USER_AGENT, HeaderValue::from_static(AGENT));
    }
    let in_link = take_userinfo(url);
    if map.contains_key(AUTHORIZATION) {
        return Ok(map);
    }
    let given = job.opts.auth.as_ref().filter(|a| a.user.is_some() || a.password.is_some()).map(|a| {
        let user = a.user.clone().unwrap_or_default();
        (user, a.password.as_ref().map(|p| p.expose().to_owned()).unwrap_or_default())
    });
    let login = match given.or(in_link) {
        Some(login) => Some(login),
        None => netrc(ctx, url.host_str().unwrap_or_default()).await?,
    };
    if let Some((user, password)) = login {
        let mut value = HeaderValue::from_str(&format!("Basic {}", STANDARD.encode(format!("{user}:{password}"))))
            .map_err(|_| bad())?;
        value.set_sensitive(true);
        map.insert(AUTHORIZATION, value);
    }
    Ok(map)
}

fn take_userinfo(url: &mut Url) -> Option<(String, String)> {
    if url.username().is_empty() && url.password().is_none() {
        return None;
    }
    let decode = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
    let login = (decode(url.username()), url.password().map(decode).unwrap_or_default());
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Some(login)
}

async fn netrc(ctx: &TaskCtx, host: &str) -> Result<Option<(String, String)>, TaskError> {
    let Some(path) = ctx.files.copy_in(StoredFile::Netrc, FileScope::Bot).await? else { return Ok(None) };
    let text = tokio::fs::read_to_string(&path).await;
    let _ = tokio::fs::remove_file(&path).await;
    match text {
        Ok(text) => Ok(login_for(&text, host)),
        Err(e) => {
            tracing::warn!(error = %e, "the stored .netrc is unreadable, so no login is sent");
            Ok(None)
        }
    }
}

fn login_for(netrc: &str, host: &str) -> Option<(String, String)> {
    #[derive(Default)]
    struct Entry {
        machine: Option<String>,
        login: String,
        password: String,
    }
    let mut entries: Vec<Entry> = Vec::new();
    let mut tokens = netrc.split_whitespace();
    while let Some(token) = tokens.next() {
        match token {
            "machine" => entries.push(Entry { machine: tokens.next().map(str::to_owned), ..Entry::default() }),
            "default" => entries.push(Entry::default()),
            "login" | "password" | "account" => {
                let (Some(value), Some(entry)) = (tokens.next(), entries.last_mut()) else { continue };
                match token {
                    "login" => entry.login = value.to_owned(),
                    "password" => entry.password = value.to_owned(),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let matches = |e: &&Entry| e.machine.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(host));
    let entry = entries.iter().find(matches).or_else(|| entries.iter().find(|e| e.machine.is_none()))?;
    Some((entry.login.clone(), entry.password.clone()))
}

#[cfg(test)]
mod tests {
    use super::login_for;

    #[test]
    fn netrc_sends_only_the_matching_host_or_default() {
        let netrc = "machine other.example login o password op\nmachine files.example login f password fp\n";
        assert_eq!(login_for(netrc, "FILES.example"), Some(("f".into(), "fp".into())));
        assert_eq!(login_for(netrc, "evil.example"), None);
        let with_default = format!("{netrc}default login d password dp");
        assert_eq!(login_for(&with_default, "evil.example"), Some(("d".into(), "dp".into())));
    }
}
