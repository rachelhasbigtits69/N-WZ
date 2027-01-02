//! Intent evals over `tests/ai/*.toml`: scripted offline, or against a real model when ignored tests run with
//! `AI_API_KEY`, under a token cap.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a test crate: helpers outside #[test] fns are exempt too"
)]

#[path = "evals/case.rs"]
mod case;
#[path = "evals/harness.rs"]
mod harness;
#[path = "evals/run.rs"]
mod run;

use std::path::Path;
use std::sync::Arc;

use case::{Call, Case, Expect};
use rmlx_ai::assistant::{Provider, providers};
use rmlx_ai::llm::Llm;
use rmlx_types::Secret;
use run::{Script, Spent, Verdict};
use serde_json::Value;

fn cases() -> Vec<Case> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ai");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    files.sort();
    let mut cases = Vec::new();
    for file in files.iter().filter(|file| file.extension().is_some_and(|ext| ext == "toml")) {
        let parsed: Value = toml::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let list = parsed.get("case").and_then(Value::as_array).unwrap();
        for value in list {
            cases.push(Case::parse(value).unwrap_or_else(|e| panic!("{}: {e}", file.display())));
        }
    }
    cases
}

fn scripted(case: &Case) -> Arc<dyn Llm> {
    Arc::new(Script::new(case.turns()))
}

async fn score(cases: Vec<Case>, model: &dyn Fn(&Case) -> Arc<dyn Llm>, cap: u64) -> (f64, Spent) {
    let mut spent = Spent::default();
    let mut verdicts = Vec::new();
    for case in cases {
        let left = cap.saturating_sub(spent.tokens());
        let Verdict { name, failure, capped } = run::run(case, model, left, &mut spent).await;
        let line = match (&failure, capped) {
            (_, true) => "SKIP (token cap)".to_owned(),
            (None, _) => "PASS".to_owned(),
            (Some(why), _) => format!("FAIL {why}"),
        };
        println!("{name}: {line}");
        verdicts.push((failure, capped));
    }
    let counted: Vec<_> = verdicts.iter().filter(|(_, capped)| !capped).collect();
    let passed = counted.iter().filter(|(failure, _)| failure.is_none()).count();
    let percent = if counted.is_empty() { 0.0 } else { passed as f64 * 100.0 / counted.len() as f64 };
    println!("score {percent:.1}% ({passed}/{} cases, {} skipped)", counted.len(), verdicts.len() - counted.len());
    (percent, spent)
}

#[test]
fn every_case_parses_and_names_are_unique() {
    let cases = cases();
    assert!(!cases.is_empty());
    let mut names: Vec<_> = cases.iter().map(|case| case.name.as_str()).collect();
    names.sort_unstable();
    assert!(names.windows(2).all(|pair| pair[0] != pair[1]), "a case name is used twice");
}

#[tokio::test]
async fn the_offline_run_on_scripted_answers_scores_a_hundred() {
    let (percent, _) = score(cases(), &scripted, u64::MAX).await;
    assert!((percent - 100.0).abs() < f64::EPSILON);
}

#[tokio::test]
async fn a_wrong_answer_lowers_the_score() {
    let mut cases: Vec<Case> = cases().into_iter().filter(|case| matches!(case.expect, Expect::First(_))).collect();
    cases.truncate(4);
    let wrong = |case: &Case| -> Arc<dyn Llm> {
        let mut turns = case.turns();
        if case.name == cases_first_name() {
            turns = vec![vec![Call { tool: "cancel_all".into(), input: serde_json::json!({}) }]];
        }
        Arc::new(Script::new(turns))
    };
    let (percent, _) = score(cases, &wrong, u64::MAX).await;
    assert!(percent > 0.0 && percent < 100.0, "{percent}");
}

fn cases_first_name() -> String {
    cases().into_iter().find(|case| matches!(case.expect, Expect::First(_))).map(|case| case.name).unwrap_or_default()
}

#[tokio::test]
#[ignore = "calls a real provider: needs AI_API_KEY"]
async fn the_real_provider_meets_the_target_score() {
    let Ok(key) = std::env::var("AI_API_KEY") else {
        println!("skipped: AI_API_KEY is not set");
        return;
    };
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    let number = |name: &str, default: u64| env(name).parse().unwrap_or(default);
    let kind = Some(env("AI_PROVIDER")).filter(|kind| !kind.is_empty()).unwrap_or_else(|| "claude".into());
    let provider = Provider {
        kind,
        base: env("AI_BASE_URL"),
        model: env("AI_MODEL"),
        fast: env("AI_FAST_MODEL"),
        key: Some(Secret::new(key)),
    };
    let make = providers();
    let real = |_: &Case| make(&provider).unwrap();
    let cap = number("AI_EVAL_TOKENS", 200_000);
    let (percent, spent) = score(cases(), &real, cap).await;
    println!(
        "spent {} of {cap} tokens (input {}, output {}, cache read {}, cache write {})",
        spent.tokens(),
        spent.input,
        spent.output,
        spent.cache_read,
        spent.cache_write
    );
    assert!(percent >= number("AI_EVAL_MIN", 80) as f64, "score {percent:.1}% is under the target");
}
