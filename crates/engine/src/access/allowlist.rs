//! Guards tool options from tasks and settings: never a program to run, a file outside the task folder or a tool's
//! control channel. `check`: at submit; `setting`: a user's own tool options; `pattern`, `bad_filter`: a saved rename
//! rule or clone filter must be readable; `sane`: a saved split size or picture count must not flood the bot, whoever
//! saves it; `ffmpeg`: resolves and checks `-ff` commands; `ytdlp_dict`: yt-dlp option dicts.

use rmlx_types::options::ytdlp;
use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{Ffmpeg, MAX_SHOTS, MIN_SPLIT, OptionValue, Role, Settings, TaskSpec, thumbnail_layout};

use crate::access::gates::Refusal;
use crate::runtime::steps::swap;

pub mod ffmpeg;
pub mod rclone;

#[cfg(test)]
mod tests;

pub(crate) fn refused(option: &str) -> Refusal {
    Refusal::new("gate.option_refused", &[("option", option.to_owned())])
}

fn split(size: u64) -> Result<(), Refusal> {
    if (1..MIN_SPLIT).contains(&size) {
        return Err(Refusal::new("gate.split_too_small", &[("least", (MIN_SPLIT >> 20).to_string())]));
    }
    Ok(())
}

fn layout(text: &str) -> Result<(), Refusal> {
    if text.trim().is_empty() || thumbnail_layout(text).is_some() {
        return Ok(());
    }
    Err(Refusal::new("gate.bad_layout", &[("most", MAX_SHOTS.to_string())]))
}

pub fn sane(key: &str, value: &OptionValue) -> Result<(), Refusal> {
    match (key, value) {
        ("LEECH_SPLIT_SIZE", OptionValue::Int(size)) => split(u64::try_from(*size).unwrap_or_default()),
        ("THUMBNAIL_LAYOUT", OptionValue::Str(text)) => layout(text),
        _ => Ok(()),
    }
}

pub fn check(spec: &TaskSpec, role: Role) -> Result<(), Refusal> {
    split(spec.opts.split_size.unwrap_or_default())?;
    layout(spec.opts.thumbnail_layout.as_deref().unwrap_or_default())?;
    if spec.opts.screenshots.and_then(|s| s.count).is_some_and(|count| count > MAX_SHOTS) {
        return Err(Refusal::new("gate.too_many_shots", &[("most", MAX_SHOTS.to_string())]));
    }
    if let Some(options) = &spec.opts.ytdlp_options {
        ytdlp_dict(options, role).map_err(|key| refused(&key))?;
    }
    if role >= Role::Sudo {
        return Ok(());
    }
    if let Some(flags) = &spec.opts.rclone_flags {
        rclone::check(flags).map_err(|flag| refused(&flag))?;
    }
    Ok(())
}

pub fn setting(key: &str, value: &OptionValue, role: Role) -> Result<(), Refusal> {
    let OptionValue::Str(text) = value else { return Ok(()) };
    match key {
        "YT_DLP_OPTIONS" => ytdlp_dict(text, role),
        "RCLONE_FLAGS" if role < Role::Sudo => rclone::check(text),
        _ => Ok(()),
    }
    .map_err(|option| refused(&option))
}

pub fn pattern(key: &str, value: &OptionValue) -> Result<(), Refusal> {
    let OptionValue::Str(text) = value else { return Ok(()) };
    let bad = match key {
        "NAME_SWAP" | "MIRROR_NAME_SWAP" => swap::bad_rule(text).map(|rule| ("gate.bad_rule", rule.to_owned())),
        "CLONE_FILTERS" => bad_filter(text).map(|filter| ("gate.bad_filter", filter)),
        _ => None,
    };
    bad.map_or(Ok(()), |(key, pattern)| Err(Refusal::new(key, &[("pattern", pattern)])))
}

fn bad_filter(text: &str) -> Option<String> {
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(text) else { return None };
    pairs.into_iter().find_map(|(_, value)| {
        let PyValue::Str(pattern) = value else { return None };
        let bare = pattern.trim();
        let bare = bare.strip_prefix('[').and_then(|p| p.strip_suffix(']')).unwrap_or(bare);
        fancy_regex::Regex::new(bare.trim()).is_err().then_some(pattern)
    })
}

pub fn ffmpeg(spec: &mut TaskSpec, role: Role, user: &dyn Settings, bot: &dyn Settings) -> Result<(), Refusal> {
    let user_role = role < Role::Sudo;
    let written = |commands: Result<Vec<Vec<String>>, String>| {
        let allowed = matches!(bot.get("ALLOW_USER_FFMPEG"), Some(OptionValue::Bool(true)));
        if user_role && !allowed { Err(refused("-ff")) } else { Ok((commands.map_err(|_| refused("-ff"))?, user_role)) }
    };
    let (commands, as_user) = match spec.opts.ffmpeg.take() {
        None => return Ok(()),
        Some(Ffmpeg::Resolved(args)) => written(Ok(args))?,
        Some(Ffmpeg::Commands(commands)) => written(ffmpeg::split(&commands))?,
        Some(Ffmpeg::Presets(keys)) => {
            let bots = user.get("FFMPEG_CMDS") == bot.get("FFMPEG_CMDS");
            let (commands, _unknown) = ffmpeg::resolve(&keys, &ffmpeg::presets(user));
            (ffmpeg::split(&commands).map_err(|_| refused("-ff"))?, user_role && !bots)
        }
    };
    for args in &commands {
        ffmpeg::check(args, as_user).map_err(|option| refused(&option))?;
    }
    spec.opts.ffmpeg = (!commands.is_empty()).then_some(Ffmpeg::Resolved(commands));
    Ok(())
}

fn ytdlp_dict(text: &str, role: Role) -> Result<(), String> {
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(text) else { return Err("-opt".into()) };
    for (key, value) in &pairs {
        let key = key.as_str().ok_or("-opt")?;
        ytdlp::flags::flags(key, value)?;
        if role < Role::Sudo {
            ytdlp::check(key, value.as_str())?;
        }
    }
    Ok(())
}
