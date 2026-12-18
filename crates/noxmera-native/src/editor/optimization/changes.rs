//! Which rows a review takes, what it moves out of the way, undoing the last change and
//! copying the instance before trying one.
use super::*;
use noxmera_core::instance_import::{ImportProgress, duplicate_instance};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Review {
    /// Every recommended mod that is missing.
    Missing,
    /// Every recommended mod with a newer stable release.
    Updates,
    /// One row: add it, update it or put it in place of its rival.
    One(&'static str),
}

impl Review {
    pub(super) fn collect(
        self,
        suggestions: &Suggestions,
        priorities: &Priorities,
    ) -> (Vec<ChosenMod>, Leaving) {
        let mut choices = Vec::new();
        let mut leaving = Leaving::default();
        for row in &suggestions.rows {
            let Some(status) = row.status(&suggestions.installed, priorities) else {
                continue;
            };
            let wanted = match self {
                Self::Missing => row.candidate.in_batch() && matches!(status, Status::Available(_)),
                Self::Updates => matches!(status, Status::Outdated(..)),
                Self::One(id) => id == row.candidate.id,
            };
            if !wanted {
                continue;
            }
            let release = match status {
                Status::Available(release) => release,
                Status::Outdated(file, release) => {
                    leaving.replaced.push(file.to_owned());
                    release
                }
                Status::Rival(files, release) => {
                    leaving
                        .disabled
                        .extend(files.into_iter().map(str::to_owned));
                    release
                }
                Status::Installed(_) | Status::Conflict(_) => continue,
            };
            choices.push(ChosenMod {
                provider: Provider::Modrinth,
                project: release.project.clone(),
                version: release.id.clone(),
                title: row.candidate.title.to_owned(),
                icon: None,
            });
        }
        (choices, leaving)
    }
}

/// A copy in progress. Closing the editor drops it and stops the copy.
pub(super) struct Copying {
    pub(super) progress: ImportProgress,
    cancel: Arc<AtomicBool>,
}
impl Copying {
    pub(super) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Drop for Copying {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl InstanceEditor {
    pub(super) fn undo_optimization(&mut self, id: u32, cx: &mut Context<Self>) {
        if self.busy || self.launching || self.game.is_active(&self.name) {
            return;
        }
        let mods = ModStore::new(self.store.clone(), self.name.clone());
        let (game, name) = (self.game.clone(), self.name.clone());
        self.optimization.error = None;
        self.busy = true;
        let work = cx.background_executor().spawn(async move {
            let _reservation = game.reserve_modification(&name)?;
            mods.undo_optimization(id)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        this.message = Some(
                            tr(
                                cx,
                                "The last change was undone.",
                                "Se deshizo el último cambio.",
                            )
                            .to_string(),
                        );
                        this.mods.update(cx, |mods, cx| mods.refresh_current(cx));
                        this.schedule_review(cx);
                        this.refresh_optimization(cx);
                    }
                    Err(error) => this.show_optimization_error("undo", error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn duplicate_for_testing(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.launching || self.game.is_active(&self.name) {
            return;
        }
        let (store, game, name) = (self.store.clone(), self.game.clone(), self.name.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (sender, mut events) = tokio::sync::watch::channel(ImportProgress::default());
        self.optimization.error = None;
        self.optimization.copying = Some(Copying {
            progress: ImportProgress::default(),
            cancel,
        });
        self.busy = true;
        let work = cx.background_executor().spawn(async move {
            let _reservation = game.reserve_modification(&name)?;
            duplicate_instance(&store, &name, &stop, move |progress| {
                let _ = sender.send(progress);
            })
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while events.changed().await.is_ok() {
                let progress = events.borrow_and_update().clone();
                let shown = this.update(cx, |this, cx| {
                    if let Some(copying) = &mut this.optimization.copying {
                        copying.progress = progress;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                let cancelled = this
                    .optimization
                    .copying
                    .take()
                    .is_some_and(|copying| copying.cancel.load(Ordering::Relaxed));
                match result {
                    Ok(copy) => {
                        this.message = Some(crate::i18n::localized_format!(
                            cx,
                            "Copy created: {}",
                            "Copia creada: {}",
                            copy.name
                        ));
                        cx.defer(|cx| {
                            if let Some(root) =
                                cx.try_global::<crate::launch_ui::LauncherRoot>().cloned()
                            {
                                let _ = root.0.update(cx, |root, cx| root.reload_library(cx));
                            }
                        });
                    }
                    Err(_) if cancelled => {}
                    Err(error) => this.show_optimization_error("copy", error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
