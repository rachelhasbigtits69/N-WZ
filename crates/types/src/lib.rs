//! Plain data shared by every crate: task model, options, events, provider traits and operation schema, with no
//! runtime or I/O.

mod auth;
mod event;
mod ids;
mod plugins;
mod provider;
mod schema;
mod secret;
mod step;
mod task;

pub mod options;
pub mod readable;

pub use auth::*;
pub use event::*;
pub use ids::*;
pub use plugins::*;
pub use provider::*;
pub use schema::*;
pub use secret::*;
pub use step::*;
pub use task::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_semver() {
        let release = super::VERSION.split('-').next().unwrap();
        let parts: Vec<&str> = release.split('.').collect();
        assert!(parts.len() == 3 && parts.iter().all(|p| p.parse::<u64>().is_ok()), "{}", super::VERSION);
    }
}
