//! The import report. `Report`: counts, converted values, keys kept in `legacy` or dropped, and notes, printed by
//! `Display`. Secrets are masked and `legacy` values never shown.

use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Default)]
pub struct Report {
    found: String,
    counts: BTreeMap<&'static str, usize>,
    converted: Vec<String>,
    kept: BTreeMap<(String, String), usize>,
    whole: BTreeMap<&'static str, (usize, &'static str)>,
    dropped: BTreeMap<String, String>,
    notes: Vec<String>,
}

impl Report {
    pub(crate) fn new(found: String) -> Self {
        Self { found, ..Self::default() }
    }

    pub(crate) fn count(&mut self, what: &'static str) {
        *self.counts.entry(what).or_default() += 1;
    }

    #[must_use]
    pub fn counted(&self, what: &str) -> usize {
        self.counts.get(what).copied().unwrap_or_default()
    }

    pub(crate) fn converted(&mut self, line: String) {
        self.converted.push(line);
    }

    pub(crate) fn kept<'a>(&mut self, source: &str, keys: impl IntoIterator<Item = &'a str>) {
        for key in keys {
            *self.kept.entry((source.to_owned(), key.to_owned())).or_default() += 1;
        }
    }

    pub(crate) fn kept_whole(&mut self, source: &'static str, phase: &'static str) {
        self.whole.entry(source).or_insert((0, phase)).0 += 1;
    }

    pub(crate) fn dropped(&mut self, key: &str, reason: &str) {
        self.dropped.insert(key.to_owned(), reason.to_owned());
    }

    pub(crate) fn note(&mut self, line: String) {
        self.notes.push(line);
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "WZML-X import: {}", self.found)?;
        writeln!(f, "\nImported:")?;
        for (what, n) in &self.counts {
            writeln!(f, "  {what}: {n}")?;
        }
        let sections = [("Converted", &self.converted), ("Notes", &self.notes)];
        for (title, lines) in sections.into_iter().filter(|(_, lines)| !lines.is_empty()) {
            writeln!(f, "\n{title}:")?;
            for line in lines {
                writeln!(f, "  {line}")?;
            }
        }
        if !self.kept.is_empty() {
            writeln!(f, "\nKept in `legacy` until RMLX maps them:")?;
            for ((source, key), n) in &self.kept {
                writeln!(f, "  {source}: {key} ({n}): not known to RMLX yet")?;
            }
        }
        if !self.dropped.is_empty() {
            writeln!(f, "\nNot imported:")?;
            for (key, why) in &self.dropped {
                writeln!(f, "  {key}: {why}")?;
            }
        }
        Ok(())
    }
}
