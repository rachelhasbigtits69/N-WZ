//! Which yt-dlp options apply and how they reach the program: as a config file on stdin, so passwords and headers
//! never show on the command line, with the provider's command-line flags winning. `chosen`: first non-empty of
//! `-opt`, user, bot; `read`, `config`, `text`: parse and render.

mod merge;
mod postprocess;

use rmlx_types::options::ytdlp::flags;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{DownloadJob, OptionValue, Settings, TaskError};

pub(crate) use merge::{base, merge};
pub(crate) use postprocess::{audio, audio_ext, postprocessors};

pub(crate) type Dict = Vec<(String, PyValue)>;

pub(crate) fn chosen(job: &DownloadJob, settings: &dyn Settings, bot: &dyn Settings) -> Result<Dict, TaskError> {
    let setting = |s: &dyn Settings| match s.get("YT_DLP_OPTIONS") {
        Some(OptionValue::Str(text)) => Some(text),
        _ => None,
    };
    for text in [job.opts.ytdlp_options.clone(), setting(settings), setting(bot)].into_iter().flatten() {
        let dict = read(&text)?;
        if !dict.is_empty() {
            return Ok(dict);
        }
    }
    Ok(Dict::new())
}

fn read(text: &str) -> Result<Dict, TaskError> {
    let refused = |option: &str| {
        TaskError::with_args("gate.option_refused", &[("option", option)], "a yt-dlp option without a flag")
    };
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(text) else { return Err(refused("-opt")) };
    pairs
        .into_iter()
        .map(|(key, value)| {
            let key = key.as_str().ok_or_else(|| refused("-opt"))?.to_owned();
            flags::flags(&key, &value).map_err(|option| refused(&option))?;
            Ok((key, value))
        })
        .collect()
}

pub(crate) fn config(dict: &[(String, PyValue)]) -> String {
    dict.iter()
        .flat_map(|(key, value)| flags::flags(key, value).unwrap_or_default())
        .map(|arg| format!("'{}'\n", arg.replace('\'', r#"'"'"'"#)))
        .collect()
}

pub(crate) fn text<'a>(dict: &'a [(String, PyValue)], key: &str) -> Option<&'a str> {
    dict.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use rmlx_types::py_literal::PyValue;
    use rmlx_types::{DownloadJob, OptionValue, Settings, Source};

    use super::{chosen, config};

    struct Set(HashMap<&'static str, OptionValue>);

    impl Settings for Set {
        fn get(&self, key: &str) -> Option<OptionValue> {
            self.0.get(key).cloned()
        }
    }

    fn options(text: &str) -> Set {
        Set(HashMap::from([("YT_DLP_OPTIONS", OptionValue::Str(text.into()))]))
    }

    #[test]
    fn the_first_non_empty_dict_is_taken_whole() {
        let mut job = DownloadJob::owner(Source::Url(rmlx_types::Secret::new("https://a.test")));
        let (bot, user) = (options("{'retries': 3}"), options("{'playlist_items': '1'}"));
        assert_eq!(chosen(&job, &user, &bot).unwrap()[0].0, "playlist_items", "the bot's is ignored");
        assert_eq!(chosen(&job, &options("{}"), &bot).unwrap()[0].0, "retries", "an empty dict falls through");
        job.opts.ytdlp_options = Some("{'exec': 'id'}".into());
        assert!(chosen(&job, &user, &bot).is_err(), "a key with no flag is refused for the owner too");
        let quoted = config(&[("password".into(), PyValue::Str("it's".into()))]);
        assert_eq!(quoted, "'--password=it'\"'\"'s'\n");
    }
}
