//! The precompiled plugin cache, `cache.cwasm` with `cache.stamp`. `load`: cache if the stamp matches, else recompile;
//! `deserialize`: unsafe, only for bytes whose hash matched the stamp; `engine_id`: wasmtime version, target and
//! settings.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use sha2::{Digest, Sha256};
use wasmtime::Engine;
use wasmtime::component::Component;

use super::WASM;

const CACHE: &str = "cache.cwasm";
const STAMP: &str = "cache.stamp";

pub(super) fn load(engine: &Engine, folder: &Path) -> wasmtime::Result<Component> {
    let wasm = fs::read(folder.join(WASM))?;
    let made_from = format!("wasm {}\nengine {}\n", sha256(&wasm), engine_id(engine));
    if let Ok(stamp) = fs::read_to_string(folder.join(STAMP))
        && let Ok(code) = fs::read(folder.join(CACHE))
        && stamp == format!("{made_from}cwasm {}\n", sha256(&code))
        && let Ok(component) = deserialize(engine, &code)
    {
        return Ok(component);
    }
    let component = Component::new(engine, &wasm)?;
    let code = component.serialize()?;
    fs::write(folder.join(CACHE), &code)?;
    fs::write(folder.join(STAMP), format!("{made_from}cwasm {}\n", sha256(&code)))?;
    Ok(component)
}

#[expect(unsafe_code, reason = "a .cwasm is native code; the one audited load (plans/phase-7-plugins.md)")]
fn deserialize(engine: &Engine, code: &[u8]) -> wasmtime::Result<Component> {
    unsafe { Component::deserialize(engine, code) }
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn engine_id(engine: &Engine) -> String {
    let mut hasher = DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
