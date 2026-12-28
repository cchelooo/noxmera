//! One bounded image set per selected README; no HTTP or decoding during render.
use super::*;
use gpui::{DevicePixels, SvgSize, size};
use image::Limits;

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_RETAINED: usize = 24 * 1024 * 1024;

fn decode(bytes: Vec<u8>, renderer: &gpui::SvgRenderer) -> Result<image::RgbaImage, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Image too large".into());
    }
    if let Ok(format) = image::guess_format(&bytes) {
        let open = || {
            let mut reader = crate::images::reader(&bytes);
            reader.set_format(format);
            reader
        };
        let dimensions = open().into_dimensions().map_err(|e| e.to_string())?;
        if dimensions.0 == 0
            || dimensions.1 == 0
            || dimensions.0 > 8192
            || dimensions.1 > 8192
            || u64::from(dimensions.0) * u64::from(dimensions.1) > 8 * 1024 * 1024
        {
            return Err("Image dimensions too large".into());
        }
        let mut reader = open();
        let mut limits = Limits::default();
        limits.max_alloc = Some(32 * 1024 * 1024);
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        reader.limits(limits);
        let decoded = reader.decode().map_err(|e| e.to_string())?;
        drop(bytes);
        // image::thumbnail also enlarges small inputs. Keep native badge pixels.
        let mut rgba = if dimensions.0 > 1280 || dimensions.1 > 2048 {
            decoded.thumbnail(1280, 2048)
        } else {
            decoded
        }
        .into_rgba8();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        return Ok(rgba);
    }
    // Vector badges stay native. Do not allow embedded images or file resources.
    if bytes.len() > 512 * 1024 {
        return Err("SVG too large".into());
    }
    let source = std::str::from_utf8(&bytes).map_err(|_| "Invalid SVG")?;
    let document = roxmltree::Document::parse(source).map_err(|_| "Invalid SVG")?;
    if document.descendants().count() > 10_000
        || document.descendants().any(|node| {
            matches!(
                node.tag_name().name(),
                "image" | "feImage" | "foreignObject"
            ) || (node.tag_name().name() == "use"
                && node
                    .attributes()
                    .any(|a| a.name() == "href" && !a.value().starts_with('#')))
        })
    {
        return Err("Unsupported SVG resources".into());
    }
    let tree =
        usvg::Tree::from_data(&bytes, &usvg::Options::default()).map_err(|_| "Invalid SVG")?;
    let width = tree.size().width();
    let height = tree.size().height();
    let scale = (1280. / width).min(2048. / height).min(1.);
    let (width, height) = (
        (width * scale).ceil().max(1.) as u32,
        (height * scale).ceil().max(1.) as u32,
    );
    let svg = renderer.parse_svg(&bytes).map_err(|_| "Invalid SVG")?;
    let rendered = renderer
        .render_parsed(
            &svg,
            SvgSize::ExactSize(size(
                DevicePixels(width as i32),
                DevicePixels(height as i32),
            )),
        )
        .map_err(|_| "SVG unavailable")?;
    image::RgbaImage::from_raw(
        width,
        height,
        rendered.as_bytes(0).ok_or("Empty SVG")?.to_vec(),
    )
    .ok_or("Invalid SVG".into())
}

