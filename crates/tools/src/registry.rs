//! Tool registry. `Roots`: where tools are looked for, in priority order; `Registry`: `discover`, which also takes the
//! programs a `tool.toml` names in a folder of `PATH`, as RView's shared folder has, `find` (`7z` or `7zz`, and
//! `sabnzbd` or Debian's `sabnzbdplus`); `executable`: path check with `.exe` on Windows.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use serde::Deserialize;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("bad {}: {source}", path.display())]
    Manifest { path: PathBuf, source: toml::de::Error },
}

#[derive(Debug, Clone, Default)]
pub struct Roots {
    pub config: BTreeMap<String, PathBuf>,
    pub images: PathBuf,
    pub path: Vec<PathBuf>,
}

impl Roots {
    #[must_use]
    pub fn system(config: BTreeMap<String, PathBuf>) -> Self {
        let exe = env::current_exe().ok();
        let mut path = exe.and_then(|exe| Some(beside(&exe.parent()?.join("tools")))).unwrap_or_default();
        path.extend(env::var_os("PATH").iter().flat_map(env::split_paths));
        #[cfg(windows)]
        path.extend(installed(|key| env::var_os(key)));
        Self { config, images: "/opt/wz".into(), path }
    }
}

fn beside(tools: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(tools) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.is_dir()).collect();
    dirs.sort();
    let inner = dirs.into_iter().flat_map(|dir| [dir.join("bin"), dir]);
    std::iter::once(tools.to_owned()).chain(inner).collect()
}

#[cfg(windows)]
fn installed(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<PathBuf> {
    [
        ("LOCALAPPDATA", r"Microsoft\WinGet\Links"),
        ("ProgramFiles", r"WinGet\Links"),
        ("ProgramFiles", "7-Zip"),
        ("ProgramFiles(x86)", "7-Zip"),
    ]
    .into_iter()
    .filter_map(|(key, dir)| Some(PathBuf::from(var(key)?).join(dir)))
    .collect()
}

#[derive(Deserialize)]
struct Manifest {
    bin: BTreeMap<String, PathBuf>,
}

#[derive(Debug, Default)]
pub struct Registry {
    bins: BTreeMap<String, PathBuf>,
    path: Vec<PathBuf>,
}

impl Registry {
    pub fn discover(roots: Roots) -> Result<Self, Error> {
        let mut bins = BTreeMap::new();
        for dir in image_dirs(&roots.images)? {
            for (name, bin) in manifest(&dir)? {
                bins.entry(name).or_insert(bin);
            }
        }
        for (name, bin) in roots.path.iter().flat_map(|dir| manifest(dir).unwrap_or_default()) {
            bins.entry(name).or_insert(bin);
        }
        for (name, path) in roots.config {
            if path.is_dir() {
                bins.extend(manifest(&path)?);
            } else if let Some(bin) = executable(path) {
                bins.insert(name, bin);
            }
        }
        Ok(Self { bins, path: roots.path })
    }

    #[must_use]
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let one = |name: &str| {
            self.bins.get(name).cloned().or_else(|| self.path.iter().find_map(|dir| executable(dir.join(name))))
        };
        one(name).or_else(|| match name {
            "7z" => one("7zz"),
            "sabnzbd" => one("sabnzbdplus"),
            _ => None,
        })
    }
}

fn image_dirs(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(Error::Read { path: root.into(), source });
        }
    };
    let mut dirs: Vec<PathBuf> =
        entries.filter_map(|entry| Some(entry.ok()?.path())).filter(|dir| dir.join("tool.toml").is_file()).collect();
    dirs.sort();
    Ok(dirs)
}

fn manifest(dir: &Path) -> Result<BTreeMap<String, PathBuf>, Error> {
    let path = dir.join("tool.toml");
    let text = fs::read_to_string(&path).map_err(|source| Error::Read { path: path.clone(), source })?;
    let manifest: Manifest = toml::from_str(&text).map_err(|source| Error::Manifest { path, source })?;
    Ok(manifest.bin.into_iter().filter_map(|(name, rel)| Some((name, executable(dir.join(rel))?))).collect())
}

fn executable(path: PathBuf) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path);
    }
    let mut exe = path.into_os_string();
    exe.push(env::consts::EXE_SUFFIX);
    let exe = PathBuf::from(exe);
    exe.is_file().then_some(exe)
}

#[cfg(test)]
mod tests {
    use std::env::consts::EXE_SUFFIX;
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{Registry, Roots};

    fn bin(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(format!("{name}{EXE_SUFFIX}"));
        fs::create_dir_all(dir).unwrap();
        fs::write(&path, "").unwrap();
        path
    }

