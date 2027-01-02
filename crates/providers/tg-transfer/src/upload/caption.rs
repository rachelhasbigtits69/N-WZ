//! The upload name and caption of a leeched file. Settings are markup; file names and other values are escaped as
//! text. `caption`: builds it, probing only what the template needs; `Style`: leech settings; `html`: font or template
//! with replacements; `name`: prefix, suffix, cut to 64 characters keeping the extension; `fill`: template keys;
//! nothing is renamed on disk.

#[cfg(test)]
mod tests;

use std::time::Duration;

use md5::{Digest, Md5};
use rmlx_telegram::markup;
use rmlx_types::{MediaInfo, OptionValue, Settings, SourceDetails, StreamKind, TaskCtx, names, readable};
use tokio::io::AsyncReadExt;
use vaegram::escape_html;
use vaegram::types::Text;

use super::send::{Body, Meter};

const PROBED: [&str; 4] = ["{duration}", "{quality}", "{languages}", "{subtitles}"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) prefix: String,
    pub(crate) suffix: String,
    pub(crate) template: String,
    pub(crate) font: Option<String>,
}

impl Style {
    pub(crate) fn of(settings: &dyn Settings) -> Self {
        let text = |key| match settings.get(key) {
            Some(OptionValue::Str(value)) => value,
            _ => String::new(),
        };
        let font = Some(text("LEECH_FONT")).filter(|f| !f.is_empty());
        let font = font.map(|f| if f == "spoiler" { "tg-spoiler".into() } else { f });
        Self { prefix: text("LEECH_PREFIX"), suffix: text("LEECH_SUFFIX"), template: text("LEECH_CAPTION"), font }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Values {
    pub(crate) size: String,
    pub(crate) duration: String,
    pub(crate) quality: String,
    pub(crate) languages: String,
    pub(crate) subtitles: String,
    pub(crate) md5_hash: String,
    pub(crate) mime_type: String,
    pub(crate) prefilename: String,
    pub(crate) precaption: String,
}

pub(crate) async fn caption(
    style: &Style,
    file: &str,
    body: &Body,
    part: bool,
    source: Option<&SourceDetails>,
    ctx: &TaskCtx,
) -> Text {
    let mut values = Values {
        size: readable::size(body.len),
        mime_type: source.and_then(|s| s.mime.clone()).unwrap_or_else(|| "text/plain".into()),
        prefilename: source.and_then(|s| s.filename.clone()).unwrap_or_default(),
        precaption: source.and_then(|s| s.caption.clone()).unwrap_or_default(),
        ..Values::default()
    };
    let template = style.template.to_lowercase();
    if !part
        && PROBED.iter().any(|key| template.contains(key))
        && let Some(prober) = &ctx.prober
    {
        let info = prober.probe(&ctx.folder.join(&body.path)).await.unwrap_or_default();
        probed(&info, &mut values);
    }
    if template.contains("{md5_hash}") {
        values.md5_hash = md5(body).await.unwrap_or_else(|e| {
            tracing::warn!(%e, "can't hash the file for its caption");
            String::new()
        });
    }
    markup::read(&html(style, file, &values))
}

fn probed(info: &MediaInfo, values: &mut Values) {
    values.duration = readable::time(info.duration.unwrap_or(Duration::ZERO).as_secs());
    if info.streams.first().is_some_and(|s| s.kind == StreamKind::Video) {
        let height = info.height.unwrap_or(0);
        let quality = [480, 540, 720, 1080, 2160, 4320].into_iter().find(|&q| height <= q).unwrap_or(8640);
        values.quality = format!("{quality}p");
        values.languages = languages(info, StreamKind::Audio);
        values.subtitles = languages(info, StreamKind::Subtitle);
    }
}

fn languages(info: &MediaInfo, kind: StreamKind) -> String {
    let mut seen = String::new();
    for language in info.streams.iter().filter(|s| s.kind == kind).filter_map(|s| s.language.as_deref()) {
        if !seen.contains(language) {
            seen.push_str(language);
            seen.push_str(", ");
        }
    }
    seen.truncate(seen.len().saturating_sub(2));
    seen
}

async fn md5(body: &Body) -> std::io::Result<String> {
    let meter = Meter::new(Default::default());
    let mut reader = body.open(&meter).await?;
    let (mut hash, mut buf) = (Md5::new(), vec![0; 1 << 16]);
    loop {
        match reader.read(&mut buf).await? {
            0 => break,
            n => hash.update(&buf[..n]),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn html(style: &Style, file: &str, values: &Values) -> String {
    let mut name = escape_html(file);
    if !style.prefix.is_empty() {
        name = format!("{}{name}", spaces(&style.prefix));
    }
    if !style.suffix.is_empty() {
        let (stem, ext) = splitext(&name);
        name = format!("{stem}{}{ext}", spaces(&style.suffix));
    }
    if style.template.is_empty() {
        return match &style.font {
            Some(font) => format!("<{font}>{name}</{font}>"),
            None => name,
        };
    }
    let marked = mark(&style.template);
    let mut parts = marked.split('|');
    let mut caption = fill(parts.next().unwrap_or_default(), &name, values);
    for part in parts {
        let args: Vec<&str> = part.split(':').collect();
        let new = args.get(1).copied().unwrap_or_default();
        caption = match args.get(2).filter(|_| args.len() == 3).and_then(|n| n.parse::<usize>().ok()) {
            Some(count) => caption.replacen(args[0], new, count),
            None => caption.replace(args[0], new),
        };
    }
    unmark(&caption)
}

pub(crate) fn name(style: &Style, file: &str) -> String {
    let mut name = file.to_owned();
    if !style.prefix.is_empty() {
        let prefix = spaces(&untag(&style.prefix));
        if !name.starts_with(&prefix) {
            name = format!("{prefix}{name}");
        }
    }
    let suffix = spaces(&untag(&style.suffix));
    if name.chars().count() > 60 {
        let (stem, ext) = long_split(&name);
        let ext = format!("{suffix}{ext}");
        let keep = 64usize.saturating_sub(ext.chars().count());
        return stem.chars().take(keep).chain(ext.chars()).collect();
    }
    if suffix.is_empty() {
        return name;
    }
    let (stem, ext) = splitext(&name);
    format!("{stem}{suffix}{ext}")
}

fn long_split(name: &str) -> (&str, &str) {
    if names::is_archive(name)
        && let Some(base) = names::base_name(name)
        && let Some(ext) = name.strip_prefix(base)
    {
        return (base, ext);
    }
    if let Some(stem) = volume_stem(name) {
        return (stem, &name[stem.len()..]);
    }
    splitext(name)
}

fn volume_stem(name: &str) -> Option<&str> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some((rest, number)) = name.rsplit_once('.')
        && digits(number)
        && let Some(dot) = rest.rfind('.').filter(|&dot| dot > 0 && dot + 1 < rest.len())
    {
        return Some(&name[..dot]);
    }
    name.rmatch_indices(".part").find_map(|(at, _)| {
        let after = &name[at + 5..];
        let (number, ext) = after.split_once('.')?;
        (at > 0 && digits(number) && !ext.is_empty()).then(|| &name[..at])
    })
}

fn splitext(path: &str) -> (&str, &str) {
    let start = path.rfind('/').map_or(0, |i| i + 1);
    match path[start..].rfind('.') {
        Some(dot) if path[start..start + dot].chars().any(|c| c != '.') => path.split_at(start + dot),
        _ => (path, ""),
    }
}

fn untag(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        match rest[lt..].find('>') {
            Some(gt) => {
                out.push_str(&rest[..lt]);
                rest = &rest[lt + gt + 1..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

fn spaces(text: &str) -> String {
    text.replace(r"\s", " ")
}

fn mark(template: &str) -> String {
    template.replace(r"\|", "%%").replace(r"\{", "&%&").replace(r"\}", "$%$").replace(r"\s", " ")
}

fn unmark(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let (with, len) = match () {
            () if rest.starts_with("%%") => ("|", 2),
            () if rest.starts_with("&%&") => ("{", 3),
            () if rest.starts_with("$%$") => ("}", 3),
            () => (&rest[..c.len_utf8()], c.len_utf8()),
        };
        out.push_str(with);
        rest = &rest[len..];
    }
    out
}

fn fill(template: &str, name: &str, values: &Values) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            out.push_str(&rest[..1]);
            rest = &rest[2..];
            continue;
        }
        let close = rest.starts_with('{').then(|| rest.find('}')).flatten();
        let Some(close) = close else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
            continue;
        };
        let value = match rest[1..close].to_lowercase().as_str() {
            "filename" => name.to_owned(),
            key => match value(values, key) {
                Some(value) => escape_html(value),
                None => rest[..=close].to_owned(),
            },
        };
        out.push_str(&value);
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

fn value<'a>(values: &'a Values, key: &str) -> Option<&'a str> {
    Some(match key {
        "size" => &values.size,
        "duration" => &values.duration,
        "quality" => &values.quality,
        "languages" => &values.languages,
        "subtitles" => &values.subtitles,
        "md5_hash" => &values.md5_hash,
        "mime_type" => &values.mime_type,
        "prefilename" => &values.prefilename,
        "precaption" => &values.precaption,
        _ => return None,
    })
}
