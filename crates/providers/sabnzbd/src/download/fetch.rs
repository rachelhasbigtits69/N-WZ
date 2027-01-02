//! Fetches the NZB itself so SABnzbd only gets bytes; the link is secret and reaches no error or log. `nzb`, `fetch`;
//! `hydra`, `guarded`: allow only `HYDRA_IP`'s private address; `meta_name`, `sanitize`: a safe release name;
//! `not_added`: the one error.

use std::net::IpAddr;
use std::time::Duration;

use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};
use rmlx_net::{Client, StatusCode, Url};
use rmlx_types::{DownloadJob, OptionValue, Role, Source, TaskCtx, TaskError};

const TOTAL: Duration = Duration::from_secs(60);
const MAX: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub(crate) struct Nzb {
    pub(crate) bytes: Vec<u8>,
    pub(crate) name: Option<String>,
}

pub(crate) async fn nzb(job: &DownloadJob, ctx: &TaskCtx, allow_private_urls: bool) -> Result<Nzb, TaskError> {
    let bytes = match &job.source {
        Source::NzbFile(bytes) => bytes.clone(),
        Source::Url(link) => fetch(link.expose(), ctx, job.role, allow_private_urls).await?,
        _ => return Err(not_added("refused")),
    };
    if !bytes[..bytes.len().min(4096)].windows(4).any(|w| w == b"<nzb") {
        return Err(not_added("not an NZB"));
    }
    Ok(Nzb { name: meta_name(&bytes), bytes })
}

