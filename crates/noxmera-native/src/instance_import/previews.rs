//! Viewport-sized import artwork cache, using the same normalization as Change icon.
use super::*;
use std::ops::Range;

pub(super) struct Previews {
    pub images: HashMap<usize, Arc<RenderImage>>,
    failed: HashSet<usize>,
    retained: Range<usize>,
    generation: usize,
    task: Option<Task<()>>,
    pub cancel: Arc<AtomicBool>,
    visible: bool,
    pub visible_rows: Range<usize>,
}
impl Default for Previews {
    fn default() -> Self {
        Self {
            images: HashMap::new(),
            failed: HashSet::new(),
            retained: 0..0,
            generation: 0,
            task: None,
            cancel: Arc::new(AtomicBool::new(false)),
            visible: true,
            visible_rows: 0..0,
        }
    }
}
pub(super) fn normalized(
    icon: &SourceIcon,
    renderer: &gpui::SvgRenderer,
) -> Result<Vec<u8>, String> {
    let (bytes, extension) = instance_import::source_icon_bytes(icon)?;
    crate::instance_icons::normalize_data(&bytes, &extension, renderer)
}
impl ImportPanel {
    pub(super) fn clear_previews(&mut self, cx: &mut gpui::App) {
        self.previews.generation += 1;
        self.previews.cancel.store(true, Ordering::Relaxed);
        self.previews.retained = 0..0;
        self.previews.failed.clear();
        for (_, image) in self.previews.images.drain() {
            crate::images::release(image, cx);
        }
    }
    pub fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.previews.visible == visible {
            return;
        }
        self.previews.visible = visible;
        if !visible {
            self.clear_previews(cx);
        }
        cx.notify();
    }
    pub(super) fn ensure_previews(
        &mut self,
        rows: Range<usize>,
        columns: usize,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.previews.visible {
            return;
        }
        let start = rows.start.saturating_sub(1) * columns;
        let end = ((rows.end + 1) * columns)
            .min(self.report.instances.len())
            .min(start + 128);
        let range = start.min(end)..end;
        if self.previews.retained != range {
            self.previews.cancel.store(true, Ordering::Relaxed);
            self.previews.retained = range.clone();
            let evicted: Vec<_> = self
                .previews
                .images
                .keys()
                .copied()
                .filter(|i| !range.contains(i))
                .collect();
            for i in evicted {
                if let Some(image) = self.previews.images.remove(&i) {
                    crate::images::release(image, cx);
                }
            }
            self.previews.failed.retain(|i| range.contains(i));
        }
        self.load_previews(cx);
    }
    fn load_previews(&mut self, cx: &mut Context<Self>) {
        if self.previews.task.is_some() || self.busy || !self.previews.visible {
            return;
        }
        let requests: Vec<_> = self
            .previews
            .retained
            .clone()
            .filter_map(|i| {
                if self.previews.images.contains_key(&i) || self.previews.failed.contains(&i) {
                    return None;
                }
                let icon = self.report.instances.get(i)?.icon.clone()?;
                (!matches!(icon, SourceIcon::Builtin(_))).then_some((i, icon))
            })
            .collect();
        if requests.is_empty() {
            return;
        }
        let renderer = cx.svg_renderer().clone();
        let generation = self.previews.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.previews.cancel = cancel.clone();
        let work = cx.background_executor().spawn(async move {
            let mut output = Vec::new();
            for (index, icon) in requests {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let image = normalized(&icon, &renderer)
                    .and_then(|png| crate::images::decode_icon(png, 72));
                output.push((index, image));
            }
            output
        });
        self.previews.task = Some(cx.spawn(async move |this, cx| {
            let images = work.await;
            let _ = this.update(cx, |this, cx| {
                this.previews.task = None;
                for (i, image) in images {
                    if generation != this.previews.generation
                        || !this.previews.retained.contains(&i)
                    {
                        continue;
                    }
                    match image {
                        Ok(image) => {
                            this.previews
                                .images
                                .insert(i, Arc::new(RenderImage::new([image::Frame::new(image)])));
                        }
                        Err(_) => {
                            this.previews.failed.insert(i);
                        }
                    }
                }
                this.load_previews(cx);
                cx.notify();
            });
        }));
    }
}
