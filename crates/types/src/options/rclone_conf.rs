//! Safety check of a user's `rclone.conf`: only known backends and plain option names, no local remotes, local files,
//! commands or host cloud identity. `check`: validates it; `hosts`: the servers one remote uses, itself or through the
//! remotes it wraps, for the address rules; `parse`: reads sections as rclone's parser does; `remote_name`: safe names.
//! Anything rclone could read differently is refused: `global.` and `override.` options, `%(name)s` values, sections
//! that inherit from another.

use std::net::Ipv6Addr;

const BACKENDS: &[&str] = &[
    "alias",
    "archive",
    "azureblob",
    "azurefiles",
    "b2",
    "box",
    "cache",
    "chunker",
    "cloudinary",
    "combine",
    "compress",
    "crypt",
    "doi",
    "dosya",
    "drime",
    "drive",
    "dropbox",
    "fichier",
    "filefabric",
    "filelu",
    "filen",
    "filescom",
    "ftp",
    "gcs",
    "gofile",
    "google cloud storage",
    "google photos",
    "googlecloudstorage",
    "googlephotos",
    "gphotos",
    "hasher",
    "hdfs",
    "hidrive",
    "http",
    "huaweidrive",
    "iclouddrive",
    "imagekit",
    "internetarchive",
    "internxt",
    "jottacloud",
    "kdrive",
    "koofr",
    "linkbox",
    "mailru",
    "mega",
    "memory",
    "netstorage",
    "onedrive",
    "opendrive",
    "oracleobjectstorage",
    "pcloud",
    "pikpak",
    "pixeldrain",
    "premiumizeme",
    "protondrive",
    "putio",
    "qingstor",
    "quatrix",
    "s3",
    "seafile",
    "sftp",
    "shade",
    "sharefile",
    "sia",
    "smb",
    "storj",
    "sugarsync",
    "swift",
    "tardigrade",
    "ulozto",
    "union",
    "uptobox",
    "webdav",
    "yandex",
    "zoho",
];

const FILES: &[&str] = &["_file", "_command", "_path", "_socket", "_ccache"];

const HOSTS: &[&str] =
    &["auth", "endpoint", "host", "hostname", "namenode", "proxy", "satellite_address", "upload_prefix", "url"];

type Section = (String, Vec<(String, String)>);

pub fn check(conf: &str) -> Result<(), String> {
    let sections = parse(conf)?;
    let known = |target: &str| {
        target.split_once(':').is_some_and(|(name, _)| !name.is_empty() && sections.iter().any(|(s, _)| s == name))
    };
    for (name, keys) in &sections {
        let kind = get(keys, "type").unwrap_or_default();
        let inherits = sections.iter().any(|(s, _)| name.strip_prefix(s.as_str()).is_some_and(|r| r.starts_with('.')));
        if !BACKENDS.contains(&kind) || inherits {
            return Err(name.clone());
        }
        if kind == "oracleobjectstorage" && !matches!(get(keys, "provider"), Some("user_principal_auth" | "no_auth")) {
            return Err(format!("{name}.provider"));
        }
        for (key, value) in keys {
            let plain = key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            let remote_command = kind == "sftp" && key.ends_with("sum_command");
            let names_a_file = key == "ssh" || (!remote_command && FILES.iter().any(|end| key.ends_with(end)));
            let host_identity = matches!(key.as_str(), "env_auth" | "use_msi" | "use_az") && value != "false";
            let elsewhere = match key.as_str() {
                "remote" => !known(value),
                "upstreams" => !value.split_whitespace().all(|item| {
                    known(if kind == "combine" { item.split_once('=').map_or("", |(_, target)| target) } else { item })
                }),
                _ => false,
            };
            if !plain || names_a_file || host_identity || elsewhere || value.contains("%(") {
                return Err(format!("{name}.{key}"));
            }
        }
    }
    Ok(())
}

pub fn hosts(conf: &str, remote: &str) -> Result<Vec<(String, String)>, String> {
    let sections = parse(conf)?;
    let mut used = vec![remote];
    let mut next = 0;
    while let Some(name) = used.get(next).copied() {
        next += 1;
        let keys = sections.iter().filter(|(s, _)| s == name).flat_map(|(_, keys)| keys);
        for (_, value) in keys.filter(|(key, _)| matches!(key.as_str(), "remote" | "upstreams")) {
            let wrapped = sections.iter().map(|(s, _)| s.as_str()).filter(|s| value.contains(&format!("{s}:")));
            let new: Vec<&str> = wrapped.filter(|s| !used.contains(s)).collect();
            used.extend(new);
        }
    }
    let mut found = Vec::new();
    for (name, keys) in sections.iter().filter(|(name, _)| used.contains(&name.as_str())) {
        let on = |key| get(keys, key).is_some_and(|value| !matches!(value, "" | "false"));
        if on("use_emulator") || (get(keys, "type") == Some("sia") && !on("api_url")) {
            found.push((name.clone(), "127.0.0.1".to_owned()));
        }
        for (key, value) in keys {
            let named =
                HOSTS.iter().any(|h| key.strip_suffix(h).is_some_and(|rest| rest.is_empty() || rest.ends_with('_')));
            let places: Vec<&str> = if value.contains("://") {
                value.match_indices("://").map(|(at, mark)| &value[at + mark.len()..]).collect()
            } else if named && !matches!(value.as_str(), "true" | "false") {
                vec![value]
            } else {
                continue;
            };
            for place in places {
                let place = place.split(['/', '?', '#', '"']).next().unwrap_or_default();
                let hosts = std::iter::once(place).chain(place.split([',', ';'])).map(host).filter(|h| !h.is_empty());
                found.extend(hosts.map(|host| (format!("{name}.{key}"), host)));
            }
        }
    }
    found.dedup();
    Ok(found)
}