async fn fetch(link: &str, ctx: &TaskCtx, role: Role, allow_private_urls: bool) -> Result<Vec<u8>, TaskError> {
    let url = Url::parse(link).map_err(|_| not_added("refused"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(not_added("refused"));
    }
    let client = guarded(&url, hydra(ctx), role, allow_private_urls).await.ok_or_else(|| not_added("refused"))?;
    let bytes = tokio::time::timeout(TOTAL, async {
        let response = client.get(url.as_str()).await.map_err(|_| not_added("refused"))?;
        if response.status() != StatusCode::OK {
            return Err(not_added(&format!("HTTP {}", response.status().as_u16())));
        }
        if response.content_length().is_some_and(|len| len > MAX) {
            return Err(not_added("too big"));
        }
        let bytes = response.bytes().await.map_err(|_| not_added("refused"))?;
        if bytes.len() > MAX as usize {
            return Err(not_added("too big"));
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| not_added("timed out"))??;
    Ok(bytes.to_vec())
}

fn hydra(ctx: &TaskCtx) -> Option<Origin> {
    match ctx.settings.get("HYDRA_IP") {
        Some(OptionValue::Str(text)) => Url::parse(&text).ok().and_then(|url| origin(&url)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

fn origin(url: &Url) -> Option<Origin> {
    Some(Origin {
        scheme: url.scheme().to_owned(),
        host: url.host_str()?.to_ascii_lowercase(),
        port: url.port_or_known_default()?,
    })
}

async fn guarded(link: &Url, hydra: Option<Origin>, role: Role, allow_private_urls: bool) -> Option<Client> {
    if hydra.as_ref().is_some_and(|hydra| origin(link).as_ref() == Some(hydra)) {
        let port = link.port_or_known_default()?;
        let ip = resolve(link, port).await?;
        return Client::guarded_with(role, allow_private_urls, ip).ok();
    }
    Client::guarded(role, allow_private_urls).ok()
}

async fn resolve(link: &Url, port: u16) -> Option<IpAddr> {
    let host = link.host_str()?;
    let literal = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    if let Ok(ip) = literal.parse() {
        return Some(ip);
    }
    tokio::net::lookup_host((host, port)).await.ok()?.next().map(|addr| addr.ip())
}

fn not_added(reason: &str) -> TaskError {
    tracing::warn!(reason, "the NZB fetch failed");
    TaskError::failed("tg_nzb.not_added", reason)
}

fn meta_name(bytes: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]);
    let mut reader = Reader::from_str(&head);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) if tag.name().as_ref() == b"meta" && is_name(&tag) => {
                let mut name = String::new();
                loop {
                    match reader.read_event() {
                        Ok(Event::Text(text)) => match text.decode() {
                            Ok(text) => name.push_str(&text),
                            Err(_) => return None,
                        },
                        Ok(Event::GeneralRef(reference)) => extend(&mut name, &reference),
                        Ok(Event::Eof) | Err(_) => return None,
                        Ok(_) => return sanitize(&name),
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

fn is_name(tag: &BytesStart<'_>) -> bool {
    tag.attributes().flatten().any(|attr| attr.key.as_ref() == b"type" && attr.value.eq_ignore_ascii_case(b"name"))
}

fn extend(name: &mut String, reference: &BytesRef<'_>) {
    let text = match reference.decode() {
        Ok(text) => text,
        Err(_) => return,
    };
    let resolved = match text.as_ref() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => reference.resolve_char_ref().ok().flatten(),
    };
    if let Some(c) = resolved {
        name.push(c);
    }
}

fn sanitize(name: &str) -> Option<String> {
    let mut flat = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' => {}
            '/' | '\\' => flat.push('-'),
            c if c.is_control() => {}
            c => flat.push(c),
        }
    }
    let name = flat.trim().trim_matches(['.', ' ']).chars().take(200).collect::<String>();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rmlx_testkit::Env;
    use rmlx_types::{DownloadJob, OptionValue, Role, Secret, Settings, Source, TaskCtx, TaskError};

    use super::nzb;
    use crate::download::testing::serve;

    const NZB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE nzb>
<nzb xmlns="http://newzbin.com/DTD/2003/nzb">
<head>
<meta type="name">A/B&#x200B; Release.</meta>
</head>
<file poster="a" date="1700000000" subject="a">
<groups><group>alt.bin.test</group></groups>
<segments><segment bytes="10" number="1">abc</segment></segments>
</file>
</nzb>"#;

    struct Hydra(Option<String>);

    impl Settings for Hydra {
        fn get(&self, key: &str) -> Option<OptionValue> {
            if key != "HYDRA_IP" {
                return None;
            }
            self.0.as_ref().map(|text| OptionValue::Str(text.clone()))
        }
    }

    fn ctx(env: &Env, hydra: Option<String>) -> TaskCtx {
        TaskCtx { settings: Arc::new(Hydra(hydra)), ..env.ctx() }
    }

    fn user(source: Source) -> DownloadJob {
        DownloadJob { role: Role::User, ..DownloadJob::owner(source) }
    }

    fn link(port: u16) -> Source {
        Source::Url(Secret::new(format!("http://127.0.0.1:{port}/getnzb/api/12ab?apikey=TOPSECRETKEY")))
    }

    fn not_added(error: &TaskError) {
        assert!(matches!(error, TaskError::Failed { key, .. } if key == "tg_nzb.not_added"), "{error:?}");
    }

    #[tokio::test]
    async fn the_meta_name_survives_the_sanitizing_from_a_link_and_from_bytes() {
        let env = Env::start().await.unwrap();
        let (port, _) = serve(200, "application/x-nzb", NZB.as_bytes());
        let job = DownloadJob::owner(link(port));
        let fetched = nzb(&job, &env.ctx(), false).await.unwrap();
        assert_eq!((fetched.name.as_deref(), fetched.bytes.as_slice()), (Some("A-B Release"), NZB.as_bytes()));

        let job = DownloadJob::owner(Source::NzbFile(NZB.as_bytes().to_vec()));
        let replied = nzb(&job, &env.ctx(), false).await.unwrap();
        assert_eq!((replied.name.as_deref(), replied.bytes.as_slice()), (Some("A-B Release"), NZB.as_bytes()));
    }

    #[tokio::test]
    async fn an_html_answer_a_404_and_a_foreign_scheme_all_say_not_added() {
        let env = Env::start().await.unwrap();
        let (port, _) = serve(200, "text/html", b"<html>sign in</html>");
        for source in [link(port), Source::Url(Secret::new("ftp://example.com/x.nzb"))] {
            let error = nzb(&DownloadJob::owner(source), &env.ctx(), false).await.unwrap_err();
            not_added(&error);
        }
        let (port, _) = serve(404, "text/html", b"gone");
        let error = nzb(&DownloadJob::owner(link(port)), &env.ctx(), false).await.unwrap_err();
        not_added(&error);
    }

    #[tokio::test]
    async fn a_users_link_reaches_the_server_only_through_the_hydra_origin() {
        let env = Env::start().await.unwrap();
        let (port, seen) = serve(200, "application/x-nzb", NZB.as_bytes());
        let untouched = || seen.lock().unwrap().is_empty();

        let error = nzb(&user(link(port)), &env.ctx(), false).await.unwrap_err();
        not_added(&error);
        assert!(untouched(), "the guard connected without HYDRA_IP");

        let other = ctx(&env, Some(format!("http://127.0.0.1:{}", port + 1)));
        let error = nzb(&user(link(port)), &other, false).await.unwrap_err();
        not_added(&error);
        assert!(untouched(), "the guard connected on another origin");

        let same = ctx(&env, Some(format!("http://127.0.0.1:{port}")));
        let fetched = nzb(&user(link(port)), &same, false).await.unwrap();
        assert_eq!(fetched.name.as_deref(), Some("A-B Release"));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn no_fetch_failure_names_the_link_or_its_key() {
        let env = Env::start().await.unwrap();
        for (status, body) in [(500, b"x" as &[u8]), (200, b"<html>sign in</html>" as &[u8])] {
            let (port, _) = serve(status, "text/html", body);
            let ctx = ctx(&env, Some(format!("http://127.0.0.1:{port}")));
            let error = nzb(&user(link(port)), &ctx, false).await.unwrap_err();
            not_added(&error);
            let error = format!("{error:?}");
            assert!(!error.contains("TOPSECRETKEY") && !error.contains("apikey"), "{error}");
        }

        let (port, seen) = serve(200, "application/x-nzb", NZB.as_bytes());
        let error = nzb(&user(link(port)), &env.ctx(), false).await.unwrap_err();
        let error = format!("{error:?}");
        assert!(!error.contains("TOPSECRETKEY") && !error.contains("apikey"), "{error}");
        assert!(seen.lock().unwrap().is_empty(), "the refusal connected");
    }
}
