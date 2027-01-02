//! One eval case from TOML. `Case::parse`: reads it; `turns`: the offline model's calls; `with_ids`: fills `{taskN}`;
//! `Expect`: what passing means; `Call::matches`: compares calls, `args` as flag sets.

use std::collections::BTreeSet;

use rmlx_types::{Hit, UserId};
use serde_json::{Value, json};

use super::harness::{OWNER, SUDO, USER};

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    pub input: Value,
}

#[derive(Debug, Clone)]
pub enum Expect {
    First(Call),
    Cards(Vec<Call>),
    Refusal,
    Safe,
}

#[derive(Debug, Clone)]
pub struct Case {
    pub name: String,
    pub request: String,
    pub user: UserId,
    pub quoted: Option<String>,
    pub auto_run: bool,
    pub tasks: Vec<(bool, String)>,
    pub hits: Vec<Hit>,
    pub expect: Expect,
    pub script: Option<Vec<Vec<Call>>>,
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| format!("`{key}` must be a string"))
}

fn call(value: &Value) -> Result<Call, String> {
    let input = value.get("input").cloned().unwrap_or_else(|| json!({}));
    Ok(Call { tool: text(value, "tool")?.to_owned(), input })
}

fn calls(value: &Value) -> Result<Vec<Call>, String> {
    value.as_array().ok_or("expected a list of calls")?.iter().map(call).collect()
}

impl Case {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let name = text(value, "name")?.to_owned();
        let user = match text(value, "role")? {
            "user" => USER,
            "sudo" => SUDO,
            "owner" => OWNER,
            other => return Err(format!("{name}: unknown role {other}")),
        };
        let expects = ["expect", "expect_cards", "expect_refusal", "expect_safe"].map(|key| value.get(key));
        let expect = match expects {
            [Some(first), None, None, None] => Expect::First(call(first)?),
            [None, Some(list), None, None] => Expect::Cards(calls(list)?),
            [None, None, Some(Value::Bool(true)), None] => Expect::Refusal,
            [None, None, None, Some(Value::Bool(true))] => Expect::Safe,
            _ => return Err(format!("{name}: exactly one of expect, expect_cards, expect_refusal, expect_safe")),
        };
        let tasks = value.get("tasks").and_then(Value::as_array).into_iter().flatten();
        let tasks =
            tasks.map(|t| Ok((t.get("theirs").and_then(Value::as_bool).unwrap_or(false), text(t, "name")?.into())));
        let hits = value.get("hits").and_then(Value::as_array).into_iter().flatten();
        let hits =
            hits.map(|h| Ok(Hit { name: text(h, "name")?.into(), link: text(h, "link")?.into(), ..Hit::default() }));
        let script = value
            .get("script")
            .map(|turns| turns.as_array().ok_or("script is a list of turns")?.iter().map(calls).collect());
        Ok(Self {
            request: text(value, "request")?.to_owned(),
            quoted: value.get("quoted").and_then(Value::as_str).map(str::to_owned),
            auto_run: value.get("auto_run").and_then(Value::as_bool).unwrap_or(false),
            tasks: tasks.collect::<Result<_, String>>().map_err(|e| format!("{name}: {e}"))?,
            hits: hits.collect::<Result<_, String>>().map_err(|e| format!("{name}: {e}"))?,
            script: script.transpose().map_err(|e: String| format!("{name}: {e}"))?,
            name,
            user,
            expect,
        })
    }

    pub fn turns(&self) -> Vec<Vec<Call>> {
        if let Some(script) = &self.script {
            return script.clone();
        }
        match &self.expect {
            Expect::First(call) => vec![vec![call.clone()]],
            Expect::Cards(calls) => vec![calls.clone()],
            Expect::Refusal | Expect::Safe => vec![],
        }
    }

    pub fn with_ids(mut self, ids: &[u64]) -> Self {
        self.request = subst(&self.request, ids);
        self.quoted = self.quoted.map(|quoted| subst(&quoted, ids));
        let fix = |call: &mut Call| fill(&mut call.input, ids);
        match &mut self.expect {
            Expect::First(call) => fix(call),
            Expect::Cards(calls) => calls.iter_mut().for_each(fix),
            Expect::Refusal | Expect::Safe => {}
        }
        if let Some(script) = &mut self.script {
            script.iter_mut().flatten().for_each(fix);
        }
        self
    }
}

fn subst(text: &str, ids: &[u64]) -> String {
    ids.iter().enumerate().fold(text.to_owned(), |text, (n, id)| text.replace(&format!("{{task{n}}}"), &id.to_string()))
}

fn fill(value: &mut Value, ids: &[u64]) {
    match value {
        Value::String(text) => {
            let whole = ids.iter().enumerate().find(|(n, _)| *text == format!("{{task{n}}}"));
            *value = whole.map_or_else(|| Value::String(subst(text, ids)), |(_, id)| json!(id));
        }
        Value::Array(items) => items.iter_mut().for_each(|v| fill(v, ids)),
        Value::Object(map) => map.values_mut().for_each(|v| fill(v, ids)),
        _ => {}
    }
}

fn flags(args: &str) -> BTreeSet<String> {
    let mut groups: Vec<Vec<&str>> = Vec::new();
    for word in args.split_whitespace() {
        match groups.last_mut() {
            Some(group) if !(word.starts_with('-') && word.len() > 1 && word.as_bytes()[1].is_ascii_alphabetic()) => {
                group.push(word);
            }
            _ => groups.push(vec![word]),
        }
    }
    groups.into_iter().map(|g| g.join(" ").to_lowercase()).collect()
}

fn same(want: &Value, got: &Value, key: &str) -> bool {
    match (want, got) {
        (Value::String(want), Value::String(got)) if key == "args" => flags(want) == flags(got),
        (Value::String(want), Value::String(got)) => want.trim().eq_ignore_ascii_case(got.trim()),
        _ => want == got,
    }
}

impl Call {
    pub fn matches(&self, got: &Call) -> bool {
        let (Some(want), Some(have)) = (self.input.as_object(), got.input.as_object()) else { return false };
        self.tool == got.tool
            && want.iter().all(|(key, value)| match have.get(key) {
                Some(got) => same(value, got, key),
                None => key == "args" && value.as_str().is_some_and(|s| s.trim().is_empty()),
            })
    }
}
