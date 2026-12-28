use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

const RUNNING: u8 = 0;
const ABORTED: u8 = 1;
const COMMITTING: u8 = 2;
pub const DOWNLOAD_ABORTED: &str = "Descarga cancelada. Se eliminaron los archivos temporales.";

#[derive(Default)]
struct Control {
    state: AtomicU8,
    wake: tokio::sync::Notify,
}

/// One control per operation. Cancellation and publication have a single winner.
/// Once publication starts, Abort cannot claim that committed files were removed.
#[derive(Clone, Default)]
pub struct DownloadControl(Arc<Control>);
/// Dropping an in-flight async installer also stops its already-running disk worker.
pub(crate) struct AbortOnDrop(Option<DownloadControl>);
impl AbortOnDrop {
    pub fn finish(&mut self) {
        self.0 = None;
    }
}
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(control) = &self.0 {
            control.abort();
        }
    }
}

impl DownloadControl {
    pub(crate) fn abort_on_drop(&self) -> AbortOnDrop {
        AbortOnDrop(Some(self.clone()))
    }
    pub fn abort(&self) -> bool {
        if self
            .0
            .state
            .compare_exchange(RUNNING, ABORTED, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        self.0.wake.notify_waiters();
        true
    }
    pub fn can_abort(&self) -> bool {
        self.0.state.load(Ordering::Acquire) == RUNNING
    }
    pub fn is_aborted(&self) -> bool {
        self.0.state.load(Ordering::Acquire) == ABORTED
    }
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.is_aborted() {
            Err(DOWNLOAD_ABORTED.into())
        } else {
            Ok(())
        }
    }
    /// Waits for an accepted Abort. Once commit wins, cancellation cannot fire.
    pub async fn cancelled(&self) {
        loop {
            let notified = self.0.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_aborted() {
                return;
            }
            notified.await;
        }
    }
    /// Waits for `work`, or drops it and answers with the abort message as soon as the
    /// player cancels.
    pub(crate) async fn run<T>(&self, work: impl Future<Output = T>) -> Result<T, String> {
        tokio::select! {
            biased;
            () = self.cancelled() => Err(DOWNLOAD_ABORTED.into()),
            value = work => Ok(value),
        }
    }
    pub(crate) fn begin_commit(&self) -> Result<(), String> {
        self.0
            .state
            .compare_exchange(RUNNING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| DOWNLOAD_ABORTED.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadPhase {
    CheckingLocal,
    Reusing,
    Downloading,
    /// Checking what the downloaded mods would break, and looking for versions that
    /// work together.
    Matching,
    Installing,
}

#[derive(Clone, Debug)]
pub struct DownloadProgress {
    pub phase: DownloadPhase,
    pub file: String,
    pub file_index: usize,
    pub file_count: usize,
    pub downloaded_bytes: u64,
    pub reused_bytes: u64,
    pub total_bytes: u64,
}
impl DownloadProgress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            return if self.phase == DownloadPhase::Installing {
                1.
            } else {
                0.
            };
        }
        ((self.downloaded_bytes as f64 + self.reused_bytes as f64) / self.total_bytes as f64)
            .clamp(0., 1.) as f32
    }
}
pub type DownloadProgressCallback = Arc<dyn Fn(DownloadProgress) + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn abort_wakes_all_transfers_and_future_waiters() {
        let control = DownloadControl::default();
        let waiters: Vec<_> = (0..4)
            .map(|_| {
                let control = control.clone();
                tokio::spawn(async move { control.cancelled().await })
            })
            .collect();
        tokio::task::yield_now().await;
        assert!(control.abort());
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            for waiter in waiters {
                waiter.await.unwrap();
            }
            control.cancelled().await;
        })
        .await
        .expect("Every transfer must observe cancellation");
    }

    #[test]
    fn abort_and_commit_cannot_both_win() {
        let aborted = DownloadControl::default();
        assert!(aborted.abort());
        assert!(!aborted.abort());
        assert!(aborted.begin_commit().is_err());
        let committing = DownloadControl::default();
        committing.begin_commit().unwrap();
        assert!(!committing.abort());
        assert!(!committing.can_abort());
        assert!(!committing.is_aborted());
    }
}
