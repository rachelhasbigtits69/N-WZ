//! The engine's own pipeline steps, which only move or remove files. `all`: the list registered beside the providers'
//! steps.

use std::sync::Arc;

use rmlx_types::Step;

mod excluded;
pub(crate) mod swap;

#[must_use]
pub fn all() -> Vec<Arc<dyn Step>> {
    vec![Arc::new(excluded::Excluded), Arc::new(swap::Swap)]
}
