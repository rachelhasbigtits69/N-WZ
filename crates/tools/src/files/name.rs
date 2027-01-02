//! Making outside names safe. `name`: one safe path component without separators, `..`, control characters or leading
//! dots; `folder`: stem usable as a folder name; `device`: detects Windows device names.

const MAX: usize = 255;

#[must_use]
pub fn name(raw: &str) -> String {
    let kept = |c: &char| {
        let reserved = cfg!(windows) && matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*');
        !c.is_control() && !matches!(c, '/' | '\\') && !reserved
    };
    let mut out: String = raw.chars().filter(kept).collect();
    while out.contains("..") {
        out = out.replace("..", ".");
    }
    let out = out.trim_start_matches('.');
    let out = if cfg!(windows) && device(out) { format!("_{out}") } else { out.to_owned() };
    let mut end = out.len().min(MAX);
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    folder(&out[..end]).to_owned()
}

#[must_use]
pub fn folder(stem: &str) -> &str {
    match if cfg!(windows) { stem.trim_end_matches([' ', '.']) } else { stem } {
        "" => "_",
        kept => kept,
    }
}

fn device(name: &str) -> bool {
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem).trim_end_matches(' ').to_ascii_uppercase();
    let numbered = |prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT")
}