fn host(place: &str) -> String {
    let place = place.rsplit('@').next().unwrap_or_default().trim();
    if place.parse::<Ipv6Addr>().is_ok() {
        return format!("[{place}]");
    }
    match place.split_once(']') {
        Some((address, _)) if address.starts_with('[') => format!("{address}]"),
        _ => place.split(':').next().unwrap_or_default().to_owned(),
    }
}

fn get<'a>(keys: &'a [(String, String)], key: &str) -> Option<&'a str> {
    keys.iter().find(|(k, _)| k == key).map(|(_, value)| value.as_str())
}

fn parse(conf: &str) -> Result<Vec<Section>, String> {
    let mut sections: Vec<Section> = Vec::new();
    let lines = conf.lines().map(str::trim).enumerate();
    for (n, line) in lines.filter(|(_, l)| !l.is_empty() && !l.starts_with(['#', ';'])) {
        let unreadable = || format!("line {}", n + 1);
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let name = name.trim();
            if !remote_name(name) || sections.iter().any(|(s, _)| s == name) {
                return Err(name.to_owned());
            }
            sections.push((name.to_owned(), Vec::new()));
            continue;
        }
        let at = line.find(['=', ':']).filter(|&at| at > 0).ok_or_else(unreadable)?;
        let Some((section, keys)) = sections.last_mut().filter(|_| !line.starts_with('[')) else {
            return Err(unreadable());
        };
        let unquote = |s: &str| s.trim().trim_matches(['"', '`']).trim().to_owned();
        let (key, value) = (unquote(&line[..at]).to_lowercase(), unquote(&line[at + 1..]));
        if keys.iter().any(|(k, _)| *k == key) {
            return Err(format!("{section}.{key}"));
        }
        keys.push((key, value));
    }
    Ok(sections)
}

fn remote_name(name: &str) -> bool {
    let chars = name.chars().all(|c| c.is_alphanumeric() || "_.+@- ".contains(c));
    let ends = !name.starts_with(['-', ' ']) && !name.ends_with(' ');
    chars && ends && !name.is_empty() && name != "DEFAULT" && !(cfg!(windows) && name.chars().count() == 1)
}

#[cfg(test)]
mod tests {
    use super::{check, hosts};

    #[test]
    fn refuses_what_reaches_past_the_remotes_own_options() {
        let drive = "[gd]\ntype = drive\n";
        for line in [
            "global.metadata_mapper = sh -c id",
            "Global.Metadata_Mapper = sh -c id",
            "override.metadata_mapper = sh -c id",
            "\"global.metadata_mapper\" = sh -c id",
            "` global.metadata_mapper` : sh -c id",
            "global.password-command = sh -c id",
        ] {
            assert!(check(&format!("{drive}{line}\n")).is_err(), "{line}");
        }
        assert_eq!(check(&format!("{drive}[zz]\ntype = archive\nremote = /etc/x.zip\n")), Err("zz.remote".into()));
        assert_eq!(check(&format!("{drive}[zz]\ntype = drive\nupstreams = /etc\n")), Err("zz.upstreams".into()));
        assert_eq!(check(&format!("{drive}[zz]\ntype = brandnew\n")), Err("zz".into()), "not a known backend");
        assert_eq!(check("[zz]\ntoken = {}\n"), Err("zz".into()), "no type");
        assert_eq!(check("[wd]\ntype = webdav\nunix_socket = /run/x\n"), Err("wd.unix_socket".into()));
        assert_eq!(check("[sm]\ntype = smb\nkerberos_ccache = /tmp/x\n"), Err("sm.kerberos_ccache".into()));
        let union = format!("{drive}[un]\ntype = union\nupstreams = /a=gd:/../etc\n");
        assert_eq!(check(&union), Err("un.upstreams".into()), "only combine names folders");
        let expanded = format!("{drive}[un]\ntype = union\nx = /etc\nupstreams = gd:a%(x)s\n");
        assert_eq!(check(&expanded), Err("un.upstreams".into()));
        assert_eq!(check(&format!("{drive}[gd.a]\ntype = alias\n")), Err("gd.a".into()), "keys come from [gd]");
    }

