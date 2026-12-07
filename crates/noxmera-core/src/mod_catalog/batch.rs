//! Bounded transfers, polled in the owning future so failure drops every sibling.
use super::{DownloadProgressCallback, install::Reporter};
use futures::{StreamExt, TryStreamExt, stream};
use std::{
    future::Future,
    sync::{Arc, Mutex},
};

pub(super) const PARALLEL_DOWNLOADS: usize = 4;

struct State {
    reporter: Reporter,
    bytes: Vec<(u64, u64)>,
}

/// Each worker reports its own byte counters; retries may reset those counters.
/// The aggregate preserves manifest order in the returned results and keeps the
/// original totals (including overrides) for the final installation stage.
pub(super) async fn run<T, F, Fut>(
    reporter: Reporter,
    count: usize,
    transfer: F,
) -> Result<(Vec<T>, Reporter), String>
where
    F: Fn(usize, Reporter) -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let shared = Arc::new(Mutex::new(State {
        reporter,
        bytes: vec![(0, 0); count],
    }));
    let mut results: Vec<_> = stream::iter(0..count)
        .map(|index| {
            let state = shared.clone();
            let callback: DownloadProgressCallback = Arc::new(move |update| {
                let mut state = state.lock().unwrap();
                let previous = state.bytes[index];
                state.bytes[index] = (update.downloaded_bytes, update.reused_bytes);
                let reporter = &mut state.reporter;
                reporter.value.downloaded_bytes =
                    reporter.value.downloaded_bytes - previous.0 + update.downloaded_bytes;
                reporter.value.reused_bytes =
                    reporter.value.reused_bytes - previous.1 + update.reused_bytes;
                let force =
                    reporter.value.phase != update.phase || reporter.value.file_index < index + 1;
                reporter.value.phase = update.phase;
                reporter.value.file = update.file;
                reporter.value.file_index = reporter.value.file_index.max(index + 1);
                reporter.emit(force || previous != (update.downloaded_bytes, update.reused_bytes));
            });
            let worker = Reporter::new(&[], callback);
            let future = transfer(index, worker);
            async move { future.await.map(|result| (index, result)) }
        })
        .buffer_unordered(PARALLEL_DOWNLOADS)
        .try_collect()
        .await?;
    results.sort_unstable_by_key(|(index, _)| *index);
    let mut state = match Arc::try_unwrap(shared) {
        Ok(state) => state.into_inner().unwrap(),
        Err(_) => unreachable!("Transfer callbacks must be dropped with their futures"),
    };
    state.reporter.emit(true);
    Ok((
        results.into_iter().map(|(_, result)| result).collect(),
        state.reporter,
    ))
}
