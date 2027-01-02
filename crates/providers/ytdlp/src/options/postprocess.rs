//! yt-dlp postprocessor flags. `audio`: parses an audio choice; `audio_ext`: converted extension; `postprocessors`:
//! metadata, chapters, audio conversion and thumbnails.

const EMBEDS: [&str; 10] = [".mp3", ".mkv", ".mka", ".ogg", ".opus", ".flac", ".m4a", ".mp4", ".mov", ".m4v"];

pub(crate) fn audio(qual: &str) -> Option<(&str, &str, &str)> {
    let mut parts = qual.split('-');
    let format = parts.next().filter(|_| qual.starts_with("ba/b-"))?;
    Some((format, parts.next().unwrap_or_default(), parts.next().unwrap_or_default()))
}

pub(crate) fn audio_ext(codec: &str) -> String {
    match codec {
        "vorbis" => ".ogg".into(),
        "alac" => ".m4a".into(),
        other => format!(".{other}"),
    }
}

pub(crate) fn postprocessors(qual: &str, ext: &str, thumbnail: bool) -> Vec<String> {
    let mut flags = vec!["--embed-metadata".to_owned(), "--embed-chapters".to_owned()];
    if let Some((_, codec, quality)) = audio(qual) {
        flags.extend([
            "--extract-audio".into(),
            format!("--audio-format={codec}"),
            format!("--audio-quality={quality}"),
        ]);
    }
    if thumbnail {
        flags.push("--convert-thumbnails=jpg".into());
    }
    if EMBEDS.contains(&ext) {
        flags.push("--embed-thumbnail".into());
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::{audio, postprocessors};

    #[test]
    fn an_audio_choice_converts_and_embeds() {
        assert_eq!(audio("ba/b-mp3-320"), Some(("ba/b", "mp3", "320")));
        assert_eq!(audio("ba/b"), None);
        let flags = postprocessors("ba/b-mp3-320", ".mp3", false);
        assert_eq!(
            flags,
            [
                "--embed-metadata",
                "--embed-chapters",
                "--extract-audio",
                "--audio-format=mp3",
                "--audio-quality=320",
                "--embed-thumbnail"
            ]
        );
        assert!(!postprocessors("bv*+ba/b", ".webm", true).contains(&"--embed-thumbnail".to_owned()));
    }
}
