//! Tests the Seedr page with a fake account: details, clearing, removing credentials and the no-credentials case.

use std::sync::Arc;

use async_trait::async_trait;
use rmlx_engine::registry::Registry;
use rmlx_testkit::FakeSeedrLinks;
use rmlx_types::{Account, OptionValue, Provider, Settings, TaskError};

use super::super::tests::open;
use super::super::userset_press;
use crate::client::transport::Sent;
use crate::testing::{Harness, OWNER, flat, press, run};

#[derive(Debug)]
struct FakeSeedrAccount {
    details: Vec<(String, String)>,
    cleared: (u32, u32),
}

impl Provider for FakeSeedrAccount {
    fn id(&self) -> &str {
        "seedr"
    }
}

#[async_trait]
impl Account for FakeSeedrAccount {
    async fn details(&self, _: &dyn Settings) -> Result<Vec<(String, String)>, TaskError> {
        Ok(self.details.clone())
    }

    async fn clear(&self, _: &dyn Settings) -> Result<(u32, u32), TaskError> {
        Ok(self.cleared)
    }
}

async fn harness(credentials: bool) -> Harness {
    let mut accounts: Registry<dyn Account> = Registry::new([]);
    accounts.register(Arc::new(FakeSeedrAccount {
        details: vec![("Seedr Space".into(), "1 GB / 2 GB".into())],
        cleared: (2, 1),
    }));
    let links = Arc::new(FakeSeedrLinks { lines: Vec::new(), links: Vec::new() });
    let h = Harness::with_seedr("DISABLE_SEEDR = false", accounts, links).await;
    if credentials {
        let me = h.actor(OWNER).await;
        let core = &h.ctx.core;
        core.set_user_setting(&me, None, "SEEDR_EMAIL", Some(OptionValue::Str("a@b.cd".into()))).await.unwrap();
        core.set_user_setting(&me, None, "SEEDR_PASSWORD", Some(OptionValue::Str("hunter2".into()))).await.unwrap();
    }
    h
}

#[tokio::test]
async fn the_page_shows_the_account_row_and_then_its_details() {
    let h = harness(true).await;
    let menu = open(&h, OWNER).await;
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:page:seedr").await.unwrap()).await;
    let done = h.fake.take();
    let [Sent::Answer { .. }, Sent::Edit { rendered: page, .. }, Sent::Edit { rendered: details, .. }] = &done[..]
    else {
        panic!("{done:?}")
    };
    insta::assert_snapshot!("seedr_page", page);
    assert!(flat(&details.text()).contains("Seedr space 1 GB / 2 GB"), "{}", details.text());
}

#[tokio::test]
async fn clear_asks_first_and_then_answers_the_removed_counts() {
    let h = harness(true).await;
    let menu = open(&h, OWNER).await;
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:seedr:clear").await.unwrap()).await;
    let asked = h.fake.take();
    let [Sent::Answer { rendered: answer, .. }, Sent::Edit { rendered: page, .. }] = &asked[..] else {
        panic!("{asked:?}")
    };
    assert!(answer.text().is_empty() && page.to_string().contains("userset:seedr:wipe"), "asks once first: {page}");
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:seedr:wipe").await.unwrap()).await;
    let done = h.fake.take();
    let [Sent::Answer { rendered: answer, alert: true, .. }, Sent::Edit { .. }] = &done[..] else { panic!("{done:?}") };
    assert_eq!(answer.text(), "Seedr is empty now. Torrents deleted: 2. Folders deleted: 1.");
}

#[tokio::test]
async fn remove_drops_both_credentials_and_the_page_shows_it() {
    let h = harness(true).await;
    let me = h.actor(OWNER).await;
    let menu = open(&h, OWNER).await;
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:seedr:remove").await.unwrap()).await;
    let done = h.fake.take();
    let [Sent::Answer { rendered: answer, alert: true, .. }, Sent::Edit { rendered: page, .. }] = &done[..] else {
        panic!("{done:?}")
    };
    assert_eq!(answer.text(), "Deleted.");
    assert!(flat(&page.text()).contains("Email None"), "{}", page.text());
    for key in ["SEEDR_EMAIL", "SEEDR_PASSWORD"] {
        let value = h.ctx.core.user_settings(&me, None).await.unwrap().into_iter().find(|v| v.key == key).unwrap();
        assert!(!value.own, "{value:?}");
    }
}

#[tokio::test]
async fn without_credentials_there_is_no_details_edit_and_no_clear_or_remove() {
    let h = harness(false).await;
    let menu = open(&h, OWNER).await;
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:page:seedr").await.unwrap()).await;
    let done = h.fake.take();
    let [Sent::Answer { .. }, Sent::Edit { rendered: page, .. }] = &done[..] else { panic!("{done:?}") };
    assert!(flat(&page.text()).contains("Email None"), "{}", page.text());
    let buttons: Vec<&str> = page.keyboard().iter().flatten().map(|b| b.text.as_str()).collect();
    assert!(!buttons.contains(&"Empty Seedr"), "{buttons:?}");
    assert!(!buttons.contains(&"Sign out"), "{buttons:?}");
}
