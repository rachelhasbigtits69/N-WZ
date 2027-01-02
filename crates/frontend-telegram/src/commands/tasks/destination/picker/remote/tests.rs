//! Snapshot tests of the Drive and rclone picker pages.

use std::time::SystemTime;

use rmlx_types::{Actor, Entry, UserId};

use super::{Account, Asker, LIFE, Source, State, accounts_page, no_drives, page, roots_page};
use crate::commands::drive::browser::Browser;
use crate::testing::{CHAT, Harness, OWNER};
use crate::ui::render::Tr;

fn folder(name: &str, id: String) -> Entry {
    Entry { name: name.to_owned(), id, folder: true, size: None, mime: None }
}

fn state(source: Source, roots: Vec<Entry>, items: Vec<Entry>) -> State {
    let mut browsing = Browser::new(source.prefix(Account::Mine), LIFE, SystemTime::UNIX_EPOCH);
    browsing.restart(&roots[0].id, &roots[0].name);
    browsing.listed(&roots[0].id, items);
    let accounts = [true, false, false];
    State { source, upload: true, user: UserId(101), accounts, account: Account::Mine, roots, browsing, files: false }
}

fn by<'a>(h: &'a Harness, actor: &'a Actor, tr: &'a Tr) -> Asker<'a> {
    Asker { ctx: &h.ctx, actor, chat: CHAT, tr, now: SystemTime::UNIX_EPOCH }
}

#[tokio::test]
async fn the_drive_pages_match_wzml_x() {
    let h = Harness::new("").await;
    let actor = h.actor(OWNER).await;
    let (tr, now) = (h.ctx.tr(actor.user).await, SystemTime::UNIX_EPOCH);
    let drives: Vec<Entry> = (0..8).map(|n| folder(&format!("f{n}"), format!("mtp:f{n}"))).collect();
    let state = state(Source::Drive, drives.clone(), drives);
    insta::assert_snapshot!("gdl_page", page(&by(&h, &actor, &tr), &state).await);
    insta::assert_snapshot!("gdl_tokens", accounts_page(&tr, &state, now));
    insta::assert_snapshot!("gdl_drives", roots_page(&tr, &state, now));
    insta::assert_snapshot!("gdl_no_drives", no_drives(&tr, &state));
}

#[tokio::test]
async fn the_rclone_pages_match_wzml_x() {
    let h = Harness::new("").await;
    let actor = h.actor(OWNER).await;
    let (tr, now) = (h.ctx.tr(actor.user).await, SystemTime::UNIX_EPOCH);
    let remotes = ["gd", "media"].map(|name| folder(name, format!("mrcc:{name}:"))).to_vec();
    let mut state = state(Source::Rclone, remotes, vec![folder("Film A", "mrcc:gd:Film A".into())]);
    insta::assert_snapshot!("rcl_page", page(&by(&h, &actor, &tr), &state).await);
    insta::assert_snapshot!("rcl_remotes", roots_page(&tr, &state, now));
    state.accounts = [true, true, false];
    insta::assert_snapshot!("rcl_configs", accounts_page(&tr, &state, now));
}
