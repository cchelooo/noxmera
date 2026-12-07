use std::sync::Arc;

/// Progress measures preparation work, not time until the game's main menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreparationProgress {
    pub message: String,
    pub fraction: f32,
    pub completed: Option<(usize, usize)>,
    pub assets: Option<AssetProgress>,
}
/// Counts actual transfers separately from objects already in the shared store.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssetProgress {
    pub reused: usize,
    pub downloaded: usize,
}
pub type PreparationCallback = Arc<dyn Fn(PreparationProgress) + Send + Sync>;

#[derive(Clone)]
pub(super) struct Stage {
    callback: PreparationCallback,
    start: f32,
    end: f32,
}
impl Stage {
    pub fn new(callback: &PreparationCallback, start: f32, end: f32) -> Self {
        Self {
            callback: callback.clone(),
            start,
            end,
        }
    }
    pub fn report(&self, message: &str, completed: Option<(usize, usize)>) {
        self.report_inner(message, completed, None);
    }
    pub fn assets(&self, message: &str, total: usize, reused: usize, downloaded: usize) {
        self.report_inner(
            message,
            Some((reused + downloaded, total)),
            Some(AssetProgress { reused, downloaded }),
        );
    }
    fn report_inner(
        &self,
        message: &str,
        completed: Option<(usize, usize)>,
        assets: Option<AssetProgress>,
    ) {
        let fraction = completed.map_or(0., |(done, total)| {
            if total == 0 {
                1.
            } else {
                (done as f32 / total as f32).clamp(0., 1.)
            }
        });
        (self.callback)(PreparationProgress {
            message: message.to_owned(),
            fraction: self.start + (self.end - self.start) * fraction,
            completed,
            assets,
        });
    }
    pub fn text(&self) -> super::Progress {
        let stage = self.clone();
        Arc::new(move |message| stage.report(message, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stage_counts_every_resource_including_the_last_and_empty_stage() {
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let capture = events.clone();
        let callback: PreparationCallback =
            Arc::new(move |value| capture.lock().unwrap().push(value));
        let stage = Stage::new(&callback, 0.5, 0.95);
        for done in 0..=103 {
            stage.report("Assets", Some((done, 103)));
        }
        let recorded = events.lock().unwrap();
        assert_eq!(recorded.len(), 104);
        for (done, value) in recorded.iter().enumerate() {
            assert_eq!(value.completed, Some((done, 103)));
            assert!((0.5..=0.95).contains(&value.fraction));
        }
        assert_eq!(recorded.last().unwrap().fraction, 0.95);
        drop(recorded);
        stage.report("Assets", Some((0, 0)));
        assert_eq!(events.lock().unwrap().last().unwrap().fraction, 0.95);
    }
}
