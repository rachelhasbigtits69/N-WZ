//! Which files a `-ff` command runs on, from its first input. `Select::of`: `mltb.video`, `mltb.audio`, `mltb.<ext>`
//! or `mltb`, none without `-i`; `takes`: whether a file matches.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Select {
    Video,
    Audio,
    All,
    Ext(String),
}

impl Select {
    pub(super) fn of(argv: &[String]) -> Option<Self> {
        let input = argv.iter().position(|a| a == "-i").and_then(|i| argv.get(i + 1))?.trim();
        Some(if input.ends_with(".video") {
            Self::Video
        } else if input.ends_with(".audio") {
            Self::Audio
        } else if !input.contains('.') {
            Self::All
        } else {
            Self::Ext(super::super::split_name(std::path::Path::new(input)).1.to_lowercase())
        })
    }

    pub(super) fn takes(&self, video: bool, audio: bool, name: &str) -> bool {
        match self {
            Self::Audio => !video,
            Self::Video => video || !audio,
            Self::All => true,
            Self::Ext(ext) => name.trim().to_lowercase().ends_with(ext.as_str()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Select;

    fn of(command: &str) -> Option<Select> {
        Select::of(&command.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_first_input_chooses_the_files() {
        let video = of("-i mltb.video -c copy mltb.mkv").unwrap();
        assert!(video.takes(true, true, "a.mkv") && !video.takes(false, true, "a.mp3"));
        let audio = of("-i mltb.audio -c copy mltb.m4a").unwrap();
        assert!(audio.takes(false, true, "a.mp3") && !audio.takes(true, true, "a.mkv"));
        let srt = of("-i mltb.SRT out").unwrap();
        assert_eq!(srt, Select::Ext(".srt".into()));
        assert!(srt.takes(false, true, "x/A.Srt") && !srt.takes(true, true, "a.mkv"));
        assert_eq!(of("-i mltb -c copy mltb.mkv"), Some(Select::All));
        assert_eq!(of("-c copy mltb.mkv"), None);
    }
}
