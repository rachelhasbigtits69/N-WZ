//! Output names of a `-ff` command. `outputs`: every argument starting with `mltb` becomes a file named after the
//! input, numbered `ffmpeg<N>.` counting the tokens ahead of the user's command; `split`: stem and extension.

use std::path::{Path, PathBuf};

const LEAD: usize = 9;

pub(super) fn outputs(argv: &[String], dir: &Path, stem: &str, ext: &str) -> Vec<(usize, PathBuf)> {
    let mut ext = ext.to_owned();
    let mut named = Vec::new();
    for (i, arg) in argv.iter().enumerate().filter(|(_, a)| a.starts_with("mltb")) {
        let mut prefix = format!("ffmpeg{}.", i + LEAD);
        if arg != "mltb" {
            let (base, own) = split(arg);
            if own.is_empty() {
                prefix.clear();
            } else {
                if own != ext || base != "mltb" {
                    prefix.clear();
                }
                ext.clear();
            }
        }
        named.push((i, dir.join(format!("{prefix}{}{ext}", arg.replace("mltb", stem)))));
    }
    named
}

fn split(arg: &str) -> (&str, &str) {
    let ext = Path::new(arg).extension().map_or(0, |e| e.len() + 1);
    arg.split_at(arg.len() - ext)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::outputs;

    fn names(command: &str, ext: &str) -> Vec<String> {
        let argv: Vec<String> = command.split_whitespace().map(String::from).collect();
        outputs(&argv, Path::new("d"), "Film", ext)
            .into_iter()
            .map(|(_, p)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn outputs_are_named_as_wzmlx_names_them() {
        assert_eq!(names("-i in -c copy mltb.mkv", ".mkv"), ["ffmpeg13.Film.mkv"]);
        assert_eq!(names("-i in -c copy mltb", ".mkv"), ["ffmpeg13.Film.mkv"]);
        assert_eq!(names("-i in -c copy mltb.mp4", ".mkv"), ["Film.mp4"]);
        assert_eq!(names("-i in -c copy mltb_x", ".mkv"), ["Film_x.mkv"]);
        assert_eq!(names("-i in -map 0:a mltb.m4a -map 0:s mltb", ".mkv"), ["Film.m4a", "ffmpeg16.Film"]);
        assert_eq!(names("-i in -c copy mltb-mltb.MKV", ".mkv"), ["Film-Film.MKV"], "the extension's case counts");
    }
}
