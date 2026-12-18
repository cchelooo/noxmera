//! Optional browse filters are independent from the real installation target.
use super::*;
use gpui::{Div, div, px, rgb};
use noxmera_core::minecraft;

struct VersionOption {
    item: OptionItem,
    release: bool,
}

pub(super) struct CatalogFilters {
    pub(super) category_select: Entity<Select>,
    /// Chosen categories in click order (required, or excluded).
    pub(super) categories: Vec<mod_catalog::CategoryTerm>,
    pub(super) category_task: Option<Task<()>>,
    pub(super) loading_categories: bool,
    pub(super) category_error: Option<String>,
    minecraft: Option<String>,
    loader: Option<String>,
    minecraft_select: Entity<Select>,
    loader_select: Entity<Select>,
    versions: Vec<VersionOption>,
    include_non_releases: bool,
    pub(super) environment_select: Entity<Select>,
    /// Client or server mods (Modrinth mods only).
    pub(super) environment: Option<mod_catalog::Environment>,
    /// Hide results already installed in the target instance (no new search).
    pub(super) hide_installed: bool,
    pub(super) task: Option<Task<()>>,
    pub(super) loading: bool,
    error: Option<String>,
}
impl CatalogFilters {
    fn minecraft_items(&self, current: Option<&str>) -> Vec<OptionItem> {
        std::iter::once(OptionItem::new(String::new(), "All versions".into()))
            .chain(
                self.versions
                    .iter()
                    .filter(|version| {
                        version.release
                            || self.include_non_releases
                            || current == Some(version.item.value.as_str())
                    })
                    .map(|version| version.item.clone()),
            )
            .collect()
    }
    pub(super) fn new(cx: &mut Context<ModBrowser>) -> Self {
        let category_select = cx.new(|cx| Select::multi("Category", "Search categories…", cx));
        category_select.update(cx, |select, cx| {
            select.set_items(
                vec![OptionItem::new(String::new(), "All categories".into())],
                Some(String::new()),
                cx,
            );
        });
        let minecraft_select =
            cx.new(|cx| Select::with_search("Minecraft", "Search versions…", cx));
        minecraft_select.update(cx, |select, cx| {
            select.set_items(
                vec![OptionItem::new(String::new(), "All versions".into())],
                Some(String::new()),
                cx,
            );
        });
        let loader_select = cx.new(|cx| Select::with_search("Modloader", "Search loaders…", cx));
        loader_select.update(cx, |select, cx| {
            select.set_items(loader_items(true), Some(String::new()), cx)
        });
        let environment_select = cx.new(|cx| Select::new("Environment", cx));
        environment_select.update(cx, |select, cx| {
            select.set_items(
                [
                    ("", "All environments"),
                    ("client", "Client"),
                    ("server", "Server"),
                ]
                .map(|(id, label)| OptionItem::new(id.into(), label.into()))
                .to_vec(),
                Some(String::new()),
                cx,
            )
        });
        Self {
            environment_select,
            environment: None,
            hide_installed: false,
            category_select,
            categories: Vec::new(),
            category_task: None,
            loading_categories: false,
            category_error: None,
            minecraft: None,
            loader: None,
            minecraft_select,
            loader_select,
            versions: vec![],
            include_non_releases: false,
            task: None,
            loading: false,
            error: None,
        }
    }
}
fn loader_items(applicable: bool) -> Vec<OptionItem> {
    let mut items = vec![OptionItem::new(
        String::new(),
        if applicable {
            "All loaders"
        } else {
            "Not applicable"
        }
        .into(),
    )];
    if applicable {
        items.extend(
            [
                ("fabric", "Fabric"),
                ("forge", "Forge"),
                ("neoforge", "NeoForge"),
            ]
            .map(|(id, label)| OptionItem::new(id.into(), label.into())),
        );
    }
    items
}
fn supports_loader(kind: BrowseType) -> bool {
    matches!(kind, BrowseType::Mod | BrowseType::Modpack)
}
impl ModBrowser {
    /// Modrinth publishes where a mod runs; CurseForge does not.
    fn environment_applies(&self) -> bool {
        self.provider == Provider::Modrinth && self.browse_type() == Some(BrowseType::Mod)
    }
    pub(super) fn environment_filter(&self) -> Option<mod_catalog::Environment> {
        self.filters
            .environment
            .filter(|_| self.environment_applies())
    }
    pub(super) fn change_environment(&mut self, value: &str, cx: &mut Context<Self>) {
        let environment = match value {
            "client" => Some(mod_catalog::Environment::Client),
            "server" => Some(mod_catalog::Environment::Server),
            _ => None,
        };
        if self.working || self.filters.environment == environment {
            return;
        }
        self.filters.environment = environment;
        self.reset_selection(cx);
        self.search(0, cx);
    }
    /// Installed results are known only when installing into one instance.
    pub(super) fn can_hide_installed(&self) -> bool {
        !self.name.is_empty() && (self.explorer.is_none() || self.installs_to_instance())
    }
    pub(super) fn hides_installed(&self) -> bool {
        self.filters.hide_installed && self.can_hide_installed()
    }
    pub(in crate::mod_browser) fn browse_compatibility(&self) -> BrowseCompatibility {
        let Some(explorer) = self.explorer.as_ref() else {
            return self
                .compatibility
                .as_ref()
                .map(BrowseCompatibility::from_instance_filter)
                .unwrap_or_default();
        };
        let mut filter =
            if let Some(instance) = explorer.selected.and_then(|i| explorer.instances.get(i)) {
                BrowseCompatibility::from_instance_filter(&Compatibility::from_instance(instance))
            } else {
                BrowseCompatibility {
                    minecraft: self.filters.minecraft.clone(),
                    loader: self.filters.loader.clone(),
                }
            };
        if !supports_loader(explorer.kind) {
            filter.loader = None;
        }
        filter
    }
    pub(in crate::mod_browser) fn sync_catalog_filters(&mut self, cx: &mut Context<Self>) {
        let effective = self.browse_compatibility();
        let items = self.filters.minecraft_items(effective.minecraft.as_deref());
        self.filters.minecraft_select.update(cx, |select, cx| {
            select.set_items(
                items,
                Some(effective.minecraft.clone().unwrap_or_default()),
                cx,
            );
            if let Some(version) = &effective.minecraft {
                select.ensure_item(OptionItem::new(version.clone(), version.clone()), cx);
            }
            select.set_selected(Some(effective.minecraft.clone().unwrap_or_default()), cx);
        });
        self.filters.loader_select.update(cx, |select, cx| {
            select.set_items(
                loader_items(self.browse_type().is_some_and(supports_loader)),
                Some(effective.loader.unwrap_or_default()),
                cx,
            );
        });
    }

