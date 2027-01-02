//! A fake `rclone` program for tests; config keys script remotes and failures, uploads land under `.remote/`, and it
//! touches only its task folder.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const SWITCHES: [&str; 13] = [
    "--fast-list",
    "-P",
    "-L",
    "--ignore-case",
    "-M",
    "--stat",
    "--no-mimetype",
    "--no-modtime",
    "--json",
    "--drive-acknowledge-abuse",
    "-R",
    "--files-only",
    "--dirs-only",
];
const CHUNK: u64 = 8192;
const RATE_LIMIT: &str = "googleapi: Error 403: Rate Limit Exceeded, rateLimitExceeded RATE_LIMIT_EXCEEDED";

type Section = BTreeMap<String, String>;
type Failure = (u8, String);

struct Remote {
    files: Vec<(String, u64)>,
    section: Section,
    path: String,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, error)) => {
            _ = writeln!(std::io::stderr(), "{error}");
            ExitCode::from(code)
        }
    }
}

fn run() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut positional, mut flags) = (Vec::new(), BTreeMap::new());
    let mut it = args.iter().skip(1);
    while let Some(arg) = it.next() {
        if !arg.starts_with('-') {
            positional.push(arg.as_str());
        } else if let Some((key, value)) = arg.split_once('=') {
            flags.insert(key, value);
        } else if SWITCHES.contains(&arg.as_str()) {
            flags.insert(arg.as_str(), "");
        } else {
            flags.insert(arg.as_str(), it.next().map_or("", String::as_str));
        }
    }
    let config = flags.get("--config").ok_or((2, "fake rclone: no --config".to_owned()))?;
    let text = std::fs::read_to_string(config).map_err(|e| (1, format!("fake rclone: config: {e}")))?;
    let sections = parse(&text);
    let remote = |arg: &str| remote(&sections, arg);
    match (args.first().map_or("", String::as_str), positional.as_slice()) {
        ("lsjson", [source]) if flags.contains_key("--stat") => {
            let Remote { files, section, path } = remote(source)?;
            let name = path.rsplit('/').next().unwrap_or_default();
            let mime = section.get("mime").cloned().unwrap_or_else(|| "application/octet-stream".into());
            match files.as_slice() {
                [(file, size)] if *file == path => say(&format!(
                    r#"{{"Path":"{path}","Name":"{name}","Size":{size},"IsDir":false,"MimeType":"{mime}"}}"#
                )),
                [] if !path.is_empty() => Err((3, "error: object not found".into())),
                _ => say(&format!(
                    r#"{{"Path":"{path}","Name":"{name}","Size":-1,"IsDir":true,"MimeType":"inode/directory"}}"#
                )),
            }
        }
        ("size", [source]) => {
            let files = stored(&sections, source)?;
            let bytes: u64 = files.iter().map(|(_, size)| size).sum();
            say(&format!(r#"{{"count":{},"bytes":{bytes},"sizeless":0}}"#, files.len()))
        }
        ("move" | "copy", [source, dest]) if !is_remote(source) => {
            let (section, store) = store(&sections, dest)?;
            put(Path::new(source), &store, args[0] == "move", section.contains_key("slow"))
        }
        ("lsjson", [source]) => {
            let store = store(&sections, source)?.1;
            let paths: Vec<PathBuf> = if store.is_file() {
                vec![store]
            } else {
                let entries = std::fs::read_dir(&store).map_err(|e| (3, format!("error: directory not found: {e}")))?;
                entries.flatten().map(|entry| entry.path()).collect()
            };
            let mut listed: Vec<String> = paths
                .iter()
                .map(|path| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let (size, dir) = std::fs::metadata(path).map_or((0, false), |m| (m.len(), m.is_dir()));
                    let size = if dir { -1 } else { i64::try_from(size).unwrap_or(0) };
                    format!(r#"{{"Path":"{name}","Name":"{name}","Size":{size},"IsDir":{dir},"ID":"id-{name}"}}"#)
                })
                .collect();
            listed.sort();
            say(&format!("[\n{}\n]", listed.join(",\n")))
        }
        ("link", [source]) => {
            let section = store(&sections, source)?.0;
            let path = source.split_once(':').map_or("", |(_, p)| p.trim_matches('/'));
            match section.get("link") {
                Some(link) => say(&format!("{link}/{path}")),
                None => Err((1, "error: link: this remote doesn't support public links".into())),
            }
        }
        ("copy" | "sync", [source, dest]) => {
            let Remote { files, section, path } = remote(source)?;
            if files.is_empty() && !path.is_empty() {
                return Err((3, "error: directory not found".into()));
            }
            let target = if is_remote(dest) { store(&sections, dest)?.1 } else { PathBuf::from(dest) };
            if args[0] == "sync" && target.is_dir() {
                std::fs::remove_dir_all(&target).map_err(|e| (1, format!("fake rclone: {e}")))?;
            }
            copy(&files, &path, &target, section.contains_key("slow"))
        }
        ("lsf", [source]) => {
            let store = store(&sections, source)?.1;
            let listed = if flags.contains_key("--dirs-only") { dirs(&store) } else { files(&store) };
            for line in listed {
                say(&line)?;
            }
            Ok(())
        }
        _ => Err((2, format!("fake rclone: can't {args:?}"))),
    }
}

fn parse(text: &str) -> BTreeMap<String, Section> {
    let mut sections = BTreeMap::new();
    let mut current = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = name.to_owned();
            sections.insert(current.clone(), Section::new());
        } else if let (Some((key, value)), Some(section)) = (line.split_once('='), sections.get_mut(&current)) {
            section.insert(key.trim().to_owned(), value.trim().to_owned());
        }
    }
    sections
}

