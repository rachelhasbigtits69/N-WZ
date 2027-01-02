//! Tests with a fake MEGA account that the page shows the account and removes it.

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
struct FakeMegaAccount {
    details: Vec<(String, String)>,
}

impl Provider for FakeMegaAccount {
    fn id(&self) -> &str {
        "mega"
    }
}

#[async_trait]
impl Account for FakeMegaAccount {
    async fn details(&self, _: &dyn Settings) -> Result<Vec<(String, String)>, TaskError> {
        Ok(self.details.clone())
    }
}

async fn harness() -> Harness {
    let mut accounts: Registry<dyn Account> = Registry::new([]);
    accounts.register(Arc::new(FakeMegaAccount {
        details: vec![
            ("Email".into(), "a@b.cd".into()),
            ("Account Type".into(), "Pro I".into()),
            ("Pro Expires".into(), "2023-11-14".into()),
            ("Storage".into(), "1.00GB / 2.00GB (50.0%)".into()),
            ("Transfer".into(), "0.00GB / Unlimited".into()),
            ("Files".into(), "5".into()),
            ("Folders".into(), "3".into()),
        ],
    }));
    let links = Arc::new(FakeSeedrLinks { lines: Vec::new(), links: Vec::new() });
    let h = Harness::with_seedr("", accounts, links).await;
    let me = h.actor(OWNER).await;
    let core = &h.ctx.core;
    core.set_user_setting(&me, None, "MEGA_EMAIL", Some(OptionValue::Str("a@b.cd".into()))).await.unwrap();
    core.set_user_setting(&me, None, "MEGA_PASSWORD", Some(OptionValue::Str("hunter2".into()))).await.unwrap();
    h
}

#[tokio::test]
async fn the_mega_page_shows_the_account_and_removes_it() {
    let h = harness().await;
    let me = h.actor(OWNER).await;
    let menu = open(&h, OWNER).await;
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:page:mega").await.unwrap()).await;
    let done = h.fake.take();
    let [Sent::Answer { .. }, Sent::Edit { .. }, Sent::Edit { rendered: page, .. }] = &done[..] else {
        panic!("{done:?}")
    };
    assert!(flat(&page.text()).contains("Account type Pro I"), "{}", page.text());
    insta::assert_snapshot!("mega_page", page);
    run(&h.ctx, userset_press, press(&h, OWNER, menu, "userset:mega:remove").await.unwrap()).await;
    let done = h.fake.take();
    let [Sent::Answer { rendered: answer, alert: true, .. }, Sent::Edit { rendered: removed, .. }] = &done[..] else {
        panic!("{done:?}")
    };
    assert_eq!(answer.text(), "Deleted.");
    assert!(flat(&removed.text()).contains("Email None"), "{}", removed.text());
    let buttons: Vec<&str> = removed.keyboard().iter().flatten().map(|b| b.text.as_str()).collect();
    assert!(!buttons.contains(&"Password"), "{buttons:?}");
    insta::assert_snapshot!("mega_removed", removed);
    for key in ["MEGA_EMAIL", "MEGA_PASSWORD"] {
        let value = h.ctx.core.user_settings(&me, None).await.unwrap().into_iter().find(|v| v.key == key).unwrap();
        assert!(!value.own, "{value:?}");
    }
}
