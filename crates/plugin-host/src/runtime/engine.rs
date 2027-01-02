//! The wasmtime engine and its epoch ticker. `new`: component model with epoch interruption, ticked by a thread, not
//! an async task, so a spinning guest cannot starve it.

use std::thread;
use std::time::Duration;

use wasmtime::{Config, Engine};

pub(super) const TICK: Duration = Duration::from_millis(10);

pub(super) fn new() -> wasmtime::Result<Engine> {
    let mut config = Config::new();
    config.wasm_component_model(true).epoch_interruption(true);
    let engine = Engine::new(&config)?;
    let weak = engine.weak();
    thread::Builder::new().name("plugin-epoch".into()).spawn(move || {
        while let Some(engine) = weak.upgrade() {
            engine.increment_epoch();
            drop(engine);
            thread::sleep(TICK);
        }
    })?;
    Ok(engine)
}
