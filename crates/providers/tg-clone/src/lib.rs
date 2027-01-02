//! The `tg-clone` provider, `/clone` of Telegram messages; `cloner` builds it.

mod clone;

use std::sync::Arc;

use rmlx_telegram::pool::Pool;
use rmlx_tools::Host;
use rmlx_types::Cloner;

#[must_use]
pub fn cloner(host: &Host, telegram: Option<Arc<Pool>>) -> Arc<dyn Cloner> {
    clone::cloner(host, telegram)
}
