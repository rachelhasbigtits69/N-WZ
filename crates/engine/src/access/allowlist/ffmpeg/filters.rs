//! Checks each filter of an ffmpeg filter graph. `check`: no filter that opens a file or a control channel, and only
//! listed ones for a `User`; `masked`: the graph with every quoted or escaped separator and bracket blanked, as ffmpeg
//! takes those as plain text; `strip_labels`: a filter without its link labels.

const DENIED_FILTERS: &[&str] = &[
    "movie",
    "amovie",
    "lut3d",
    "lut1d",
    "haldclut",
    "frei0r",
    "frei0r_src",
    "ladspa",
    "lv2",
    "sendcmd",
    "asendcmd",
    "zmq",
    "azmq",
    "ocr",
    "dnn_processing",
    "dnn_classify",
    "dnn_detect",
    "sr",
    "derain",
    "dejudder_file",
    "arnndn",
    "sofalizer",
    "headphone_file",
    "afir_file",
];

const ALLOWED_FILTERS: &[&str] = &[
    "scale",
    "crop",
    "pad",
    "fps",
    "format",
    "setsar",
    "setdar",
    "transpose",
    "hflip",
    "vflip",
    "rotate",
    "trim",
    "atrim",
    "setpts",
    "asetpts",
    "concat",
    "volume",
    "loudnorm",
    "aresample",
    "aformat",
    "atempo",
    "pan",
    "amix",
    "amerge",
    "channelsplit",
    "drawbox",
    "overlay",
    "split",
    "asplit",
    "null",
    "anull",
    "yadif",
    "bwdif",
    "hqdn3d",
    "unsharp",
    "eq",
    "hue",
    "colorspace",
    "zscale",
    "tonemap",
    "subtitles",
    "ass",
    "fade",
    "afade",
    "select",
    "aselect",
    "thumbnail",
    "tile",
    "palettegen",
    "paletteuse",
    "framerate",
    "ebur128",
    "silenceremove",
    "highpass",
    "lowpass",
    "equalizer",
    "acompressor",
    "dynaudnorm",
    "denoise",
    "nlmeans",
    "scale2ref",
    "settb",
    "asettb",
    "showinfo",
    "showwavespic",
    "colorchannelmixer",
    "vibrance",
    "negate",
    "boxblur",
    "gblur",
    "sharpen",
    "deband",
    "setparams",
    "apad",
    "aloop",
    "loop",
    "reverse",
    "areverse",
];

const FILE_OPTIONS: &[&str] = &["file=", "filename=", "fontsdir=", "plot="];

pub(super) fn check(graph: &str, user: bool) -> Result<(), String> {
    for filter in masked(graph).split([',', ';']) {
        let filter = strip_labels(filter.trim());
        let (name, options) = filter.split_once('=').unwrap_or((filter, ""));
        let name = name.replace(['\'', '\\'], "");
        let name = name.split('@').next().unwrap_or_default().trim();
        if name.is_empty() {
            continue;
        }
        let subtitles = matches!(name, "subtitles" | "ass");
        let pathless = subtitles || name == "paletteuse";
        let reads_other = pathless && (options.contains(['/', '\\']) || options.contains(".."));
        let plain: String = options.chars().filter(|c| !c.is_whitespace() && !matches!(c, '\'' | '\\')).collect();
        let reads_path =
            if subtitles { plain.contains("fontsdir=") } else { FILE_OPTIONS.iter().any(|key| plain.contains(key)) };
        if DENIED_FILTERS.contains(&name)
            || name.starts_with("dnn")
            || reads_other
            || reads_path
            || (user && !ALLOWED_FILTERS.contains(&name))
        {
            return Err(name.to_owned());
        }
    }
    Ok(())
}

fn masked(graph: &str) -> String {
    let (mut quoted, mut escaped) = (false, false);
    let blank = |c| {
        let text = quoted || escaped;
        match c {
            _ if escaped => escaped = false,
            '\'' => quoted = !quoted,
            '\\' if !quoted => escaped = true,
            _ => {}
        }
        if text && matches!(c, ',' | ';' | '[' | ']') { ' ' } else { c }
    };
    graph.chars().map(blank).collect()
}

fn strip_labels(mut filter: &str) -> &str {
    while let Some(rest) = filter.strip_prefix('[') {
        filter = rest.split_once(']').map_or("", |(_, after)| after).trim_start();
    }
    let end = filter.find('[').unwrap_or(filter.len());
    filter[..end].trim()
}
