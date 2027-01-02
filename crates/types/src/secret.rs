//! `Secret`: a string whose `Debug` and `Display` print `***`, wiped on drop; `expose`: the only way out, keep uses
//! few; `masked`: last four characters at most. Serde writes the clear value.

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn masked(&self) -> String {
        let count = self.0.chars().count();
        if count < 12 {
            return "***".into();
        }
        let tail: String = self.0.chars().skip(count - 4).collect();
        format!("***{tail}")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[cfg(test)]
mod tests {
    use super::Secret;

    const VALUE: &str = "123456:ABC-DEF1234ghIkl";

    #[test]
    fn debug_and_display_hide_the_value() {
        let secret = Secret::new(VALUE);
        assert_eq!(format!("{secret:?} {secret}"), "*** ***");
    }

    #[test]
    fn a_secret_inside_a_struct_stays_hidden() {
        #[derive(Debug)]
        #[expect(dead_code, reason = "only the Debug output is checked")]
        struct Config {
            token: Secret,
        }
        let printed = format!("{:?}", Config { token: Secret::new(VALUE) });
        assert!(!printed.contains(VALUE) && printed.contains("***"), "{printed}");
    }

    #[test]
    fn serde_round_trips_the_clear_value() {
        let json = serde_json::to_string(&Secret::new(VALUE)).expect("serializes");
        assert_eq!(json, format!("\"{VALUE}\""));
        let back: Secret = serde_json::from_str(&json).expect("deserializes");
        assert_eq!(back.expose(), VALUE);
    }

    #[test]
    fn masked_shows_at_most_the_last_four() {
        assert_eq!(Secret::new(VALUE).masked(), "***hIkl");
        assert_eq!(Secret::new("short").masked(), "***");
        assert_eq!(Secret::new("").masked(), "***");
    }
}
