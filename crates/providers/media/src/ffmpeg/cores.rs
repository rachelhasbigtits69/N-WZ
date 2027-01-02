//! Turns `FFMPEG_CORES` into the CPUs ffmpeg may use. `layout`: CPU list and thread count, read on every run;
//! `service_cpus`: the CPU list for runs outside a task.

use rmlx_tools::cpu::{self, CpuLimit};
use rmlx_types::{OptionValue, Settings};

const KEY: &str = "FFMPEG_CORES";

fn spec(settings: &dyn Settings) -> String {
    match settings.get(KEY) {
        Some(OptionValue::Str(spec)) => spec,
        Some(OptionValue::Int(n)) => n.to_string(),
        _ => "auto".to_owned(),
    }
}

pub(super) fn layout(settings: &dyn Settings) -> CpuLimit {
    CpuLimit { cpus: cpu::ffmpeg(&spec(settings), &cpu::allowed()), nice: 0, cap: None }
}

pub(super) fn service_cpus(settings: &dyn Settings) -> CpuLimit {
    CpuLimit { cpus: cpu::service(&spec(settings), &cpu::allowed()), nice: 0, cap: None }
}
