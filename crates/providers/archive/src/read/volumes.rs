//! Split `.zip.001` and `.7z.001` volumes read as one stream. `volumes`: the gapless parts; `Joined`: reads and seeks
//! across them, opening each without following links.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use rmlx_tools::files;

pub(crate) fn volumes(folder: &Path, archive: &Path) -> Vec<PathBuf> {
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some((stem, digits)) =
        name.rsplit_once('.').filter(|(_, d)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    else {
        return vec![archive.to_owned()];
    };
    if digits.trim_start_matches('0') != "1" {
        return vec![archive.to_owned()];
    }
    let width = digits.len();
    (1..)
        .map(|n| archive.with_file_name(format!("{stem}.{n:0width$}")))
        .take_while(|part| folder.join(part).is_file())
        .collect()
}

#[derive(Debug)]
pub(crate) struct Joined {
    parts: Vec<(File, u64)>,
    len: u64,
    pos: u64,
}

impl Joined {
    pub(crate) fn open(folder: &Path, parts: &[PathBuf]) -> io::Result<Self> {
        let mut opened = Vec::new();
        for part in parts {
            let file = files::beneath(folder, part)?;
            let len = file.metadata()?.len();
            opened.push((file, len));
        }
        let len = opened.iter().map(|(_, len)| len).sum();
        Ok(Self { parts: opened, len, pos: 0 })
    }
}

impl Read for Joined {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut start = 0;
        for (file, len) in &mut self.parts {
            if self.pos < start + *len {
                file.seek(SeekFrom::Start(self.pos - start))?;
                let want = usize::try_from(start + *len - self.pos).unwrap_or(usize::MAX).min(buf.len());
                let read = file.read(&mut buf[..want])?;
                self.pos += read as u64;
                return Ok(read);
            }
            start += *len;
        }
        Ok(0)
    }
}

impl Seek for Joined {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let to = match pos {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = to.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};

    use super::{Joined, volumes};

    #[test]
    fn volumes_read_as_one_file() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in [("a.7z.001", "abc"), ("a.7z.002", "de"), ("a.7z.003", "f"), ("a.7z.005", "x")] {
            fs::write(dir.path().join(name), bytes).unwrap();
        }
        let parts = volumes(dir.path(), Path::new("a.7z.001"));
        assert_eq!(parts, ["a.7z.001", "a.7z.002", "a.7z.003"].map(PathBuf::from));
        assert_eq!(volumes(dir.path(), Path::new("a.zip")), [PathBuf::from("a.zip")]);
        let mut joined = Joined::open(dir.path(), &parts).unwrap();
        let mut all = String::new();
        joined.read_to_string(&mut all).unwrap();
        assert_eq!(all, "abcdef");
        joined.seek(SeekFrom::End(-3)).unwrap();
        let mut tail = String::new();
        joined.read_to_string(&mut tail).unwrap();
        assert_eq!(tail, "def");
    }
}
