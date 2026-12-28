//! Keep small decoded thumbnails across scroll/search; reclaim after inactivity.
use super::*;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub(super) struct CachedIcon {
    stamp: (u64, Option<std::time::SystemTime>),
    path: Option<String>,
    pub(super) image: Option<Arc<RenderImage>>,
}
impl CachedIcon {
    fn matches(&self, entry: &ModEntry) -> bool {
        self.stamp == entry.file_stamp && self.path == entry.icon_path
    }
}
impl ModManager {
    pub(super) fn watch_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_activity.is_some() {
            return;
        }
        self.window_active = window.is_window_active();
        self.image_activity = Some(cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            if this.window_active != active {
                this.window_active = active;
                this.update_image_activity(cx);
            }
        }));
        self.update_image_activity(cx);
    }
    pub fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            self.update_image_activity(cx);
        }
    }
    pub(super) fn update_image_activity(&mut self, cx: &mut Context<Self>) {
        self.inactive_task = None;
        if self.visible && self.window_active {
            self.images_suspended = false;
            self.load_icons(self.icon_range.clone(), cx);
            self.update_detail(cx);
            cx.notify();
        } else if !self.images_suspended {
            self.inactive_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if !this.visible || !this.window_active {
                        this.images_suspended = true;
                        this.release_thumbnails(cx);
                        cx.notify();
                    }
                });
            }));
        }
    }
    pub(super) fn cached_icon(&self, entry: &ModEntry) -> Option<&Arc<RenderImage>> {
        let cached = self.icon_cache.get(&entry.file_name)?;
        cached.image.as_ref().filter(|_| cached.matches(entry))
    }
    pub(super) fn cancel_icons(&mut self) {
        if let Some(cancel) = self.icon_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.icon_generation = self.icon_generation.wrapping_add(1);
        self.icon_task = None;
    }
    pub(super) fn load_icons(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        self.icon_range = range.clone();
        if self.images_suspended {
            return;
        }
        for row in &mut self.rows {
            if row.image.is_none()
                && let Some(cached) = self
                    .icon_cache
                    .get(&row.entry.file_name)
                    .filter(|c| c.matches(&row.entry))
            {
                row.image = cached.image.clone();
            }
        }
        self.resolve_remote_icons(cx);
        if self.icon_task.is_some() {
            return;
        }
        let wanted = |entry: &ModEntry| {
            let cached = self.icon_cache.get(&entry.file_name);
            !cached.is_some_and(|cached| cached.matches(entry))
                && (entry.icon_path.is_some() || self.remote_icon(entry).is_some())
        };
        // The dialog on top goes first; a search may hide the rows of its mods.
        let asked = self.question.iter().flat_map(|question| &question.entries);
        let asked: Vec<_> = asked.filter(|entry| wanted(entry)).cloned().collect();
        let rows = self.rows.iter().enumerate().filter(|(_, row)| {
            row.image.is_none()
                && wanted(&row.entry)
                && !asked
                    .iter()
                    .any(|entry| entry.file_name == row.entry.file_name)
        });
        let mut rows: Vec<_> = rows
            .map(|(index, row)| (index, row.entry.clone()))
            .collect();
        rows.sort_by_key(|(index, _)| !range.contains(index));
        let asked = asked.into_iter().map(|entry| {
            let row = self
                .rows
                .iter()
                .position(|row| row.entry.file_name == entry.file_name);
            (row.unwrap_or(usize::MAX), entry)
        });
        let entries: Vec<_> = asked
            .chain(rows)
            .map(|(index, entry)| {
                let remote = self.remote_icon(&entry);
                (index, entry, remote)
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        let generation = self.icon_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.icon_cancel = Some(cancel.clone());
        let store = self.store.clone();
        let (sender, mut receiver) = tokio::sync::mpsc::channel(2);
        let work = cx.background_executor().spawn(async move {
            for (index, entry, remote) in entries {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let bytes = match remote {
                    Some(path) => read_remote_icon(&path),
                    None => store.icon(&entry).ok().flatten(),
                };
                let image = bytes.and_then(|bytes| {
                    if cancel.load(Ordering::Relaxed) {
                        None
                    } else {
                        images::decode_icon(bytes, 32).ok()
                    }
                });
                if cancel.load(Ordering::Relaxed)
                    || sender.send((index, entry, image)).await.is_err()
                {
                    break;
                }
            }
        });
        self.icon_task = Some(cx.spawn(async move |this, cx| {
            while let Some((index, entry, image)) = receiver.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if this.icon_generation != generation || this.images_suspended {
                            return;
                        }
                        let image = image
                            .map(|image| Arc::new(RenderImage::new([image::Frame::new(image)])));
                        if let Some(old) = this.icon_cache.insert(
                            entry.file_name.clone(),
                            CachedIcon {
                                stamp: entry.file_stamp,
                                path: entry.icon_path.clone(),
                                image: image.clone(),
                            },
                        ) && let Some(old) = old.image
                        {
                            images::release(old, cx);
                        }
                        if let Some(row) = this.rows.get_mut(index).filter(|row| {
                            row.entry.file_name == entry.file_name
                                && row.entry.file_stamp == entry.file_stamp
                        }) {
                            row.image = image;
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            work.await;
            let _ = this.update(cx, |this, cx| {
                if this.icon_generation == generation {
                    this.icon_task = None;
                    this.icon_cancel = None;
                    // Pages appended while the decoder was busy join the next batch.
                    this.load_icons(this.icon_range.clone(), cx);
                }
            });
        }));
    }
}

/// A file without an icon of its own (shader packs): the cached catalog icon
/// of its Modrinth project, looked up once per file version.
pub(super) struct RemoteIcon {
    stamp: (u64, Option<std::time::SystemTime>),
    path: Option<std::path::PathBuf>,
}
pub(super) fn read_remote_icon(path: &std::path::Path) -> Option<Vec<u8>> {
    let metadata = std::fs::metadata(path).ok()?;
    (metadata.is_file() && metadata.len() <= 256 * 1024)
        .then(|| std::fs::read(path).ok())
        .flatten()
}
impl ModManager {
    pub(super) fn remote_icon(&self, entry: &ModEntry) -> Option<std::path::PathBuf> {
        if entry.icon_path.is_some() {
            return None;
        }
        self.remote_icons
            .get(&entry.file_name)
            .filter(|remote| remote.stamp == entry.file_stamp)
            .and_then(|remote| remote.path.clone())
    }
    /// Ask Modrinth (by SHA-1, through the disk cache) for the icons of loaded
    /// rows that have none. Each file version is asked once per pane.
    fn resolve_remote_icons(&mut self, cx: &mut Context<Self>) {
        // GPUI tests run deterministically and offline: no network runtime here.
        if cfg!(test) || self.remote_task.is_some() || self.images_suspended {
            return;
        }
        let wanted: Vec<_> = self
            .rows
            .iter()
            .filter(|row| {
                row.entry.icon_path.is_none()
                    && !self
                        .remote_icons
                        .get(&row.entry.file_name)
                        .is_some_and(|remote| remote.stamp == row.entry.file_stamp)
            })
            .take(64)
            .map(|row| (row.entry.file_name.clone(), row.entry.file_stamp))
            .collect();
        if wanted.is_empty() {
            return;
        }
        for (name, stamp) in &wanted {
            self.remote_icons.insert(
                name.clone(),
                RemoteIcon {
                    stamp: *stamp,
                    path: None,
                },
            );
        }
        let store = self.store.clone();
        let paths = self.instances.paths().clone();
        let mut request = self.runtime.spawn(async move {
            let hashed = tokio::task::spawn_blocking(move || {
                wanted
                    .into_iter()
                    .filter_map(|(name, stamp)| {
                        store.sha1(&name).ok().map(|sha1| (name, stamp, sha1))
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .map_err(|_| "No se pudieron leer los archivos".to_string())?;
            let api = noxmera_core::mod_catalog::CatalogApi::new(&paths);
            let found = api
                .local_file_icons(
                    &paths,
                    hashed.iter().map(|(.., sha1)| sha1.clone()).collect(),
                )
                .await?;
            Ok::<_, String>(
                hashed
                    .into_iter()
                    .map(|(name, stamp, sha1)| (name, stamp, found.get(&sha1).cloned()))
                    .collect::<Vec<_>>(),
            )
        });
        self.remote_task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| {
                this.remote_task = None;
                match result {
                    Ok(Ok(found)) => {
                        let mut any = false;
                        for (name, stamp, path) in found {
                            any |= path.is_some();
                            this.remote_icons.insert(name, RemoteIcon { stamp, path });
                        }
                        if any {
                            this.load_icons(this.icon_range.clone(), cx);
                            this.update_detail_icon_source(cx);
                        }
                    }
                    Ok(Err(error)) => log::debug!("Catalog icons for local files: {error}"),
                    Err(_) => {}
                }
            });
        }));
    }
}
