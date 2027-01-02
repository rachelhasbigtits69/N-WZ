//! Picks the file name as aria2c does: `-n`, `Content-Disposition`, URL segment, then `index.html`, always made safe.
//! `pick`; `from_disposition`, `params`, `unquote`, `decode`: parsing.

use percent_encoding::percent_decode_str;
use rmlx_net::Url;
use rmlx_net::header::HeaderValue;

const FALLBACK: &str = "index.html";

pub(crate) fn pick(given: Option<&str>, disposition: Option<&HeaderValue>, url: &Url) -> String {
    let from_url = || url.path_segments().and_then(|mut s| s.next_back()).map(decode);
    given
        .map(str::to_owned)
        .or_else(|| disposition.and_then(|v| from_disposition(&String::from_utf8_lossy(v.as_bytes()))))
        .or_else(from_url)
        .filter(|name| !name.trim().is_empty())
        .map(|name| rmlx_tools::files::name(name.trim()))
        .unwrap_or_else(|| FALLBACK.to_owned())
}

fn from_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    let mut extended = None;
    for param in params(value) {
        let Some((key, raw)) = param.split_once('=') else { continue };
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => extended = raw.trim().splitn(3, '\'').nth(2).map(decode),
            "filename" => plain = Some(decode(&unquote(raw.trim()))),
            _ => {}
        }
    }
    let name = extended.or(plain)?;
    name.rsplit(['/', '\\']).next().map(str::to_owned).filter(|n| !n.is_empty())
}

fn params(value: &str) -> Vec<&str> {
    let (mut out, mut start, mut quoted, mut escaped) = (Vec::new(), 0, false, false);
    for (i, c) in value.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => {
                out.push(&value[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&value[start..]);
    out
}

fn unquote(raw: &str) -> String {
    let Some(inner) = raw.strip_prefix('"').map(|r| r.strip_suffix('"').unwrap_or(r)) else { return raw.to_owned() };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    out
}

fn decode(raw: &str) -> String {
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use rmlx_net::Url;
    use rmlx_net::header::HeaderValue;

    use super::pick;

    fn name(given: Option<&str>, disposition: Option<&str>, url: &str) -> String {
        let header = disposition.map(|d| HeaderValue::from_bytes(d.as_bytes()).unwrap());
        pick(given, header.as_ref(), &Url::parse(url).unwrap())
    }

    #[test]
    fn names_follow_aria2c_and_stay_inside_the_folder() {
        let url = "http://h/dir/from%20url.bin?x=1";
        let utf8 = "attachment; filename=\"plain.bin\"; filename*=UTF-8''%E2%82%AC%20rates.txt";
        assert_eq!(name(None, Some(utf8), url), "€ rates.txt");
        assert_eq!(
            name(None, Some("attachment; filename=\"a;b \\\"c.zip\""), url),
            if cfg!(windows) { "a;b c.zip" } else { "a;b \"c.zip" }
        );
        assert_eq!(name(None, Some("attachment; filename=\"../../etc/passwd\""), url), "passwd");
        assert_eq!(name(None, Some("inline"), url), "from url.bin");
        assert_eq!(name(Some("../x/y"), Some(utf8), url), "xy");
        assert_eq!(name(None, None, "http://h/"), "index.html");
        assert_eq!(name(None, None, "http://h/a%2F..%2Fb"), "a.b");
    }
}