pub(super) fn display_size(picture: &description::Picture, width: f32, height: f32) -> (f32, f32) {
    let scale = picture
        .width
        .map_or(1., |v| v as f32 / width)
        .min(picture.height.map_or(1., |v| v as f32 / height))
        .min(1.);
    (width * scale, height * scale)
}
impl ModBrowser {
    pub(super) fn readme_picture(
        &self,
        index: usize,
        block: &Block,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use gpui::{Role, div, img, px, rgb};
        let picture = block.image.as_ref()?;
        let image = self
            .readme_images
            .get(&picture.url)
            .and_then(Option::as_ref);
        if let Some(&(image_width, image_height)) = self.readme_sizes.get(&picture.url) {
            let (width, height) = display_size(picture, image_width as f32, image_height as f32);
            let element = if let Some(link) = &picture.link {
                let link = link.clone();
                crate::ui::button::bare_control(
                    ("readme-image", index),
                    block.text.clone(),
                    false,
                    move |_, _, cx| cx.open_url(&link),
                    cx,
                )
                .p_0()
                .border_0()
                .role(Role::Link)
            } else {
                div().id(("readme-image", index)).role(Role::Image)
            };
            Some(
                element
                    .debug_selector(move || format!("readme-image-{index}"))
                    .aria_label(block.text.clone())
                    .w(px(width))
                    .max_w(gpui::relative(1.))
                    .aspect_ratio(width / height)
                    .flex_shrink_0()
                    .overflow_hidden()
                    .when_some(image, |element, image| {
                        element.child(
                            img(image.clone())
                                .size_full()
                                .object_fit(gpui::ObjectFit::Contain),
                        )
                    })
                    .into_any_element(),
            )
        } else if !block.text.is_empty() {
            Some(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(theme::palette(cx).muted))
                    .child(block.text.clone())
                    .into_any_element(),
            )
        } else {
            None
        }
    }
    fn apply_readme_image(
        &mut self,
        generation: u64,
        url: String,
        image: image::RgbaImage,
        cx: &mut Context<Self>,
    ) {
        if !self.images_enabled()
            || self.readme_generation != generation
            || !self
                .readme_images
                .get(&url)
                .is_some_and(|image| image.is_none())
        {
            return;
        }
        if image.len() <= MAX_RETAINED.saturating_sub(self.readme_bytes) {
            self.readme_bytes += image.len();
            self.readme_sizes.insert(url.clone(), image.dimensions());
            self.readme_images.insert(
                url,
                Some(Arc::new(RenderImage::new([image::Frame::new(image)]))),
            );
            cx.notify();
        }
    }
    pub(super) fn clear_readme_images(&mut self, cx: &mut gpui::App) {
        self.readme_sizes.clear();
        self.release_readme_images(cx);
    }
    /// Also the Mods tab's icons: every caller leaves that page, tab or view.
    pub(super) fn release_readme_images(&mut self, cx: &mut gpui::App) {
        self.release_mod_icons(cx);
        self.readme_generation = self.readme_generation.wrapping_add(1);
        self.readme_task = None;
        for image in self.readme_images.drain().filter_map(|(_, image)| image) {
            images::release(image, cx);
        }
        self.readme_bytes = 0;
    }
    pub(super) fn load_readme_images(&mut self, cx: &mut Context<Self>) {
        if !self.images_enabled() || self.readme_task.is_some() {
            return;
        }
        // Only the open tab's pictures: the description's or the gallery's.
        let blocks = match self.shown_tab() {
            details::Tab::Gallery => self.details.gallery.as_slice(),
            details::Tab::Description => match &self.description {
                Some(description) => description.blocks.as_slice(),
                None => return,
            },
            details::Tab::Versions | details::Tab::Mods | details::Tab::Changelog => return,
        };
        let mut urls = Vec::new();
        for picture in blocks
            .iter()
            .filter_map(|block| block.image.as_ref())
            .take(description::MAX_IMAGES)
        {
            if !self.readme_images.contains_key(&picture.url) {
                self.readme_images.insert(picture.url.clone(), None);
                urls.push(picture.url.clone());
            }
        }
        if urls.is_empty() {
            return;
        }
        let generation = self.readme_generation;
        let renderer = cx.svg_renderer().clone();
        let (sender, mut events) = tokio::sync::mpsc::channel(2);
        let mut request = self.runtime.spawn(async move {
            let mut pending = stream::iter(urls)
                .map(|url| {
                    let renderer = renderer.clone();
                    async move {
                        let image = match noxmera_core::network::public_image_bytes(&url, MAX_BYTES)
                            .await
                        {
                            Ok(bytes) => {
                                let mut work = crate::runtime::Request {
                                    handle: tokio::task::spawn_blocking(move || {
                                        decode(bytes, &renderer)
                                    }),
                                };
                                (&mut work.handle).await.ok().and_then(Result::ok)
                            }
                            Err(_) => None,
                        };
                        (url, image)
                    }
                })
                .buffer_unordered(2);
            while let Some(result) = pending.next().await {
                if sender.send(result).await.is_err() {
                    break;
                }
            }
        });
        self.readme_task = Some(cx.spawn(async move |this, cx| {
            while let Some((url, image)) = events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if let Some(image) = image {
                            this.apply_readme_image(generation, url, image, cx);
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = (&mut request.handle).await;
            let _ = this.update(cx, |this, _| {
                if this.readme_generation == generation {
                    this.readme_task = None;
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{IntoElement, Render, div, px};
    #[test]
    fn raster_and_svg_readme_images_preserve_shape_color_and_decoder_limits() {
        let renderer = gpui::SvgRenderer::new(Arc::new(()));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2400, 1200, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let raster = decode(bytes.into_inner(), &renderer).unwrap();
        assert_eq!(raster.dimensions(), (1280, 640));
        assert_eq!(raster.get_pixel(100, 100).0, [30, 20, 10, 255]);
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(218, 41)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(
            decode(bytes.into_inner(), &renderer).unwrap().dimensions(),
            (218, 41)
        );
        let svg = decode(br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="40"><rect width="200" height="40" fill="#0a141e"/></svg>"##.to_vec(), &renderer).unwrap();
        assert_eq!(svg.dimensions(), (200, 40));
        assert_eq!(svg.get_pixel(10, 10).0, [30, 20, 10, 255]);
        for svg in [
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///private.png"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><use href="https://example.com/external.svg#shape"/></svg>"#,
        ] {
            assert!(decode(svg.as_bytes().to_vec(), &renderer).is_err());
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(8193, 1)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        assert!(decode(bytes.into_inner(), &renderer).is_err());
        assert!(decode(vec![0; MAX_BYTES + 1], &renderer).is_err());
        let picture = description::Picture {
            url: String::new(),
            link: None,
            width: None,
            height: Some(42),
            row: 0,
            alignment: description::Alignment::Start,
        };
        assert_eq!(display_size(&picture, 600., 120.), (210., 42.));
    }

    /// Lets the fixture transfer end and waits for it. It creates its instance on
    /// another thread: a test that returned first deleted the temporary folder
    /// under it, which Windows reported as "Access is denied (os error 5)".
    fn finish_transfer(
        finish: tokio::sync::oneshot::Sender<()>,
        browser: &Entity<ModBrowser>,
        cx: &mut gpui::TestAppContext,
    ) {
        use std::time::{Duration, Instant};
        finish.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.run_until_parked();
            if browser.read_with(cx, |browser, _| !browser.installing) {
                break;
            }
            assert!(Instant::now() < deadline, "Fixture transfer did not finish");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    struct ReadmeOnly(Entity<ModBrowser>);
    impl Render for ReadmeOnly {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .flex()
                .child(self.0.update(cx, |browser, cx| browser.readme(window, cx)))
        }
    }
    #[gpui::test]
    fn inactive_catalog_reclaims_pixels_keeps_layout_and_resumes_without_losing_downloads(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::time::Duration;
        // The synthetic image bypasses parsing below; the loader rejects this
        // address before doing any network IO when we exercise resumption.
        const URL: &str = "https://127.0.0.1/image.png";
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let (finish, receiver) = tokio::sync::oneshot::channel();
        let mut receiver = Some(receiver);
        let mut browser_entity = None;
        let mut download = None;
        let window = cx.open_window(size(px(600.), px(420.)), |window, cx| {
            let browser = cx.new(|cx| {
                let (mut browser, control) = ModBrowser::fixture_catalog_download(
                    InstanceStore::new(noxmera_core::LauncherPaths::new(root.path())),
                    NetworkRuntime::new().unwrap(),
                    receiver.take().unwrap(),
                    window,
                    cx,
                );
                download = Some(control);
                let mut blocks =
                    description::parse("![Comparison](https://example.com/image.png)", false);
                blocks[0].image.as_mut().unwrap().url = URL.into();
                browser.description = Some(Description {
                    blocks,
                    versions: Arc::from([]),
                    truncated: false,
                });
                browser.readme_images.insert(URL.into(), None);
                browser.apply_readme_image(
                    browser.readme_generation,
                    URL.into(),
                    image::RgbaImage::new(1280, 1024),
                    cx,
                );
                let project = Project {
                    id: "fixture".into(),
                    title: "Fixture".into(),
                    summary: String::new(),
                    author: String::new(),
                    icon: None,
                    url: String::new(),
                    ..Default::default()
                };
                browser.selected = Some(project.clone());
                browser.rows.insert(
                    0,
                    1,
                    [Row {
                        project,
                        image: Some(Arc::new(RenderImage::new([image::Frame::new(
                            image::RgbaImage::new(40, 40),
                        )]))),
                    }],
                );
                browser.visible_range = 0..1;
                browser.icon_range = 0..1;
                browser.active_query = "fixture search".into();
                browser.version = Some("chosen-version".into());
                browser.queue.push(ChosenMod {
                    provider: Provider::Modrinth,
                    project: "fixture".into(),
                    version: "chosen-version".into(),
                    title: "Fixture".into(),
                    icon: None,
                });
                browser
            });
            browser_entity = Some(browser.clone());
            ReadmeOnly(browser)
        });
        let browser = browser_entity.unwrap();
        window
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        let weak = browser.read_with(cx, |browser, _| {
            assert!(browser.window_active);
            assert_eq!(browser.readme_bytes, 1280 * 1024 * 4);
            Arc::downgrade(browser.readme_images[URL].as_ref().unwrap())
        });
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let before = visual.debug_bounds("readme-image-0").unwrap();
        // A short switch retains pixels. Returning cancels the old deadline.
        visual.deactivate_window();
        cx.executor().advance_clock(Duration::from_secs(20));
        cx.run_until_parked();
        assert!(weak.upgrade().is_some());
        window
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(15));
        cx.run_until_parked();
        assert!(weak.upgrade().is_some());
        // A complete inactive period reclaims allocations and the GPU atlas.
        let generation = browser.read_with(cx, |browser, _| browser.readme_generation);
        visual.deactivate_window();
        cx.executor().advance_clock(Duration::from_secs(31));
        cx.run_until_parked();
        assert_eq!(visual.debug_bounds("readme-image-0").unwrap(), before);
        assert!(
            weak.upgrade().is_none(),
            "README pixels must be freed, not merely hidden"
        );
        browser.update(cx, |browser, cx| {
            assert!(browser.visible && browser.images_suspended);
            assert_eq!(browser.readme_bytes, 0);
            assert!(browser.readme_images.is_empty());
            assert!(browser.rows.get(0).unwrap().image.is_none());
            assert!(browser.icon_task.is_none() && browser.readme_task.is_none());
            assert!(browser.inactive_task.is_none());
            assert_eq!(browser.active_query, "fixture search");
            assert_eq!(browser.selected.as_ref().unwrap().id, "fixture");
            assert_eq!(browser.version.as_deref(), Some("chosen-version"));
            assert_eq!(browser.queue[0].project, "fixture");
            assert!(browser.installing);
            browser.apply_readme_image(generation, URL.into(), image::RgbaImage::new(32, 16), cx);
            browser.load_icons(cx);
            browser.load_readme_images(cx);
            assert!(browser.readme_images.is_empty());
            assert!(browser.icon_task.is_none() && browser.readme_task.is_none());
            // Navigation cannot reload an inactive catalog or leave an idle timer.
            browser.visible(false, cx);
            browser.visible(true, cx);
            assert!(browser.inactive_task.is_none());
        });
        assert!(!download.unwrap().is_aborted());
        window
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        browser.update(cx, |browser, cx| {
            assert!(!browser.images_suspended);
            assert!(browser.readme_images.contains_key(URL));
            // Simulate the fresh result; no HTTP is needed to prove restoration.
            browser.readme_task = None;
            browser.apply_readme_image(
                browser.readme_generation,
                URL.into(),
                image::RgbaImage::new(1280, 1024),
                cx,
            );
            assert_eq!(browser.readme_bytes, 1280 * 1024 * 4);
        });
        cx.run_until_parked();
        assert_eq!(visual.debug_bounds("readme-image-0").unwrap(), before);
        // The transfer completes even with its catalog suspended.
        visual.deactivate_window();
        cx.executor().advance_clock(Duration::from_secs(31));
        cx.run_until_parked();
        finish_transfer(finish, &browser, cx);
    }

    #[gpui::test]
    fn centered_readme_buttons_share_a_row_and_wrap_only_when_needed(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let (finish, receiver) = tokio::sync::oneshot::channel();
        let mut receiver = Some(receiver);
        let window = cx.open_window(size(px(600.), px(420.)), |window, cx| {
            ReadmeOnly(cx.new(|cx| {
                let (mut browser, _) = ModBrowser::fixture_catalog_download(
                    InstanceStore::new(noxmera_core::LauncherPaths::new(root.path())), NetworkRuntime::new().unwrap(), receiver.take().unwrap(), window, cx);
                let source = format!("<p align='center'>{}</p>", (0..4).map(|i| format!("<a href='https://example.com/{i}'><img src='https://example.com/{i}.png' alt='Button {i}'></a>\n")).collect::<String>());
                browser.description = Some(Description { blocks: description::parse(&source, true), versions: Arc::from([]), truncated: false });
                for i in 0..4 {
                    let url = format!("https://example.com/{i}.png");
                    browser.readme_images.insert(url.clone(), None);
                    browser.apply_readme_image(browser.readme_generation, url, image::RgbaImage::new(64,64), cx);
                }
                browser
            }))
        });
        cx.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        let selectors = [
            "readme-image-0",
            "readme-image-1",
            "readme-image-2",
            "readme-image-3",
        ];
        let bounds = selectors.map(|selector| visual.debug_bounds(selector).unwrap());
        for pair in bounds.windows(2) {
            assert_eq!(pair[0].top(), pair[1].top());
            assert_eq!(pair[1].left() - pair[0].right(), px(4.));
        }
        let row = visual.debug_bounds("readme-image-row-0").unwrap();
        assert!(
            (f32::from(bounds[0].left() - row.left()) - f32::from(row.right() - bounds[3].right()))
                .abs()
                < 1.
        );
        visual.simulate_resize(size(px(200.), px(420.)));
        let narrow = selectors.map(|selector| visual.debug_bounds(selector).unwrap());
        assert_eq!(narrow[0].top(), narrow[1].top());
        assert!(narrow[2].top() > narrow[0].top());
        assert_eq!(narrow[2].top(), narrow[3].top());
        for bounds in narrow {
            assert_eq!(bounds.size, size(px(64.), px(64.)));
        }
        let browser = window.read_with(cx, |view, _| view.0.clone()).unwrap();
        finish_transfer(finish, &browser, cx);
    }
    #[gpui::test]
    fn readme_images_fit_narrow_panels_and_discard_old_or_hidden_results(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.executor().allow_parking();
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let (finish, receiver) = tokio::sync::oneshot::channel();
        let mut receiver = Some(receiver);
        let mut browser_entity = None;
        let window = cx.open_window(size(px(600.), px(420.)), |window, cx| {
            let browser = cx.new(|cx| {
                let (mut browser, _) = ModBrowser::fixture_catalog_download(
                    InstanceStore::new(noxmera_core::LauncherPaths::new(root.path())),
                    NetworkRuntime::new().unwrap(),
                    receiver.take().unwrap(),
                    window,
                    cx,
                );
                browser.description = Some(Description {
                    blocks: description::parse(
                        "![Comparison](https://example.com/image.png)",
                        false,
                    ),
                    versions: Arc::from([]),
                    truncated: false,
                });
                browser
                    .readme_images
                    .insert("https://example.com/image.png".into(), None);
                browser.apply_readme_image(
                    browser.readme_generation,
                    "https://example.com/image.png".into(),
                    image::RgbaImage::new(1000, 500),
                    cx,
                );
                browser
            });
            browser_entity = Some(browser.clone());
            ReadmeOnly(browser)
        });
        let browser = browser_entity.unwrap();
        cx.run_until_parked();
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        for width in [600., 260.] {
            visual.simulate_resize(size(px(width), px(420.)));
            let bounds = visual.debug_bounds("readme-image-0").unwrap();
            assert!(bounds.size.width <= px(width - 24.));
            assert!(
                (f32::from(bounds.size.width) / f32::from(bounds.size.height) - 2.).abs() < 0.01
            );
        }
        let old = browser.read_with(cx, |browser, _| {
            browser.readme_images["https://example.com/image.png"]
                .clone()
                .unwrap()
        });
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        browser.update(cx, |browser, cx| {
            let old_generation = browser.readme_generation;
            browser.visible(false, cx);
            assert!(browser.readme_task.is_none());
            assert!(browser.readme_images.is_empty());
            browser.apply_readme_image(
                old_generation,
                "https://example.com/image.png".into(),
                image::RgbaImage::new(10, 10),
                cx,
            );
            assert!(browser.readme_images.is_empty());
            browser.visible = true;
            browser
                .readme_images
                .insert("https://example.com/image.png".into(), None);
            browser.apply_readme_image(
                old_generation,
                "https://example.com/image.png".into(),
                image::RgbaImage::new(10, 10),
                cx,
            );
            assert!(browser.readme_images["https://example.com/image.png"].is_none());
            browser.readme_bytes = MAX_RETAINED;
            browser.apply_readme_image(
                browser.readme_generation,
                "https://example.com/image.png".into(),
                image::RgbaImage::new(10, 10),
                cx,
            );
            assert!(browser.readme_images["https://example.com/image.png"].is_none());
            browser.clear_readme_images(cx);
        });
        cx.run_until_parked();
        window
            .update(cx, |_, window, _| {
                assert!(!window.has_image_atlas_entry(&old))
            })
            .unwrap();
        finish_transfer(finish, &browser, cx);
    }

    #[test]
    #[ignore = "Optional live Modrinth README and image downloads, without user data"]
    fn live_sodium_readme_images() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let source: serde_json::Value = noxmera_core::network::json(
                noxmera_core::network::client().get("https://api.modrinth.com/v2/project/sodium"),
            )
            .await
            .unwrap();
            let blocks = description::parse(source["body"].as_str().unwrap(), false);
            let renderer = gpui::SvgRenderer::new(Arc::new(()));
            let mut images = 0;
            for picture in blocks.iter().filter_map(|b| b.image.as_ref()) {
                let bytes = noxmera_core::network::public_image_bytes(&picture.url, MAX_BYTES)
                    .await
                    .unwrap();
                let image = decode(bytes, &renderer).unwrap();
                assert!(image.width() <= 1280 && image.height() <= 2048);
                images += 1;
            }
            assert!(images >= 3);
            println!("Sodium README: {images} images downloaded and decoded");
        });
    }
}