fn section<'a>(sections: &'a BTreeMap<String, Section>, arg: &'a str) -> Result<(&'a Section, &'a str), Failure> {
    let (name, path) = arg.split_once(':').ok_or_else(|| (2, format!("fake rclone: {arg} is no remote")))?;
    let section = sections.get(name).ok_or_else(|| {
        (1, format!("Failed to create file system for \"{arg}\": didn't find section in config file"))
    })?;
    if let Some(error) = section.get("fail") {
        return Err((1, error.clone()));
    }
    if let Some(file) = section.get("service_account_file")
        && std::fs::read_to_string(file).unwrap_or_default().contains("RATE_LIMIT_EXCEEDED")
    {
        return Err((1, RATE_LIMIT.into()));
    }
    Ok((section, path))
}

fn is_remote(arg: &str) -> bool {
    arg.split_once(':')
        .is_some_and(|(name, rest)| !name.is_empty() && !name.contains(['/', '\\']) && !rest.starts_with(['/', '\\']))
}

fn store(sections: &BTreeMap<String, Section>, arg: &str) -> Result<(Section, PathBuf), Failure> {
    let (section, path) = section(sections, arg)?;
    let name = arg.split_once(':').map_or(arg, |(name, _)| name);
    let key = ["team_drive", "root_folder_id"].iter().find_map(|k| section.get(*k)).map_or(name, String::as_str);
    let mut store = PathBuf::from(".remote").join(key);
    store.extend(path.split('/').filter(|p| !p.is_empty()));
    Ok((section.clone(), store))
}

