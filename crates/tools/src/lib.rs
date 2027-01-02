//! Tool registry, daemon supervisor and the one runner every child process starts through.

pub mod cpu;
pub mod files;
pub mod host;
pub mod process;
pub mod registry;
pub mod supervisor;
pub mod throttle;
pub mod versions;

pub use host::{Daemon, Host};
pub use registry::{Registry, Roots};
pub use supervisor::{Lease, Spec, Supervisor, clean_stale};