    #[test]
    fn real_configs_pass() {
        let conf = "[gd]\ntype = drive\nclient_id = x\nscope = drive\nteam_drive = 0A\ntoken = {\"access_token\":\"a\"}\n\
                    [r2]\ntype = s3\nprovider = Cloudflare\naccess_key_id = a\nendpoint = https://x.example.com\n\
                    [my.box]\ntype = sftp\nhost = nas.example.com\nuser = me\npass = x\nshell_type = unix\n\
                    md5sum_command = md5sum\nsha1sum_command = sha1sum\n\
                    [cr]\ntype = crypt\nremote = gd:My Files/secret\npassword = x\npassword2 = y\n\
                    [co]\ntype = combine\nupstreams = a=gd:a b=r2:b\n\
                    [un]\ntype = union\nupstreams = gd:a r2:b:ro\n";
        assert_eq!(check(conf), Ok(()));
    }

    #[test]
    fn every_server_a_config_names_is_found() {
        let found = |lines: &str| {
            let found = hosts(&format!("[srv]\n{lines}\n"), "srv").unwrap();
            found.into_iter().map(|(_, host)| host).collect::<Vec<_>>()
        };
        let has =
            |lines: &str, host: &str| assert!(found(lines).iter().any(|h| h == host), "{lines}: {:?}", found(lines));
        has("type = http\nurl = http://169.254.169.254/latest/", "169.254.169.254");
        has("type = webdav\nurl = https://u,v:p@127.0.0.1:80/x", "127.0.0.1");
        has("type = s3\nendpoint = 10.0.0.1:9000", "10.0.0.1");
        has("type = s3\nsts_endpoint = http://[::1]:9000", "[::1]");
        has("type = ftp\nhost = ::1", "[::1]");
        has("type = sftp\nhost = a.example\nsocks_proxy = u:p@localhost:1080", "localhost");
        has("type = hdfs\nnamenode = a.example:1,10.0.0.2:8020", "10.0.0.2");
        has("type = azurefiles\nconnection_string = A=b;FileEndpoint=http://10.0.0.3;C=d", "10.0.0.3");
        has("type = drive\nservice_account_credentials = {\"token_uri\":\"http://10.0.0.4/t\"}", "10.0.0.4");
        has("type = azureblob\nuse_emulator = true", "127.0.0.1");
        has("type = sia", "127.0.0.1");
        assert!(found("type = s3\nuse_accelerate_endpoint = true\naccess_key_id = a").is_empty());
    }

    #[test]
    fn refuses_local_files_commands_and_the_hosts_identity() {
        let drive = "[gd]\ntype = drive\ntoken = {}\n";
        assert_eq!(check("[lo]\ntype = local\n"), Err("lo".into()));
        assert_eq!(check(&format!("{drive}[etc]\ntype = alias\nremote = /etc\n")), Err("etc.remote".into()));
        assert_eq!(check("[sf]\ntype = sftp\nssh = sh -c id\n"), Err("sf.ssh".into()));
        assert_eq!(check("[sf]\ntype = s3\nenv_auth = true\n"), Err("sf.env_auth".into()));
        assert_eq!(check("[az]\ntype = azureblob\naccount = a\nuse_az = true\n"), Err("az.use_az".into()));
        let oci = |line: &str| check(&format!("[oc]\ntype = oracleobjectstorage\n{line}namespace = n\n"));
        for provider in ["", "env_auth", "instance_principal_auth", "resource_principal_auth"] {
            let line = if provider.is_empty() { String::new() } else { format!("provider = {provider}\n") };
            assert_eq!(oci(&line), Err("oc.provider".into()), "{provider}");
        }
        assert_eq!(oci("provider = no_auth\n"), Ok(()));
        assert_eq!(check(&format!("{drive}[cr]\ntype = crypt\nremote = gd:secret\n")), Ok(()));
        assert_eq!(check(&format!("{drive}[cr]\ntype = crypt\nremote = :local:/etc\n")), Err("cr.remote".into()));
        assert_eq!(check(&format!("{drive}[un]\ntype = union\nupstreams = gd:a gd:b:ro\n")), Ok(()));
    }

    #[test]
    fn refuses_what_rclone_would_read_differently() {
        let sftp = "[sf]\ntype = sftp\nhost = h\n";
        assert_eq!(check("[lo]\ntype: local\n"), Err("lo".into()), "goconfig also splits at `:`");
        assert_eq!(check("[lo]\n\"type\" = `local`\n"), Err("lo".into()));
        assert_eq!(check("[lo]\ntype = drive\ntype = local\n"), Err("lo.type".into()));
        assert_eq!(check("[al]\ntype = alias\nremote = gd:\n[al]\nremote = /etc\n"), Err("al".into()));
        assert_eq!(check("type = local\n[xx]\n"), Err("line 1".into()));
        assert_eq!(check("[DEFAULT]\ntype = local\n"), Err("DEFAULT".into()));
        assert_eq!(check("[g]\ntype = drive\n").is_err(), cfg!(windows), "a drive letter on Windows");
        assert_eq!(check(&format!("{sftp}[sf,ssh=sh -c id]\ntype = memory\n")), Err("sf,ssh=sh -c id".into()));
        assert_eq!(
            check(&format!("{sftp}[al]\ntype = alias\nremote = sf,ssh=id:\n")),
            Err("al.remote".into()),
            "a connection string names no section"
        );
    }
}
