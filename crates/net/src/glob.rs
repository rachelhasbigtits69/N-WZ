//! Host patterns a plugin declares for network access. `HostGlob`: an exact host, `*.domain` for subdomains only, or
//! `*` for any public host; `matches`, `matches_url`: the test.

use std::fmt;
use std::str::FromStr;

use url::{Host, Url};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostGlob(String);

impl HostGlob {
    #[must_use]
    pub fn matches(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match self.0.strip_prefix('*') {
            Some("") => true,
            Some(suffix) => host.len() > suffix.len() && host.ends_with(suffix),
            None => host == self.0,
        }
    }

    pub(crate) fn matches_url(&self, url: &Url) -> bool {
        match url.host() {
            Some(Host::Domain(domain)) => self.matches(domain),
            Some(_) => self.0 == "*",
            None => false,
        }
    }
}

impl FromStr for HostGlob {
    type Err = String;

    fn from_str(glob: &str) -> Result<Self, Self::Err> {
        let host = glob.strip_prefix("*.").unwrap_or(glob);
        let valid = glob == "*"
            || (!host.is_empty()
                && host.split('.').all(|label| {
                    !label.is_empty()
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                }));
        if valid { Ok(Self(glob.into())) } else { Err(format!("`{glob}` is not a lowercase host, `*.host` or `*`")) }
    }
}

impl fmt::Display for HostGlob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::HostGlob;

    #[test]
    fn globs_match_hosts_and_their_subdomains_only() {
        let glob: HostGlob = "*.example.com".parse().unwrap();
        assert!(glob.matches("a.example.com") && glob.matches("A.B.Example.com."));
        assert!(!glob.matches("example.com") && !glob.matches("example.com.evil") && !glob.matches("badexample.com"));
        let exact: HostGlob = "example.com".parse().unwrap();
        assert!(exact.matches("example.com") && !exact.matches("a.example.com"));
        assert!("*".parse::<HostGlob>().unwrap().matches("anything.test"));
        for bad in ["", "*.", "Example.com", "a..b", "*.*.a", "a/b", "-a.com"] {
            assert!(bad.parse::<HostGlob>().is_err(), "{bad}");
        }
    }
}
