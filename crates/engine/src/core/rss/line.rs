//! Parses `/rss` subscription and edit lines. `subscriptions`, `edits`: one result per line; `groups`: size-limited
//! `-inf` and `-exf` filters; `filter`: `none` clears a list.

use crate::args::{self, Kind, Value};

pub const FLAGS: &[(&str, Kind)] =
    &[("-c", Kind::Valued), ("-inf", Kind::Valued), ("-exf", Kind::Valued), ("-stv", Kind::Valued)];

pub const MAX_GROUPS: usize = 32;
pub const MAX_TERMS: usize = 64;
pub const MAX_TERM: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooBig;

pub fn groups(text: &str) -> Result<Vec<Vec<String>>, TooBig> {
    let groups: Vec<Vec<String>> = text.split('|').map(|g| g.split(" or ").map(str::to_owned).collect()).collect();
    if groups.len() > MAX_GROUPS
        || groups.iter().map(Vec::len).sum::<usize>() > MAX_TERMS
        || groups.iter().flatten().any(|term| term.len() > MAX_TERM)
    {
        return Err(TooBig);
    }
    Ok(groups)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    pub title: String,
    pub link: String,
    pub command: Option<String>,
    pub include: Vec<Vec<String>>,
    pub exclude: Vec<Vec<String>>,
    pub sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineError {
    Format(String),
    Title(usize),
    TooBig,
}

pub fn subscriptions(text: &str) -> Vec<Result<Subscription, LineError>> {
    text.split('\n').enumerate().map(|(index, line)| subscription(index + 1, line)).collect()
}

fn subscription(index: usize, line: &str) -> Result<Subscription, LineError> {
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.len() < 2 {
        return Err(LineError::Format(line.into()));
    }
    if words[1].starts_with("-inf") || words[1].starts_with("-exf") || words[1].starts_with("-c") {
        return Err(LineError::Title(index));
    }
    let mut sub = Subscription {
        title: words[0].into(),
        link: words[1].into(),
        command: None,
        include: Vec::new(),
        exclude: Vec::new(),
        sensitive: false,
    };
    if words.len() > 2 {
        let args = args::parse_with(&words[2..].join(" "), FLAGS);
        if let Some(text) = value(&args, "-c") {
            sub.command = (!text.is_empty()).then(|| text.to_owned());
        }
        if let Some(text) = value(&args, "-inf") {
            sub.include = groups(text).map_err(|_| LineError::TooBig)?;
        }
        if let Some(text) = value(&args, "-exf") {
            sub.exclude = groups(text).map_err(|_| LineError::TooBig)?;
        }
        if let Some(text) = value(&args, "-stv") {
            sub.sensitive = text.to_lowercase() == "true";
        }
    }
    Ok(sub)
}

fn value<'a>(args: &'a args::Args, name: &str) -> Option<&'a str> {
    match args.flags.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Edit {
    pub title: String,
    pub command: Option<Option<String>>,
    pub include: Option<Vec<Vec<String>>>,
    pub exclude: Option<Vec<Vec<String>>>,
    pub sensitive: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    Format(String),
    TooBig,
}

pub fn edits(text: &str) -> Vec<Result<Edit, EditError>> {
    text.split('\n').map(edit).collect()
}

fn edit(line: &str) -> Result<Edit, EditError> {
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.len() < 2 {
        return Err(EditError::Format(line.into()));
    }
    let mut edit = Edit { title: words[0].into(), ..Edit::default() };
    let args = args::parse_with(&words[1..].join(" "), FLAGS);
    if let Some(text) = value(&args, "-c") {
        edit.command = Some(if text.to_lowercase() == "none" { None } else { Some(text.to_owned()) });
    }
    if let Some(text) = value(&args, "-inf") {
        edit.include = Some(filter(text).map_err(|_| EditError::TooBig)?);
    }
    if let Some(text) = value(&args, "-exf") {
        edit.exclude = Some(filter(text).map_err(|_| EditError::TooBig)?);
    }
    if let Some(text) = value(&args, "-stv") {
        edit.sensitive = Some(text.to_lowercase() == "true");
    }
    Ok(edit)
}

fn filter(text: &str) -> Result<Vec<Vec<String>>, TooBig> {
    if text.to_lowercase() == "none" {
        return Ok(Vec::new());
    }
    groups(text)
}

#[cfg(test)]
mod tests;
