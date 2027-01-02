//! Classifies MEGA links. `kind`: file or folder `Kind`, `None` if not MEGA; `subfolder`: the subfolder handle in a
//! folder link.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Folder { sub: Option<String> },
}

pub(crate) fn kind(link: &str) -> Option<Kind> {
    let scheme_end = link.find("://")?;
    let scheme = &link[..scheme_end];
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let rest = &link[scheme_end + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if host != "mega.nz" && host != "mega.co.nz" {
        return None;
    }
    if link.contains("/folder/") || link.contains("#F!") {
        Some(Kind::Folder { sub: subfolder(link) })
    } else {
        Some(Kind::File)
    }
}

fn subfolder(link: &str) -> Option<String> {
    let (sep, at) = [("/folder/", '#'), ("#F!", '!')].into_iter().find(|&(sep, _)| link.split(sep).count() >= 3)?;
    let last = link.rsplit(sep).next().unwrap_or("");
    let handle = cut(cut(cut(last, at), '/'), '?');
    (!handle.is_empty()).then(|| handle.to_owned())
}

fn cut(s: &str, at: char) -> &str {
    match s.find(at) {
        Some(i) => &s[..i],
        None => s,
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, kind};

    #[test]
    fn mega_links_give_their_kind_and_subfolder() {
        let table = [
            ("https://mega.nz/file/AbCd1234#key", Some(Kind::File)),
            ("https://www.MEGA.co.nz/#!AbCd1234!key", Some(Kind::File)),
            ("https://mega.nz/folder/AbCd1234#key", Some(Kind::Folder { sub: None })),
            (
                "https://mega.nz/folder/AbCd1234#key/folder/SubH4ndl",
                Some(Kind::Folder { sub: Some("SubH4ndl".to_owned()) }),
            ),
            ("https://mega.nz/#F!AbCd1234!key", Some(Kind::Folder { sub: None })),
            ("https://mega.nz/#F!AbCd1234!key!SubH4ndl", Some(Kind::Folder { sub: None })),
            ("https://mega.nz/#F!AbCd1234!key#F!SubH4ndl!x", Some(Kind::Folder { sub: Some("SubH4ndl".to_owned()) })),
            ("https://mega.io/file/x#k", None),
            ("https://mega.nz.evil.com/file/x", None),
            ("https://user@mega.nz/file/x", None),
            ("https://mega.nz:443/file/x", None),
            ("mega.nz/file/x", None),
            ("https://evil.com/mega.nz/file/x", None),
        ];
        for (link, expected) in table {
            assert_eq!(kind(link), expected, "{link}");
        }
    }
}