fn put(source: &Path, store: &Path, delete: bool, slow: bool) -> Result<(), Failure> {
    let io = |e: std::io::Error| (1, format!("fake rclone: {e}"));
    let files = if source.is_dir() {
        let mut files = Vec::new();
        walk(source, &mut files).map_err(io)?;
        files.into_iter().map(|f| (store.join(f.strip_prefix(source).unwrap_or(&f)), f)).collect()
    } else {
        vec![(store.join(source.file_name().unwrap_or_default()), source.to_owned())]
    };
    let sizes: Vec<u64> = files.iter().map(|(_, f)| std::fs::metadata(f).map_or(0, |m| m.len())).collect();
    let total: u64 = sizes.iter().sum();
    let mut done = 0;
    for (to, from) in &files {
        let bytes = std::fs::read(from).map_err(io)?;
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        let mut out = std::fs::File::create(to).map_err(io)?;
        for chunk in bytes.chunks(usize::try_from(CHUNK).unwrap_or(8192)) {
            out.write_all(chunk).map_err(io)?;
            done += chunk.len() as u64;
            let percent = done * 100 / total.max(1);
            say(&format!("Transferred:   \t   {done} B / {total} B, {percent}%, 1 KiB/s, ETA 1s"))?;
            if slow {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        if delete {
            std::fs::remove_file(from).map_err(io)?;
        }
    }
    Ok(())
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn remote(sections: &BTreeMap<String, Section>, arg: &str) -> Result<Remote, Failure> {
    let (section, path) = section(sections, arg)?;
    let path = path.trim_matches('/').to_owned();
    let spec = ["files", "team_drive", "root_folder_id"].iter().find_map(|k| section.get(*k)).cloned();
    let files = spec
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|f| f.rsplit_once(':'))
        .map(|(p, size)| (p.to_owned(), size.parse().unwrap_or(0)))
        .filter(|(p, _)| path.is_empty() || *p == path || p.starts_with(&format!("{path}/")))
        .collect();
    Ok(Remote { files, section: section.clone(), path })
}

fn stored(sections: &BTreeMap<String, Section>, arg: &str) -> Result<Vec<(String, u64)>, Failure> {
    if let Ok((_, store)) = store(sections, arg) {
        if store.is_file() {
            let size = std::fs::metadata(&store).map_or(0, |m| m.len());
            let name = store.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            return Ok(vec![(name, size)]);
        }
        if store.is_dir() {
            let mut found = Vec::new();
            if walk(&store, &mut found).is_err() {
                return Ok(Vec::new());
            }
            return Ok(found
                .into_iter()
                .map(|f| (relative(&store, &f), std::fs::metadata(&f).map_or(0, |m| m.len())))
                .collect());
        }
    }
    Ok(remote(sections, arg)?.files)
}

fn files(root: &Path) -> Vec<String> {
    if root.is_file() {
        return vec![root.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())];
    }
    let mut found = Vec::new();
    if walk(root, &mut found).is_err() {
        return Vec::new();
    }
    found.iter().map(|f| relative(root, f)).collect()
}

fn dirs(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    collect_dirs(root, root, &mut found);
    found
}

fn collect_dirs(dir: &Path, root: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.push(format!("{}/", relative(root, &path)));
            collect_dirs(&path, root, found);
        }
    }
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map_or_else(|_| path.to_string_lossy().into_owned(), |p| p.to_string_lossy().replace('\\', "/"))
}

fn copy(files: &[(String, u64)], path: &str, dest: &Path, slow: bool) -> Result<(), Failure> {
    let io = |e: std::io::Error| (1, format!("fake rclone: {e}"));
    let total: u64 = files.iter().map(|(_, size)| size).sum();
    let mut done = 0;
    for (file, size) in files {
        let relative = match file.strip_prefix(path) {
            _ if file == path => file.rsplit('/').next().unwrap_or(file),
            Some(rest) => rest.trim_start_matches('/'),
            None => file,
        };
        let target = dest.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        let mut out = std::fs::File::create(&target).map_err(io)?;
        let mut offset = 0;
        while offset < *size {
            let n = CHUNK.min(size - offset);
            let bytes: Vec<u8> = (offset..offset + n).map(|i| u8::try_from(i % 251).unwrap_or(0)).collect();
            out.write_all(&bytes).map_err(io)?;
            (offset, done) = (offset + n, done + n);
            let percent = done * 100 / total.max(1);
            say(&format!("Transferred:   \t   {done} B / {total} B, {percent}%, 1 KiB/s, ETA 1s"))?;
            if slow {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Ok(())
}

fn say(line: &str) -> Result<(), Failure> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).map_err(|e| (1, e.to_string()))
}
