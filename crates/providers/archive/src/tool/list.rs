//! Checks a `7z l -slt` listing before extraction. `check`: refuses links, escaping paths and totals over the limit;
//! `blocks`, `link_attributes`, `listing`: parsing.

use rmlx_types::TaskError;

use crate::{over_limit, read, unsafe_entry};

pub(super) fn check(listing: &[String], limit: Option<u64>) -> Result<u64, TaskError> {
    let mut total = 0u64;
    for block in blocks(listing) {
        let field = |key: &str| block.iter().find_map(|line| line.strip_prefix(key)?.strip_prefix(" = "));
        let path = field("Path").unwrap_or_default();
        read::safe(path)?;
        let linked = ["Symbolic Link", "Hard Link"].iter().any(|key| field(key).is_some_and(|v| !v.trim().is_empty()));
        if linked
            || field("Mode").is_some_and(|m| m.starts_with('l'))
            || field("Attributes").is_some_and(link_attributes)
        {
            return Err(unsafe_entry(format!("{path} is a link")));
        }
        total = total.saturating_add(field("Size").and_then(|s| s.trim().parse().ok()).unwrap_or(0));
    }
    match limit {
        Some(limit) if total > limit => Err(over_limit(limit)),
        _ => Ok(total),
    }
}

fn blocks(listing: &[String]) -> Vec<&[String]> {
    let starts: Vec<usize> = (0..listing.len()).filter(|&i| listing[i].starts_with("Path = ")).collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, &start)| &listing[start..starts.get(n + 1).copied().unwrap_or(listing.len())])
        .collect()
}

fn link_attributes(value: &str) -> bool {
    value.split_whitespace().any(|token| {
        let unix = token.len() == 10 && token.chars().all(|c| "-dlcbpsrwxStT".contains(c));
        if unix { token.starts_with('l') } else { token.contains('L') }
    })
}

#[cfg(test)]
mod tests {
    use super::check;

    fn listing(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn recorded_listings_are_checked() {
        let fine = "Path = s\nFolder = +\nSize = 0\nMode = drwxr-xr-x\nSymbolic Link = \n\nPath = s\\f\nSize = 2\nAttributes = A_ -rw-r--r--\n\nPath = a.txt\nSize = 6\nAttributes = AI";
        assert_eq!(check(&listing(fine), None).unwrap(), 8);
        assert_eq!(check(&listing(fine), Some(5)).unwrap_err().to_string(), "archive.limit: more than 5 bytes");
        for bad in [
            "Path = s/l\nSize = 0\nMode = lrwxrwxrwx\nSymbolic Link = /etc/passwd",
            "Path = s/h\nSize = 0\nHard Link = s/f",
            "Path = l\nSize = 0\nAttributes = A_ lrwxrwxrwx",
            "Path = j\nSize = 0\nAttributes = DL",
            "Path = ../x\nSize = 1",
        ] {
            let refused = check(&listing(bad), None).unwrap_err().to_string();
            assert!(refused.starts_with("archive.unsafe"), "{bad}: {refused}");
        }
    }
}
