use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaPhase {
    Resolving,
    Downloading,
    Extracting,
    Installing,
}
#[derive(Clone, Debug)]
pub struct JavaProgress {
    pub phase: JavaPhase,
    pub file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
}
impl JavaProgress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.;
        }
        (self.downloaded_bytes as f64 / self.total_bytes as f64).clamp(0., 1.) as f32
    }
}
pub type JavaProgressCallback = Arc<dyn Fn(JavaProgress) + Send + Sync>;
#[derive(Clone)]
pub(super) struct Reporter {
    callback: JavaProgressCallback,
    state: Arc<Mutex<(JavaProgress, Instant)>>,
}
impl Reporter {
    pub fn new(callback: JavaProgressCallback) -> Self {
        Self {
            callback,
            state: Arc::new(Mutex::new((
                JavaProgress {
                    phase: JavaPhase::Resolving,
                    file: String::new(),
                    downloaded_bytes: 0,
                    total_bytes: 0,
                },
                Instant::now(),
            ))),
        }
    }
    pub fn phase(&self, phase: JavaPhase, file: &str, total: u64) {
        let value = {
            let mut state = self.state.lock().unwrap();
            state.0.phase = phase;
            state.0.file = file.to_owned();
            if phase == JavaPhase::Installing {
                state.0.downloaded_bytes = state.0.total_bytes;
            } else {
                state.0.total_bytes = total;
            }
            state.1 = Instant::now();
            state.0.clone()
        };
        (self.callback)(value);
    }
    pub fn file(&self, file: &str) {
        self.state.lock().unwrap().0.file = file.to_owned();
    }
    pub fn downloaded(&self, bytes: u64) {
        let value = {
            let mut state = self.state.lock().unwrap();
            state.0.downloaded_bytes = state.0.downloaded_bytes.saturating_add(bytes);
            if state.1.elapsed() < Duration::from_millis(80)
                && state.0.downloaded_bytes < state.0.total_bytes
            {
                return;
            }
            state.1 = Instant::now();
            state.0.clone()
        };
        (self.callback)(value);
    }
}
