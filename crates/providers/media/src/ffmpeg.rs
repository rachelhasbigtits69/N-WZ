//! The ffmpeg and ffprobe runner that every media job goes through. `Ffmpeg::run` takes a `Job`, adding global
//! options, `-threads` and the CPU list, guarding inputs, reporting progress and killing on cancel; `keyframes`
//! lists where a video can be cut; `-ff`, metadata,
//! convert and sample video hold `lock`.

mod cores;
mod keyframes;
mod lock;
mod progress;
mod run;

pub(crate) use run::{Ffmpeg, Job};
pub(crate) use {keyframes::Mark, lock::lock, progress::Meter};
