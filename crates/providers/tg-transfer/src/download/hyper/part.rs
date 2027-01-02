//! Runs HyperDL's parts at once. `run`: a failed part resumes on another helper for a few more rounds, and the task
//! fails rather than leaving a short file.

use std::collections::HashSet;
use std::ops::Range;

use futures_util::future::join_all;
use tracing::warn;

use crate::download::fetch::Stopped;

const ROUNDS: usize = 4;

pub(super) async fn run<F, Fut>(
    mut parts: Vec<(Range<u64>, usize)>,
    helpers: usize,
    fetch: F,
) -> Result<(), vaegram::Error>
where
    F: Fn(usize, Range<u64>) -> Fut,
    Fut: Future<Output = Result<(), Stopped>>,
{
    let mut bad = HashSet::new();
    for round in 0..=ROUNDS {
        let results = join_all(parts.iter().map(|(range, helper)| fetch(*helper, range.clone()))).await;
        let mut failed = Vec::new();
        let mut last = None;
        for ((range, helper), result) in parts.into_iter().zip(results) {
            if let Err(stopped) = result {
                warn!(helper, round, error = %stopped.error, "a HyperDL part failed");
                bad.insert(helper);
                failed.push(range.start + stopped.done..range.end);
                last = Some(stopped.error);
            }
        }
        let Some(error) = last else { return Ok(()) };
        let good: Vec<usize> = (0..helpers).filter(|h| !bad.contains(h)).collect();
        if good.is_empty() || round == ROUNDS {
            return Err(error);
        }
        parts = failed.into_iter().zip(good.into_iter().cycle()).collect();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::ops::Range;
    use std::sync::Mutex;

    use super::run;
    use crate::download::fetch::Stopped;

    fn byte(at: u64) -> u8 {
        (at % 251) as u8
    }

    async fn fetch(file: &Mutex<Vec<u8>>, failing: &[usize], helper: usize, range: Range<u64>) -> Result<(), Stopped> {
        let stop = if failing.contains(&helper) { range.start + (range.end - range.start) / 2 } else { range.end };
        let mut file = file.lock().unwrap();
        (range.start..stop).for_each(|at| file[at as usize] = byte(at));
        if stop == range.end {
            Ok(())
        } else {
            Err(Stopped { done: stop - range.start, error: vaegram::Error::Timeout })
        }
    }

    #[tokio::test]
    async fn a_failing_helpers_part_finishes_on_another() {
        let file = Mutex::new(vec![0; 3000]);
        let parts = vec![(0..1000, 0), (1000..2000, 1), (2000..3000, 2)];
        run(parts, 3, |h, r| fetch(&file, &[1], h, r)).await.unwrap();
        assert!(file.into_inner().unwrap().iter().enumerate().all(|(at, b)| *b == byte(at as u64)));
    }

    #[tokio::test]
    async fn a_part_failing_on_every_helper_fails_the_download() {
        let file = Mutex::new(vec![0; 2000]);
        let parts = vec![(0..1000, 0), (1000..2000, 1)];
        assert!(run(parts, 2, |h, r| fetch(&file, &[0, 1], h, r)).await.is_err());
    }
}