    fn tool(dir: &Path, bins: &[&str]) {
        let lines: Vec<String> = bins.iter().map(|b| format!("{b} = \"bin/{b}\"")).collect();
        let toml = format!("name = \"x\"\nversion = \"1\"\n[bin]\n{}\n", lines.join("\n"));
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("tool.toml"), toml).unwrap();
        for b in bins {
            bin(&dir.join("bin"), b);
        }
    }

    #[test]
    fn config_beats_images_which_beat_path_and_missing_tools_are_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let (cfg, images, path) = (tmp.path().join("cfg"), tmp.path().join("opt"), tmp.path().join("path"));
        tool(&cfg.join("ffmpeg"), &["ffmpeg"]);
        let rclone = bin(&cfg, "rclone");
        tool(&images.join("ffmpeg"), &["ffmpeg", "ffprobe"]);
        for name in ["ffmpeg", "ffprobe", "aria2c", "rclone"] {
            bin(&path, name);
        }
        let config = [("ffmpeg", cfg.join("ffmpeg")), ("rclone", cfg.join("rclone"))];
        let roots = Roots {
            config: config.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            images: images.clone(),
            path: vec![tmp.path().join("absent"), path.clone()],
        };
        let registry = Registry::discover(roots).unwrap();

        let exe = |dir: &Path, name: &str| Some(dir.join(format!("{name}{EXE_SUFFIX}")));
        assert_eq!(registry.find("ffmpeg"), exe(&cfg.join("ffmpeg/bin"), "ffmpeg"));
        assert_eq!(registry.find("rclone"), Some(rclone));
        assert_eq!(registry.find("ffprobe"), exe(&images.join("ffmpeg/bin"), "ffprobe"));
        assert_eq!(registry.find("aria2c"), exe(&path, "aria2c"));
        assert_eq!(registry.find("7z"), None);

        bin(&path, "7zz");
        let registry = Registry { path: vec![path.clone()], ..Registry::default() };
        assert_eq!(registry.find("7z"), exe(&path, "7zz"), "Debian's 7zip");
        let plus = bin(&path, "sabnzbdplus");
        assert_eq!(registry.find("sabnzbd"), Some(plus), "Debian's SABnzbd");
    }

    #[test]
    fn a_tool_unpacked_beside_the_bot_is_found() {
        let tmp = tempfile::tempdir().unwrap();
        let tools = tmp.path().join("tools");
        let want = [
            ("yt-dlp", bin(&tools, "yt-dlp")),
            ("ffmpeg", bin(&tools.join("ffmpeg-8.0/bin"), "ffmpeg")),
            ("rclone", bin(&tools.join("rclone-v1.76"), "rclone")),
        ];
        let registry = Registry { path: super::beside(&tools), ..Registry::default() };
        for (name, path) in want {
            assert_eq!(registry.find(name), Some(path));
        }
        assert!(super::beside(&tmp.path().join("absent")).is_empty());
    }

    #[test]
    fn a_tool_toml_on_path_names_programs_in_its_subfolders_and_a_broken_one_is_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let (own, shared, broken) = (tmp.path().join("own"), tmp.path().join("shared"), tmp.path().join("broken"));
        for name in ["java", "qbittorrent", "rclone"] {
            bin(&own, name);
        }
        let java = bin(&shared.join("java/bin"), "java");
        let client = bin(&shared.join("qbittorrent"), "qbittorrent");
        let toml =
            "[bin]\njava = \"java/bin/java\"\nqbittorrent-nox = \"qbittorrent/qbittorrent\"\nrclone = \"none\"\n";
        fs::write(shared.join("tool.toml"), toml).unwrap();
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("tool.toml"), "bin = 3").unwrap();
        let roots = Roots { path: vec![broken, own.clone(), shared], ..Roots::default() };
        let registry = Registry::discover(roots).unwrap();
        assert_eq!(registry.find("java"), Some(java));
        assert_eq!(registry.find("qbittorrent-nox"), Some(client));
        assert_eq!(registry.find("rclone"), Some(own.join(format!("rclone{EXE_SUFFIX}"))));
        let roots = Roots { path: vec![own], ..Roots::default() };
        assert_eq!(Registry::discover(roots).unwrap().find("qbittorrent-nox"), None, "a person's own client");
    }

    #[cfg(windows)]
    #[test]
    fn installers_folders_follow_the_machines_own_variables() {
        let dirs = super::installed(|key| (key == "ProgramFiles").then(|| r"D:\Programme".into()));
        assert_eq!(dirs, [PathBuf::from(r"D:\Programme\WinGet\Links"), PathBuf::from(r"D:\Programme\7-Zip")]);
    }

    #[test]
    fn a_broken_tool_toml_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("ffmpeg")).unwrap();
        fs::write(tmp.path().join("ffmpeg/tool.toml"), "bin = 3").unwrap();
        let roots = Roots { images: tmp.path().into(), ..Roots::default() };
        assert!(Registry::discover(roots).is_err());
    }
}
