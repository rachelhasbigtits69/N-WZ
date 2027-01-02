//! Tests of subscription and edit line parsing, filter limits and errors.

use super::{
    Edit, EditError, LineError, MAX_GROUPS, MAX_TERM, MAX_TERMS, Subscription, TooBig, edits, groups, subscriptions,
};

fn sub(title: &str, link: &str) -> Subscription {
    Subscription {
        title: title.into(),
        link: link.into(),
        command: None,
        include: Vec::new(),
        exclude: Vec::new(),
        sensitive: false,
    }
}

fn lists(lists: &[&[&str]]) -> Vec<Vec<String>> {
    lists.iter().map(|g| g.iter().map(|t| (*t).to_owned()).collect()).collect()
}

#[test]
fn reads_the_help_examples() {
    assert_eq!(subscriptions("Title1 https://x.test"), vec![Ok(sub("Title1", "https://x.test"))]);

    let mut full = sub("Title2", "https://x.test");
    full.command = Some("mirror".into());
    full.include = lists(&[&["1080", "720"], &["mkv"]]);
    full.exclude = lists(&[&["flv"]]);
    full.sensitive = true;
    let line = "Title2 https://x.test -c mirror -inf 1080 or 720|mkv -exf flv -stv true";
    assert_eq!(subscriptions(line), vec![Ok(full)]);
}

#[test]
fn a_command_keeps_its_own_flags() {
    let mut with_command = sub("T", "l");
    with_command.command = Some("mirror -up remote:path -z pswd".into());
    assert_eq!(subscriptions("T l -c mirror -up remote:path -z pswd"), vec![Ok(with_command)]);
}

#[test]
fn short_lines_report_their_error() {
    assert_eq!(subscriptions("Title1"), vec![Err(LineError::Format("Title1".into()))]);
    assert_eq!(subscriptions("T -c mirror"), vec![Err(LineError::Title(1))]);
    assert_eq!(
        subscriptions("Title1 https://x.test\n\nTitle2 -inf x"),
        vec![Ok(sub("Title1", "https://x.test")), Err(LineError::Format(String::new())), Err(LineError::Title(3)),]
    );
}

#[test]
fn groups_split_and_limits() {
    assert_eq!(groups("1080 or 720|mkv"), Ok(lists(&[&["1080", "720"], &["mkv"]])));
    assert_eq!(groups("a |b"), Ok(lists(&[&["a "], &["b"]])));
    assert_eq!(groups(&vec!["a"; MAX_GROUPS + 1].join("|")), Err(TooBig));
    assert_eq!(groups(&vec!["a"; MAX_TERMS + 1].join(" or ")), Err(TooBig));
    assert_eq!(groups(&"a".repeat(MAX_TERM + 1)), Err(TooBig));
}

#[test]
fn a_filter_over_the_limits_is_rejected() {
    let over = vec!["a"; MAX_GROUPS + 1].join("|");
    assert_eq!(subscriptions(&format!("T https://x.test -inf {over}")), vec![Err(LineError::TooBig)]);
    assert_eq!(edits(&format!("T -exf {over}")), vec![Err(EditError::TooBig)]);
}

#[test]
fn edits_clear_with_none_and_set_the_rest() {
    let mut cleared = Edit { title: "T".into(), ..Edit::default() };
    cleared.command = Some(None);
    cleared.include = Some(Vec::new());
    cleared.sensitive = Some(false);
    assert_eq!(edits("T -c NONE -inf none -stv false"), vec![Ok(cleared)]);

    let mut set = Edit { title: "T".into(), ..Edit::default() };
    set.command = Some(Some("mirror".into()));
    set.include = Some(lists(&[&["1080"]]));
    assert_eq!(edits("T -inf 1080 -c mirror"), vec![Ok(set)]);
}

#[test]
fn a_short_edit_line_is_a_format_error() {
    assert_eq!(edits(""), vec![Err(EditError::Format(String::new()))]);
    assert_eq!(edits("only"), vec![Err(EditError::Format("only".into()))]);
}
