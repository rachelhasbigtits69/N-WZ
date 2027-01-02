//! The `seedr` provider behind `-seedr` and `/seedrlink`: `account`, `links` and `resolver` build its parts.

mod account;
mod client;
mod cloud;
mod links;
mod resolve;
#[cfg(test)]
mod testing;

use std::sync::Arc;

use rmlx_tools::Host;
use rmlx_types::{Account, Resolver, SeedrLinks};

#[must_use]
pub fn account(host: &Host) -> Arc<dyn Account> {
    account::account(host)
}

#[must_use]
pub fn links(host: &Host) -> Arc<dyn SeedrLinks> {
    links::links(host)
}

#[must_use]
pub fn resolver(host: &Host) -> Arc<dyn Resolver> {
    resolve::resolver(host)
}