    fn toggle_non_release_versions(&mut self, cx: &mut Context<Self>) {
        if self.working
            || self.filters.loading
            || self
                .explorer
                .as_ref()
                .is_none_or(|explorer| explorer.selected.is_some())
        {
            return;
        }
        self.filters.include_non_releases = !self.filters.include_non_releases;
        let reset = !self.filters.include_non_releases
            && self.filters.minecraft.as_ref().is_some_and(|id| {
                self.filters
                    .versions
                    .iter()
                    .any(|version| &version.item.value == id && !version.release)
            });
        if reset {
            self.filters.minecraft = None;
            self.reset_selection(cx);
        }
        self.sync_catalog_filters(cx);
        if reset {
            self.search(0, cx);
        }
        cx.notify();
    }
    pub(super) fn change_manual_filter(
        &mut self,
        minecraft: bool,
        value: String,
        cx: &mut Context<Self>,
    ) {
        if self.working
            || self.explorer.as_ref().is_none_or(|e| e.selected.is_some())
            || (!minecraft && !self.browse_type().is_some_and(supports_loader))
        {
            return;
        }
        let selected = (!value.is_empty()).then_some(value);
        let field = if minecraft {
            &mut self.filters.minecraft
        } else {
            &mut self.filters.loader
        };
        if *field == selected {
            return;
        }
        *field = selected;
        self.reset_selection(cx);
        self.sync_catalog_filters(cx);
        self.search(0, cx);
    }
    pub(super) fn load_catalog_filters(&mut self, cx: &mut Context<Self>) {
        let filters = &self.filters;
        for (minecraft, select) in [
            (true, filters.minecraft_select.clone()),
            (false, filters.loader_select.clone()),
        ] {
            self._subscriptions.push(cx.subscribe(
                &select,
                move |this, _, selection: &Selection, cx| {
                    this.change_manual_filter(minecraft, selection.0.clone(), cx);
                },
            ));
        }
        self._subscriptions.push(cx.subscribe(
            &self.filters.environment_select,
            |this, _, selection: &Selection, cx| this.change_environment(&selection.0, cx),
        ));
        // Tests run offline: this starts in the constructor, before a fixture can cancel
        // it, and a late answer wakes GPUI's test scheduler from the network thread.
        if !cfg!(test) {
            self.refresh_catalog_versions(cx);
        }
    }
    fn refresh_catalog_versions(&mut self, cx: &mut Context<Self>) {
        let filters = &mut self.filters;
        filters.task = None;
        filters.loading = true;
        filters.error = None;
        let task = self.run(
            async { minecraft::version_catalog().await },
            |this, result, cx| {
                this.filters.loading = false;
                match result {
                    Ok(catalog) => {
                        // Retain only selector labels/IDs; URLs and manifest metadata are dropped.
                        this.filters.versions = catalog
                            .versions
                            .into_iter()
                            .map(|version| {
                                let label = if version.version_type == "release" {
                                    version.id.clone()
                                } else {
                                    format!("{} | {}", version.id, version.version_type)
                                };
                                VersionOption {
                                    item: OptionItem::new(version.id, label),
                                    release: version.version_type == "release",
                                }
                            })
                            .collect();
                    }
                    Err(error) => this.filters.error = Some(crate::i18n::message(cx, &error)),
                }
                this.sync_catalog_filters(cx);
            },
            cx,
        );
        self.filters.task = Some(task);
    }
    pub(super) fn catalog_filter_controls(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let locked = self.working || self.explorer.as_ref().is_none_or(|e| e.selected.is_some());
        let loader_applicable = self.browse_type().is_some_and(supports_loader);
        self.filters.minecraft_select.update(cx, |select, cx| {
            select.set_disabled(locked || self.filters.loading, cx)
        });
        self.filters.loader_select.update(cx, |select, cx| {
            select.set_disabled(locked || !loader_applicable, cx)
        });
        let mut row = div()
            .debug_selector(|| "catalog-filter-controls".into())
            .flex()
            .flex_wrap()
            .items_end()
            .gap_2()
            .flex_shrink_0();
        let exclusions = self.provider.excludes_categories();
        for (label, select, preferred) in [
            ("Category", self.filters.category_select.clone(), 200.),
            ("Minecraft", self.filters.minecraft_select.clone(), 170.),
            ("Modloader", self.filters.loader_select.clone(), 170.),
        ] {
            let mut caption = div()
                .id(label)
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(crate::i18n::text(cx, label));
            if label == "Category" && exclusions {
                let hint = crate::i18n::text(cx, "Click once to require, twice to exclude.");
                caption = caption
                    .tooltip(crate::ui::tooltip::description(hint.to_string()))
                    .tooltip_show_delay(crate::ui::tooltip::DELAY);
            }
            row = row.child(
                div()
                    // Widths grow with the text size; the row wraps when they do not fit.
                    .w(px(width.min(crate::ui::typography::grow(preferred))))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(caption)
                    .child(select),
            );
        }
        if self.environment_applies() {
            self.filters
                .environment_select
                .update(cx, |select, cx| select.set_disabled(self.working, cx));
            let hint = crate::i18n::localized_format!(
                cx,
                "Client: runs on your PC and servers do not need it. Server: works on a server. Modrinth only.",
                "Cliente: va en tu PC y los servidores no lo necesitan. Servidor: funciona en un servidor. Solo Modrinth."
            );
            row = row.child(
                div()
                    .debug_selector(|| "catalog-environment".into())
                    .w(px(width.min(crate::ui::typography::grow(170.))))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .id("catalog-environment-caption")
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.muted))
                            .tooltip(crate::ui::tooltip::description(hint))
                            .tooltip_show_delay(crate::ui::tooltip::DELAY)
                            .child(crate::i18n::text(cx, "Environment")),
                    )
                    .child(self.filters.environment_select.clone()),
            );
        }
        if self.can_hide_installed() {
            row = row.child(
                crate::ui::button::checkbox(
                    "catalog-hide-installed",
                    crate::i18n::localized_format!(cx, "Hide installed", "Ocultar instalados"),
                    self.filters.hide_installed,
                    self.working,
                    |this, _, cx| {
                        this.filters.hide_installed = !this.filters.hide_installed;
                        cx.notify();
                    },
                    cx,
                )
                .debug_selector(|| "catalog-hide-installed".into())
                .h(px(crate::ui::input::FIELD_HEIGHT))
                .flex_shrink_0(),
            );
        }
        row = row.child(
            crate::ui::button::checkbox(
                "catalog-non-release-versions",
                crate::i18n::localized_format!(
                    cx,
                    "Snapshots and other versions",
                    "Snapshots y otras versiones"
                ),
                self.filters.include_non_releases,
                locked || self.filters.loading,
                |this, _, cx| this.toggle_non_release_versions(cx),
                cx,
            )
            .debug_selector(|| "catalog-non-release-versions".into())
            .h(px(crate::ui::input::FIELD_HEIGHT))
            .flex_shrink_0(),
        );
        if let Some(explorer) = self
            .explorer
            .as_ref()
            .filter(|e| e.kind == BrowseType::Modpack)
        {
            row = row.child(
                crate::ui::button::checkbox(
                    "modpack-optional",
                    crate::i18n::localized_format!(
                        cx,
                        "Include optional files",
                        "Incluir archivos opcionales"
                    ),
                    explorer.include_optional,
                    self.working || self.merge.is_some(),
                    |this, _, cx| {
                        if let Some(explorer) = &mut this.explorer {
                            explorer.include_optional = !explorer.include_optional;
                        }
                        cx.notify();
                    },
                    cx,
                )
                .debug_selector(|| "modpack-optional".into())
                .h(px(crate::ui::input::FIELD_HEIGHT))
                .flex_shrink_0(),
            );
        }
        self.filters.category_select.update(cx, |select, cx| {
            select.set_disabled(
                self.working
                    || self.filters.loading_categories
                    || self.filters.category_error.is_some(),
                cx,
            )
        });
        if self.filters.loading_categories {
            row = row.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, "Loading categories…")),
            );
        }
        if let Some(error) = &self.filters.category_error {
            row = row.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.warning))
                            .child(crate::i18n::shown(cx, &error)),
                    )
                    .child(button(
                        "retry-categories",
                        crate::i18n::text(cx, "Reintentar"),
                        self.working,
                        |this, _, cx| this.refresh_categories(cx),
                        cx,
                    )),
            );
        }
        // Active categories as removable chips on their own line; nothing when empty.
        let marked = self.filters.category_select.read(cx).marked_labels();
        if !marked.is_empty() {
            let mut chips = div()
                .debug_selector(|| "catalog-category-chips".into())
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1();
            for (index, (value, label, excluded)) in marked.into_iter().enumerate() {
                let remaining: Vec<(String, bool)> = self
                    .filters
                    .categories
                    .iter()
                    .filter(|term| term.id != value)
                    .map(|term| (term.id.clone(), term.exclude))
                    .collect();
                let text = if excluded {
                    format!("−{label}")
                } else {
                    label
                };
                chips = chips.child(
                    crate::ui::button::control(
                        ("category-chip", index),
                        format!("{}: {text}", crate::i18n::text(cx, "Remove filter")),
                        self.working,
                        move |this, _, cx| this.set_categories(remaining.clone(), cx),
                        cx,
                    )
                    .h(px(28.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(if excluded { p.danger } else { p.text }))
                    .child(text)
                    .child(div().text_color(rgb(p.muted)).child("✕")),
                );
            }
            chips = chips.child(
                crate::ui::button::bare_control(
                    "category-chips-clear",
                    crate::i18n::text(cx, "Clear filters"),
                    self.working,
                    |this, _, cx| this.set_categories(Vec::new(), cx),
                    cx,
                )
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(p.muted))
                .child(crate::i18n::text(cx, "Clear filters")),
            );
            row = row.child(chips);
        }

        if self.filters.loading {
            row = row.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, "Loading Minecraft versions…")),
            );
        }
        if let Some(error) = &self.filters.error {
            row = row.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.warning))
                            .child(crate::i18n::shown(cx, &error)),
                    )
                    .child(button(
                        "retry-catalog-versions",
                        crate::i18n::text(cx, "Reintentar"),
                        self.working,
                        |this, _, cx| this.refresh_catalog_versions(cx),
                        cx,
                    )),
            );
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, point, size};

    fn fixture(
        root: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<ModBrowser>,
    ) -> ModBrowser {
        let mut browser = ModBrowser::new(
            InstanceStore::new(noxmera_core::LauncherPaths::new(root)),
            "Fixture".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            ContentKind::Mod,
            window,
            cx,
        );
        browser.operation = None;
        browser.api = None;
        browser.loading = false;
        browser.compatibility = Some(Compatibility {
            kind: ContentKind::Mod,
            minecraft: "1.21.1".into(),
            loader: "fabric".into(),
        });
        browser.sync_catalog_filters(cx);
        browser.filters.category_select.update(cx, |select, cx| {
            select.set_items(
                vec![
                    OptionItem::new(String::new(), "All categories".into()),
                    OptionItem::new("technology".into(), "Technology".into()),
                ],
                Some(String::new()),
                cx,
            );
        });
        browser
    }
    fn setup(cx: &mut TestAppContext, root: &std::path::Path) {
        cx.update(|cx| {
            let mut theme = theme::Theme::default_at(root);
            theme.language = theme::Language::English;
            cx.set_global(theme);
            cx.set_global(crate::settings::Preferences(Default::default()));
            crate::ui::input::init(cx);
        });
    }
    #[gpui::test]
    fn non_release_checkbox_defaults_off_filters_options_and_clears_hidden_selection(
        cx: &mut TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(size(px(1100.), px(740.)), |window, cx| {
            let mut browser = ModBrowser::new_catalog(
                InstanceStore::new(noxmera_core::LauncherPaths::new(root.path())),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                Provider::Modrinth,
                window,
                cx,
            );
            browser.operation = None;
            browser.api = None;
            browser.loading = false;
            browser.filters.task = None;
            browser.filters.loading = false;
            browser.filters.category_task = None;
            browser.filters.loading_categories = false;
            browser.filters.versions = [
                ("1.21.1", true),
                ("25w21a", false),
                ("1.21.6-rc1", false),
                ("b1.7.3", false),
                ("a1.2.6", false),
            ]
            .into_iter()
            .map(|(id, release)| VersionOption {
                item: OptionItem::new(id.into(), id.into()),
                release,
            })
            .collect();
            browser.sync_catalog_filters(cx);
            browser
        });
        view.read_with(cx, |browser, _| {
            assert!(!browser.filters.include_non_releases);
            assert_eq!(
                browser
                    .filters
                    .minecraft_items(None)
                    .iter()
                    .map(|item| item.value.as_str())
                    .collect::<Vec<_>>(),
                ["", "1.21.1"]
            );
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = VisualTestContext::from_window(view.into(), cx);
        let check = visual.debug_bounds("catalog-non-release-versions").unwrap();
        let loader = visual.debug_bounds("select-trigger-Modloader").unwrap();
        assert!(check.left() >= loader.right());
        assert_eq!(check.top(), loader.top());
        visual.simulate_click(check.center(), Default::default());
        view.update(cx, |browser, _, cx| {
            assert!(browser.filters.include_non_releases);
            assert_eq!(browser.filters.minecraft_items(None).len(), 6);
            browser.change_manual_filter(true, "25w21a".into(), cx);
            assert_eq!(browser.filters.minecraft.as_deref(), Some("25w21a"));
        })
        .unwrap();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let check = visual.debug_bounds("catalog-non-release-versions").unwrap();
        visual.simulate_click(check.center(), Default::default());
        view.read_with(cx, |browser, _| {
            assert!(!browser.filters.include_non_releases);
            assert!(browser.filters.minecraft.is_none());
            assert!(browser.browse_compatibility().minecraft.is_none());
            assert_eq!(browser.filters.minecraft_items(None).len(), 2);
        })
        .unwrap();
        view.update(cx, |browser, _, cx| {
            browser.explorer = None;
            browser.compatibility = Some(Compatibility {
                kind: ContentKind::Mod,
                minecraft: "25w21a".into(),
                loader: "fabric".into(),
            });
            browser.sync_catalog_filters(cx);
            browser.toggle_non_release_versions(cx); // Fixed instance targets cannot be changed.
            assert!(!browser.filters.include_non_releases);
            assert_eq!(
                browser.browse_compatibility().minecraft.as_deref(),
                Some("25w21a")
            );
            assert_eq!(browser.filters.minecraft_items(Some("25w21a")).len(), 3);
        })
        .unwrap();
    }
    #[gpui::test]
    fn instance_categories_preserve_target_queue_and_cancel_stale_searches(
        cx: &mut TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let window = cx.open_window(size(px(1100.), px(740.)), |window, cx| {
            fixture(root.path(), window, cx)
        });
        let category = window
            .read_with(cx, |b, _| b.filters.category_select.clone())
            .unwrap();
        let generation = window
            .update(cx, |b, _, cx| {
                b.queue.push(ChosenMod {
                    provider: Provider::Modrinth,
                    project: "queued".into(),
                    version: "v1".into(),
                    title: "Queued mod".into(),
                    icon: None,
                });
                b.rows.insert(
                    0,
                    1,
                    [Row {
                        project: Project {
                            id: "old".into(),
                            title: "Old result".into(),
                            summary: String::new(),
                            author: String::new(),
                            icon: None,
                            url: String::new(),
                            ..Default::default()
                        },
                        image: None,
                    }],
                );
                let generation = b.search_generation;
                category.update(cx, |_, cx| {
                    cx.emit(Marks(vec![("technology".into(), false)]))
                });
                generation
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |b, _, cx| {
                assert_eq!(
                    b.filters.categories.first().map(|t| t.id.as_str()),
                    Some("technology")
                );
                assert!(b.search_generation > generation);
                assert!(
                    b.rows.is_empty(),
                    "A category change must discard the previous result page"
                );
                assert_eq!(
                    b.queue.len(),
                    1,
                    "Filtering must preserve the download queue"
                );
                b.change_manual_filter(true, "1.20.1".into(), cx);
                b.change_manual_filter(false, "forge".into(), cx);
                assert_eq!(
                    b.browse_compatibility().minecraft.as_deref(),
                    Some("1.21.1")
                );
                assert_eq!(b.browse_compatibility().loader.as_deref(), Some("fabric"));
                b.provider(Provider::CurseForge, cx);
                assert!(
                    b.filters.categories.is_empty(),
                    "Provider category taxonomies cannot be mixed"
                );
                assert_eq!(b.provider, Provider::CurseForge);
                assert_eq!(b.name, "Fixture");
                assert_eq!(b.queue.len(), 1);
                b.working = true;
                category.update(cx, |_, cx| {
                    cx.emit(Marks(vec![("technology".into(), false)]))
                });
            })
            .unwrap();
        cx.run_until_parked();
        window
            .read_with(cx, |b, _| assert!(b.filters.categories.is_empty()))
            .unwrap();
    }

    #[gpui::test]
    fn several_categories_show_removable_chips_and_search_once_per_change(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let window = cx.open_window(size(px(1100.), px(740.)), |window, cx| {
            let browser = fixture(root.path(), window, cx);
            browser.filters.category_select.update(cx, |select, cx| {
                select.set_items(
                    vec![
                        OptionItem::new(String::new(), "All categories".into()),
                        OptionItem::header("Categories".into()),
                        OptionItem::new("technology".into(), "Technology".into()),
                        OptionItem::new("cursed".into(), "Cursed".into()),
                    ],
                    Some(String::new()),
                    cx,
                )
            });
            browser
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
                .unwrap()
        };
        draw(cx);
        assert!(visual.debug_bounds("catalog-category-chips").is_none());
        let before = window
            .update(cx, |b, _, cx| {
                let generation = b.search_generation;
                b.set_categories(
                    vec![("technology".into(), false), ("cursed".into(), true)],
                    cx,
                );
                // Repeating the same marks does not search again.
                b.set_categories(
                    vec![("technology".into(), false), ("cursed".into(), true)],
                    cx,
                );
                generation
            })
            .unwrap();
        draw(cx);
        window
            .read_with(cx, |b, cx| {
                assert_eq!(b.search_generation, before + 1);
                assert_eq!(
                    b.filters.categories,
                    [
                        mod_catalog::CategoryTerm {
                            id: "technology".into(),
                            exclude: false
                        },
                        mod_catalog::CategoryTerm {
                            id: "cursed".into(),
                            exclude: true
                        }
                    ]
                );
                assert_eq!(
                    b.filters.category_select.read(cx).marked_labels(),
                    [
                        ("technology".into(), "Technology".into(), false),
                        ("cursed".into(), "Cursed".into(), true)
                    ]
                );
            })
            .unwrap();
        assert!(visual.debug_bounds("catalog-category-chips").is_some());
        // CurseForge cannot exclude: switching keeps nothing from Modrinth anyway,
        // and clearing removes the chip row.
        window
            .update(cx, |b, _, cx| b.set_categories(Vec::new(), cx))
            .unwrap();
        draw(cx);
        assert!(visual.debug_bounds("catalog-category-chips").is_none());
        window
            .read_with(cx, |b, cx| {
                assert!(b.filters.categories.is_empty());
                assert!(b.filters.category_select.read(cx).marks().is_empty());
            })
            .unwrap();
    }

    #[gpui::test]
    fn instance_filters_and_actions_fit_both_languages_and_scroll_in_small_windows(
        cx: &mut TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let window = cx.open_window(size(px(1100.), px(740.)), |window, cx| {
            fixture(root.path(), window, cx)
        });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        for language in [theme::Language::English, theme::Language::Spanish] {
            cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
            for provider in [Provider::Modrinth, Provider::CurseForge] {
                window
                    .update(cx, |b, _, cx| {
                        b.provider = provider;
                        b.description = Some(Description {
                            blocks: description::parse(&"A long description paragraph that wraps across multiple lines in a narrow pane.\n\n".repeat(100), false),
                            versions: Arc::from([]),
                            truncated: false,
                        });
                        cx.notify();
                    })
                    .unwrap();
                visual.simulate_resize(size(px(1100.), px(740.)));
                for _ in 0..2 {
                    cx.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
                        .unwrap();
                    cx.run_until_parked();
                }
                let category = visual.debug_bounds("select-trigger-Category").unwrap();
                let minecraft = visual.debug_bounds("select-trigger-Minecraft").unwrap();
                let loader = visual.debug_bounds("select-trigger-Modloader").unwrap();
                assert_eq!(category.top(), minecraft.top());
                assert_eq!(category.top(), loader.top());
                let actions = visual.debug_bounds("catalog-download-actions").unwrap();
                assert!(actions.right() <= px(1100.) && actions.bottom() <= px(740.));
                assert_eq!(
                    visual
                        .debug_bounds("select-trigger-Ordenar")
                        .unwrap()
                        .size
                        .height,
                    px(32.)
                );
                visual.simulate_resize(size(px(600.), px(500.)));
                cx.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
                    .unwrap();
                cx.run_until_parked();
                visual.simulate_event(gpui::ScrollEvent {
                    position: point(px(4.), px(350.)),
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-4000.))),
                    modifiers: Default::default(),
                    touch_phase: gpui::TouchPhase::Moved,
                    source: Default::default(),
                });
                cx.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
                    .unwrap();
                cx.run_until_parked();
                let actions = visual.debug_bounds("catalog-download-actions").unwrap();
                assert!(
                    actions.left() >= px(0.) && actions.right() <= px(600.),
                    "{actions:?}"
                );
                assert!(
                    actions.top() >= px(0.) && actions.bottom() <= px(500.),
                    "Actions must remain reachable: {actions:?}"
                );
            }
        }
    }
}
