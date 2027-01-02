//! Checks `-ff` commands: every role reads and writes only `mltb` names, with no file or network options; a `User` also
//! passes an allowlist. `presets`, `resolve`, `split`: preset lookup and splitting; `check`: one command; `boolean`:
//! valueless options, so a following output is still checked.

use rmlx_types::py_literal::{self, PyValue};
use rmlx_types::{OptionValue, Settings};

mod filters;

const BOOLS: &[&str] = &[
    "-y",
    "-n",
    "-ignore_unknown",
    "-copy_unknown",
    "-recast_media",
    "-accurate_seek",
    "-benchmark",
    "-benchmark_all",
    "-stdin",
    "-dump",
    "-hex",
    "-re",
    "-copyts",
    "-start_at_zero",
    "-shortest",
    "-bitexact",
    "-xerror",
    "-copyinkf",
    "-print_graphs",
    "-auto_conversion_filters",
    "-stats",
    "-debug_ts",
    "-find_stream_info",
    "-display_hflip",
    "-display_vflip",
    "-vn",
    "-force_fps",
    "-autorotate",
    "-autoscale",
    "-fix_sub_duration_heartbeat",
    "-an",
    "-sn",
    "-fix_sub_duration",
    "-dn",
    "-hide_banner",
];

const FLAGS: &[&str] = &[
    "-y",
    "-n",
    "-vn",
    "-an",
    "-sn",
    "-dn",
    "-shortest",
    "-copyts",
    "-del",
    "-nostdin",
    "-hide_banner",
    "-ignore_unknown",
    "-accurate_seek",
    "-noaccurate_seek",
];

const DENIED: &[&str] = &[
    "-filter_script",
    "-filter_complex_script",
    "-attach",
    "-dump_attachment",
    "-passlogfile",
    "-progress",
    "-vstats_file",
    "-vstats",
    "-report",
    "-sdp_file",
    "-stats_enc_pre",
    "-stats_enc_post",
    "-stats_mux_pre",
    "-fpre",
    "-vpre",
    "-apre",
    "-spre",
    "-protocol_whitelist",
    "-protocol_blacklist",
    "-cookies",
    "-headers",
    "-init_hw_device",
    "-filter_hw_device",
    "-hwaccel_device",
    "-dump",
    "-benchmark_all",
    "-print_graphs_file",
];

const DENIED_FORMATS: &[&str] = &["lavfi", "concat", "hls", "dash", "rtsp", "rtp", "sdp", "tee", "fifo", "segment"];

const FORMATS: &[&str] = &[
    "mp4",
    "matroska",
    "webm",
    "mov",
    "ipod",
    "avi",
    "mp3",
    "flac",
    "ogg",
    "opus",
    "wav",
    "adts",
    "ac3",
    "eac3",
    "srt",
    "ass",
    "webvtt",
    "image2",
    "gif",
    "null",
    "mpegts",
    "m4a",
    "mkv",
    "aac",
    "ffmetadata",
];

const ALLOWED: &[&str] = &[
    "-i",
    "-map",
    "-map_metadata",
    "-map_chapters",
    "-c",
    "-codec",
    "-vcodec",
    "-acodec",
    "-scodec",
    "-b",
    "-crf",
    "-cq",
    "-qp",
    "-preset",
    "-tune",
    "-profile",
    "-level",
    "-pix_fmt",
    "-vf",
    "-af",
    "-filter",
    "-filter_complex",
    "-lavfi",
    "-ss",
    "-t",
    "-to",
    "-sseof",
    "-metadata",
    "-disposition",
    "-r",
    "-s",
    "-aspect",
    "-ar",
    "-ac",
    "-q",
    "-qscale",
    "-maxrate",
    "-minrate",
    "-bufsize",
    "-g",
    "-bf",
    "-movflags",
    "-f",
    "-strict",
    "-x264-params",
    "-x265-params",
    "-svtav1-params",
    "-sample_fmt",
    "-channel_layout",
    "-frames",
    "-fps_mode",
    "-vsync",
    "-avoid_negative_ts",
    "-max_muxing_queue_size",
    "-tag",
    "-id3v2_version",
    "-vframes",
    "-aframes",
    "-threads",
    "-sws_flags",
    "-crop",
    "-itsoffset",
    "-start_number",
    "-loop",
    "-update",
    "-compression_level",
];

#[must_use]
pub fn presets(settings: &dyn Settings) -> Vec<(String, Vec<String>)> {
    let Some(OptionValue::Str(text)) = settings.get("FFMPEG_CMDS") else { return Vec::new() };
    let Ok(PyValue::Dict(pairs)) = py_literal::parse(&text) else { return Vec::new() };
    pairs
        .into_iter()
        .filter_map(|(key, value)| {
            let PyValue::List(items) = value else { return None };
            let commands = items.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect();
            Some((key.as_str()?.to_owned(), commands))
        })
        .collect()
}

#[must_use]
pub fn resolve(keys: &[String], presets: &[(String, Vec<String>)]) -> (Vec<String>, Vec<String>) {
    let (mut commands, mut unknown) = (Vec::new(), Vec::new());
    for key in keys {
        match presets.iter().find(|(name, _)| name == key) {
            Some((_, found)) => commands.extend(found.iter().cloned()),
            None => unknown.push(key.clone()),
        }
    }
    (commands, unknown)
}

pub fn split(commands: &[String]) -> Result<Vec<Vec<String>>, String> {
    commands
        .iter()
        .map(|c| {
            let parts = shlex::split(c).ok_or_else(|| c.clone())?;
            Ok(parts.into_iter().map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect())
        })
        .collect()
}

pub fn check(args: &[String], user: bool) -> Result<(), String> {
    if !args.iter().any(|a| a == "-i") {
        return Err("-i".into());
    }
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') || arg == "-" {
            if !output(arg) {
                return Err(arg.clone());
            }
            continue;
        }
        let name = arg.split(':').next().unwrap_or(arg);
        if arg.starts_with("-/")
            || DENIED.contains(&name)
            || (user && !ALLOWED.contains(&name) && !FLAGS.contains(&name))
        {
            return Err(arg.clone());
        }
        if FLAGS.contains(&name) || boolean(name) {
            continue;
        }
        let Some(value) = args.next() else { return Err(arg.clone()) };
        match name {
            "-i" if !input(value) => return Err(value.clone()),
            "-f" if DENIED_FORMATS.contains(&value.as_str()) || (user && !FORMATS.contains(&value.as_str())) => {
                return Err(format!("-f {value}"));
            }
            "-vf" | "-af" | "-filter" | "-filter_complex" | "-lavfi" => filters::check(value, user)?,
            _ if name.ends_with("-params") && (value.contains(['/', '\\', '\'', '"']) || value.contains("..")) => {
                return Err(format!("{name} {value}"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn boolean(name: &str) -> bool {
    BOOLS.contains(&name) || name.strip_prefix("-no").is_some_and(|bare| BOOLS.iter().any(|b| b[1..] == *bare))
}

fn input(value: &str) -> bool {
    value == "mltb"
        || value
            .strip_prefix("mltb.")
            .is_some_and(|ext| !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn output(value: &str) -> bool {
    value.starts_with("mltb") && !value.contains(['/', '\\', ':']) && !value.contains("..")
}

#[cfg(test)]
mod tests;
