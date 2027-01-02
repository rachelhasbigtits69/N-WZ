//! Task states and transitions. `StepId`: declared in pipeline order, which `Ord` follows; `State`: `is_terminal`,
//! `can_go_to`; steps only move forward.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StepId {
    SeedCopy,
    RemoveExcluded,
    Join,
    Extract,
    FfmpegCustom,
    Metadata,
    NameSwap,
    Screenshots,
    Convert,
    SampleVideo,
    Compress,
    Split,
}

impl StepId {
    pub const ORDER: [Self; 12] = [
        Self::SeedCopy,
        Self::RemoveExcluded,
        Self::Join,
        Self::Extract,
        Self::FfmpegCustom,
        Self::Metadata,
        Self::NameSwap,
        Self::Screenshots,
        Self::Convert,
        Self::SampleVideo,
        Self::Compress,
        Self::Split,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum State {
    QueuedDownload,
    Downloading,
    Processing(StepId),
    QueuedUpload,
    Uploading,
    Seeding,
    Done,
    Failed,
    Cancelled,
}

impl State {
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }

    #[must_use]
    pub fn can_go_to(self, next: Self) -> bool {
        use State::{
            Cancelled, Done, Downloading, Failed, Processing, QueuedDownload, QueuedUpload, Seeding, Uploading,
        };
        if self.is_terminal() {
            return false;
        }
        match (self, next) {
            (_, Failed | Cancelled)
            | (QueuedDownload, Downloading)
            | (Downloading | Processing(_), QueuedUpload)
            | (Downloading, Processing(_))
            | (QueuedUpload, Uploading)
            | (Uploading, Seeding | Done | QueuedDownload)
            | (Seeding, Done) => true,
            (Processing(from), Processing(to)) => to > from,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{State, StepId};

    const ALL: [State; 9] = [
        State::QueuedDownload,
        State::Downloading,
        State::Processing(StepId::Join),
        State::QueuedUpload,
        State::Uploading,
        State::Seeding,
        State::Done,
        State::Failed,
        State::Cancelled,
    ];

    #[test]
    fn the_normal_path_is_allowed() {
        let path = [
            State::QueuedDownload,
            State::Downloading,
            State::Processing(StepId::Extract),
            State::Processing(StepId::Compress),
            State::QueuedUpload,
            State::Uploading,
            State::Seeding,
            State::Done,
        ];
        for pair in path.windows(2) {
            assert!(pair[0].can_go_to(pair[1]), "{:?} -> {:?}", pair[0], pair[1]);
        }
    }

    #[test]
    fn illegal_transitions_are_refused() {
        let refused = [
            (State::QueuedDownload, State::Uploading),
            (State::Downloading, State::Done),
            (State::Processing(StepId::Compress), State::Processing(StepId::Extract)),
            (State::Processing(StepId::Split), State::Processing(StepId::Split)),
            (State::Uploading, State::Downloading),
            (State::QueuedUpload, State::QueuedDownload),
        ];
        for (from, to) in refused {
            assert!(!from.can_go_to(to), "{from:?} -> {to:?}");
        }
    }

    #[test]
    fn terminal_states_go_nowhere_and_live_ones_can_always_stop() {
        for from in ALL {
            if from.is_terminal() {
                assert!(ALL.iter().all(|to| !from.can_go_to(*to)), "{from:?}");
            } else {
                assert!(from.can_go_to(State::Failed) && from.can_go_to(State::Cancelled), "{from:?}");
            }
        }
    }

    #[test]
    fn step_order_matches_the_declaration() {
        assert!(StepId::ORDER.is_sorted());
    }
}
