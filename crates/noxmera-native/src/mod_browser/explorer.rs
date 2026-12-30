//! Shared embedded provider browser. Switching context cancels requests and clears the install queue.
use super::*;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Div, Role, canvas, div, px, rgb};
use noxmera_core::Instance;

/// Menu rows for provider categories: "All categories", then each Modrinth
/// header group under its own title. Labels start with a capital letter.
pub(super) fn category_items(
    categories: &[mod_catalog::Category],
    cx: &gpui::App,
) -> Vec<OptionItem> {
    let mut items = vec![OptionItem::new(String::new(), "All categories".into())];
    let mut group: Option<&str> = None;
    for category in categories {
        if category.group.as_deref() != group {
            group = category.group.as_deref();
            if let Some(name) = group {
                let title = match name {
                    "categories" => crate::i18n::text(cx, "Categories").to_string(),
                    "features" => crate::i18n::text(cx, "Features").to_string(),
                    "resolutions" => crate::i18n::text(cx, "Resolutions").to_string(),
                    "performance impact" => crate::i18n::text(cx, "Performance impact").to_string(),
                    other => capitalized(other),
                };
                items.push(OptionItem::header(title));
            }
        }
        items.push(OptionItem::new(
            category.id.clone(),
            capitalized(&category.label),
        ));
    }
    items
}
fn capitalized(label: &str) -> String {
    let mut chars = label.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A section's filters, restored when coming back to it (this session only).
#[derive(Clone)]
pub(super) struct SectionFilters {
    provider: Provider,
    categories: Vec<mod_catalog::CategoryTerm>,
    sort: SortOrder,
    environment: Option<mod_catalog::Environment>,
    hide_installed: bool,
}

pub(super) struct Explorer {
    pub kind: BrowseType,
    sections: HashMap<BrowseType, SectionFilters>,
    type_select: Entity<Select>,
    instance_select: Entity<Select>,
    pub(super) include_optional: bool,
    pub(super) instances: Vec<Instance>,
    pub(super) installed_packs: HashMap<Provider, std::collections::HashSet<String>>,
    pub(super) selected: Option<usize>,
    loading_instances: bool,
    instance_error: Option<String>,
    width: f32,
    height: f32,
}
impl Explorer {
    #[cfg(test)]
    pub(super) fn with_fixture_instance(instance: Instance, cx: &mut Context<ModBrowser>) -> Self {
        let mut explorer = Self::new(cx);
        explorer.instances = vec![instance];
        explorer.selected = Some(0);
        explorer.loading_instances = false;
        explorer
    }
    pub(super) fn new(cx: &mut Context<ModBrowser>) -> Self {
        let type_select = cx.new(|cx| Select::with_search("Type", "Search type…", cx));
        let instance_select = cx.new(|cx| Select::with_search("Instance", "Search instances…", cx));
        type_select.update(cx, |select, cx| {
            select.set_items(type_items(), Some("mod".into()), cx);
        });
        Self {
            kind: BrowseType::Mod,
            sections: HashMap::new(),
            type_select,
            instance_select,
            include_optional: true,
            instances: vec![],
            installed_packs: HashMap::new(),
            selected: None,
            loading_instances: true,
            instance_error: None,
            width: 0.,
            height: 0.,
        }
    }
}
fn type_items() -> Vec<OptionItem> {
    BrowseType::ALL
        .into_iter()
        .map(|kind| {
            OptionItem::new(
                kind.id().into(),
                match kind {
                    BrowseType::Mod => "Mod",
                    BrowseType::Modpack => "Modpack",
                    BrowseType::ResourcePack => "Resource pack",
                    BrowseType::DataPack => "Data pack",
                }
                .into(),
            )
        })
        .collect()
}

impl ModBrowser {
    pub(super) fn browse_type(&self) -> Option<BrowseType> {
        self.explorer.as_ref().map(|e| e.kind).or(match self.kind {
            ContentKind::Mod => Some(BrowseType::Mod),
            ContentKind::ResourcePack => Some(BrowseType::ResourcePack),
            ContentKind::DataPack => Some(BrowseType::DataPack),
            ContentKind::Shader => None,
        })
    }
    fn restore_section(&mut self, saved: SectionFilters, cx: &mut Context<Self>) {
        self.sort = saved.sort;
        self.sort_select.update(cx, |select, cx| {
            select.set_selected(Some(saved.sort.id().into()), cx)
        });
        self.filters.environment = saved.environment;
        let environment = match saved.environment {
            Some(mod_catalog::Environment::Client) => "client",
            Some(mod_catalog::Environment::Server) => "server",
            None => "",
        };
        self.filters.environment_select.update(cx, |select, cx| {
            select.set_selected(Some(environment.into()), cx)
        });
        self.filters.hide_installed = saved.hide_installed;
        // Categories belong to one provider; the menu shows them once loaded.
        if saved.provider == self.provider {
            let marks = saved
                .categories
                .iter()
                .map(|term| (term.id.clone(), term.exclude))
                .collect();
            self.filters.categories = saved.categories;
            self.filters
                .category_select
                .update(cx, |select, cx| select.set_marks(marks, cx));
        }
    }
    pub(super) fn refresh_categories(&mut self, cx: &mut Context<Self>) {
        let api = self.api.clone();
        let provider = self.provider;
        let Some(kind) = self.browse_type() else {
            return;
        };
        self.filters.category_task = None;
        self.filters.categories.clear();
        self.filters.category_error = None;
        let exclusions = provider.excludes_categories();
        self.filters.loading_categories = api.is_some();
        self.filters.category_select.update(cx, |select, cx| {
            select.set_items(
                vec![OptionItem::new(String::new(), "All categories".into())],
                Some(String::new()),
                cx,
            );
            select.set_marks(Vec::new(), cx);
            select.set_exclusions(exclusions, cx);
        });
        let Some(api) = api else {
            return;
        };
        let task = self.run(
            async move { api.categories(provider, kind).await },
            move |this, result, cx| {
                if this.provider != provider || this.browse_type() != Some(kind) {
                    return;
                }
                this.filters.loading_categories = false;
                match result {
                    Ok(categories) => {
                        let items = category_items(&categories, cx);
                        // Marks restored with a section survive the new items.
                        let marks: Vec<_> = this
                            .filters
                            .categories
                            .iter()
                            .map(|term| (term.id.clone(), term.exclude))
                            .collect();
                        this.filters.category_select.update(cx, |select, cx| {
                            select.set_items(items, Some(String::new()), cx);
                            if !marks.is_empty() {
                                select.set_marks(marks, cx);
                            }
                        })
                    }
                    Err(error) => {
                        this.filters.category_error = Some(crate::i18n::message(cx, &error))
                    }
                }
            },
            cx,
        );
        self.filters.category_task = Some(task);
    }
    pub(super) fn load_instances(&mut self, cx: &mut Context<Self>) {
        let type_select = self.explorer.as_ref().unwrap().type_select.clone();
        self._subscriptions.push(cx.subscribe(
            &type_select,
            |this, _, selection: &Selection, cx| {
                if let Some(kind) = BrowseType::ALL
                    .into_iter()
                    .find(|kind| kind.id() == selection.0)
                {
                    this.change_type(kind, cx);
                }
            },
        ));
        let instance_select = self.explorer.as_ref().unwrap().instance_select.clone();
        self._subscriptions.push(cx.subscribe(
            &instance_select,
            |this, _, selection: &Selection, cx| {
                let index = selection
                    .0
                    .parse::<usize>()
                    .ok()
                    .filter(|index| *index < this.explorer.as_ref().unwrap().instances.len());
                if index != this.explorer.as_ref().unwrap().selected {
                    this.choose_instance(index, cx);
                }
            },
        ));
        self.load_catalog_filters(cx);
        self.refresh_instances(cx);
    }
    pub(super) fn watch_category(&mut self, cx: &mut Context<Self>) {
        let category_select = self.filters.category_select.clone();
        self._subscriptions.push(
            cx.subscribe(&category_select, |this, _, marks: &Marks, cx| {
                this.set_categories(marks.0.clone(), cx)
            }),
        );
    }
    /// New category marks from the menu or a removed chip; one search per change.
    pub(super) fn set_categories(&mut self, marks: Vec<(String, bool)>, cx: &mut Context<Self>) {
        let terms: Vec<_> = marks
            .into_iter()
            .take(mod_catalog::MAX_CATEGORY_TERMS)
            .map(|(id, exclude)| mod_catalog::CategoryTerm { id, exclude })
            .collect();
        if self.working || self.filters.categories == terms {
            // Keep the menu showing what is really applied.
            let applied = self
                .filters
                .categories
                .iter()
                .map(|t| (t.id.clone(), t.exclude))
                .collect();
            self.filters
                .category_select
                .update(cx, |select, cx| select.set_marks(applied, cx));
            return;
        }
        let applied = terms.iter().map(|t| (t.id.clone(), t.exclude)).collect();
        self.filters.categories = terms;
        self.filters
            .category_select
            .update(cx, |select, cx| select.set_marks(applied, cx));
        self.search(0, cx);
    }
    pub(super) fn refresh_instances(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        self.explorer.as_mut().unwrap().loading_instances = true;
        let store = self.store.clone();
        self.operation = Some(self.run(
            async move {
                tokio::task::spawn_blocking(move || {
                    let api = CatalogApi::new(store.paths());
                    store
                        .list_summaries()
                        .map(|page| {
                            let packs = super::curseforge::pack_snapshot(&store, &page.instances);
                            (api, page, packs)
                        })
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|_| "No se pudo leer la biblioteca")?
            },
            |this, result, cx| {
                let first_load = this.api.is_none();
                let explorer = this.explorer.as_mut().unwrap();
                explorer.loading_instances = false;
                if first_load {
                    this.loading = false;
                }
                match result {
                    Ok((api, page, packs)) => {
                        if first_load {
                            this.api = Some(api);
                        }
                        let context = |explorer: &Explorer| {
                            explorer
                                .selected
                                .and_then(|i| explorer.instances.get(i))
                                .map(|i| (i.name.clone(), i.version.clone(), i.loader.clone()))
                        };
                        let previous_context = context(explorer);
                        let previous = explorer
                            .selected
                            .and_then(|i| explorer.instances.get(i))
                            .map(|i| i.name.clone());
                        explorer.instances = page.instances;
                        explorer.installed_packs = packs;
                        explorer.selected = previous.and_then(|name| {
                            explorer.instances.iter().position(|i| i.name == name)
                        });
                        explorer.instance_error = page.warnings.first().cloned();
                        let items =
                            std::iter::once(OptionItem::new(String::new(), "All instances".into()))
                                .chain(explorer.instances.iter().enumerate().map(
                                    |(index, instance)| {
                                        OptionItem::new(
                                            index.to_string(),
                                            format!(
                                                "{} | {} | {}",
                                                instance.name,
                                                instance.version,
                                                instance.loader.as_deref().unwrap_or("vanilla")
                                            ),
                                        )
                                    },
                                ))
                                .collect();
                        explorer.instance_select.update(cx, |select, cx| {
                            select.set_items(
                                items,
                                Some(
                                    explorer
                                        .selected
                                        .map_or_else(String::new, |index| index.to_string()),
                                ),
                                cx,
                            );
                        });
                        if first_load || previous_context != context(explorer) {
                            this.refresh_categories(cx);
                            this.update_context(cx);
                        }
                    }
                    Err(error) => explorer.instance_error = Some(crate::i18n::message(cx, &error)),
                }
            },
            cx,
        ));
    }
    /// Quick search (Ctrl+K): show `kind` and search `query`, keeping other filters.
    pub fn spotlight_search(&mut self, kind: BrowseType, query: &str, cx: &mut Context<Self>) {
        if self.working || self.explorer.is_none() {
            return;
        }
        self.change_type(kind, cx);
        // The query observer runs the (debounced) search like typing would.
        self.query
            .update(cx, |input, cx| input.set_value(query, cx));
    }
    pub(super) fn change_type(&mut self, kind: BrowseType, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let explorer = self.explorer.as_mut().unwrap();
        if explorer.kind == kind {
            return;
        }
        // Remember this section's filters; bring back the next one's.
        explorer.sections.insert(
            explorer.kind,
            SectionFilters {
                provider: self.provider,
                categories: self.filters.categories.clone(),
                sort: self.sort,
                environment: self.filters.environment,
                hide_installed: self.filters.hide_installed,
            },
        );
        let saved = explorer.sections.get(&kind).cloned();
        explorer.kind = kind;
        explorer.type_select.update(cx, |select, cx| {
            select.set_items(type_items(), Some(kind.id().into()), cx)
        });
        self.refresh_categories(cx);
        if let Some(saved) = saved {
            self.restore_section(saved, cx);
        }
        self.update_context(cx);
    }
    fn choose_instance(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let explorer = self.explorer.as_mut().unwrap();
        explorer.selected = if explorer.selected == index {
            None
        } else {
            index
        };
        self.update_context(cx);
    }
    fn update_context(&mut self, cx: &mut Context<Self>) {
        self.reset_selection(cx);
        let explorer = self.explorer.as_ref().unwrap();
        explorer.instance_select.update(cx, |select, cx| {
            select.set_selected(
                Some(
                    explorer
                        .selected
                        .map_or_else(String::new, |index| index.to_string()),
                ),
                cx,
            );
        });
        self.kind = explorer.kind.content().unwrap_or(ContentKind::Mod);
        let instance = explorer
            .selected
            .and_then(|index| explorer.instances.get(index));
        self.name = instance.map_or_else(String::new, |i| i.name.clone());
        self.compatibility = instance.and_then(|i| {
            explorer
                .kind
                .content()
                .map(|kind| Compatibility::for_content(i, kind))
        });
        self.sync_catalog_filters(cx);
        self.refresh_installed(cx);
        self.search(0, cx);
        cx.notify();
    }
    pub(super) fn reset_selection(&mut self, cx: &mut Context<Self>) {
        self.dismiss_merge(cx);
        self.select_latest_pending = false;
        self.planning_task = None;
        self.plan_icon_task = None;
        self.planning = false;
        self.plan_error = None;
        self.plan = None;
        self.decision = None;
        self.queue.clear();
        self.version_names.clear();
        for (_, image) in self.review_icons.drain() {
            images::release(image, cx);
        }
        if let Some(review) = self.review.take() {
            cx.defer(move |cx| {
                let _ = review.update(cx, |_, window, _| window.remove_window());
            });
        }
    }
    pub(super) fn installs_to_instance(&self) -> bool {
        self.explorer.as_ref().is_some_and(|explorer| {
            explorer.selected.is_some()
                && matches!(explorer.kind, BrowseType::Mod | BrowseType::ResourcePack)
        }) && self
            .compatibility
            .as_ref()
            .is_some_and(Compatibility::can_install)
    }
    fn save_file(&mut self, cx: &mut Context<Self>) {
        if self.working {
            return;
        }
        let Some(file) = self
            .selected_release()
            .and_then(|release| release.file.clone())
        else {
            return;
        };
        let provider = self.provider;
        let directory = self.store.paths().downloads();
        let prepare = cx.background_executor().spawn(async move {
            if std::fs::symlink_metadata(&directory).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("La carpeta de descargas no puede ser un enlace simbólico".to_owned());
            }
            std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
            Ok(directory)
        });
        self.working = true;
        self.operation = Some(cx.spawn(async move |this, cx| {
            let directory = match prepare.await {
                Ok(directory) => directory,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.working = false;
                        this.status = Some(crate::i18n::message(cx, &error));
                        cx.notify();
                    });
                    return;
                }
            };
            let Ok(chooser) = this.update(cx, |_, cx| {
                cx.prompt_for_new_path(&directory, Some(&file.name))
            }) else {
                return;
            };
            let result = chooser.await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                match result {
                    Ok(Ok(Some(target))) => {
                        this.start_download(
                            move |control, progress| {
                                mod_catalog::save_download_controlled(
                                    provider, file, target, control, progress,
                                )
                            },
                            |this, result, cx| {
                                this.status = Some(match result {
                                    Ok(()) => crate::i18n::text(cx, "File saved.").to_string(),
                                    Err(error) => error,
                                });
                            },
                            cx,
                        );
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => this.status = Some(crate::i18n::message(cx, &error)),
                    Err(error) => this.status = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn install_modpack(&mut self, cx: &mut Context<Self>) {
        if self.working
            || !self
                .explorer
                .as_ref()
                .is_some_and(|e| e.kind == BrowseType::Modpack)
        {
            return;
        }
        let (Some(project), Some(release)) = (self.selected.as_ref(), self.selected_release())
        else {
            return;
        };
        let Some(file) = release.file.clone() else {
            return;
        };
        let choice = ChosenMod {
            provider: self.provider,
            project: project.id.clone(),
            version: release.id.clone(),
            title: project.title.clone(),
            icon: project.icon.clone(),
        };
        let store = self.store.clone();
        let optional = self.explorer.as_ref().unwrap().include_optional;
        if self.provider == Provider::CurseForge {
            let Some(api) = self.api.clone() else {
                return;
            };
            self.start_download(
                move |control, progress| {
                    mod_catalog::modpack::prepare_curseforge(
                        api, store, choice, file, optional, control, progress,
                    )
                },
                |this, result, cx| match result {
                    Ok(pack) => this.accept_curseforge_pack(pack, cx),
                    Err(error) => this.status = Some(crate::i18n::catalog_error(cx, &error)),
                },
                cx,
            );
            return;
        }
        let icon = choice.icon.clone();
        let renderer = cx.svg_renderer();
        self.start_download(
            move |control, progress| async move {
                let instance = mod_catalog::modpack::install(
                    store.clone(),
                    choice,
                    file,
                    optional,
                    control,
                    progress,
                )
                .await?;
                Ok(pack_icons::attach(store, instance, icon, renderer).await)
            },
            |this, result, cx| this.modpack_finished(result, cx),
            cx,
        );
    }
    fn explorer_filters(&self, stacked: bool, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let explorer = self.explorer.as_ref().unwrap();
        let mut filters = div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .when(stacked, |row| row.flex_col())
                    .child(
                        div()
                            .when(stacked, |field| field.w_full())
                            .when(!stacked, |field| {
                                field.w(px(crate::ui::typography::grow(170.)))
                            })
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.muted))
                                    .child(crate::i18n::text(cx, "Type:")),
                            )
                            .child(explorer.type_select.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.muted))
                                    .child(crate::i18n::text(cx, "Instance:")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(explorer.instance_select.clone()),
                                    )
                                    .when(explorer.selected.is_some(), |row| {
                                        row.child(
                                            button(
                                                "catalog-clear-instance",
                                                "×",
                                                self.working,
                                                |this, _, cx| this.choose_instance(None, cx),
                                                cx,
                                            )
                                            .aria_label(crate::i18n::text(cx, "Deselect instance"))
                                            .size(px(crate::ui::input::FIELD_HEIGHT))
                                            .p_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .flex_shrink_0(),
                                        )
                                    }),
                            ),
                    ),
            );
        if explorer.loading_instances {
            filters = filters.child(div().w(px(120.)).child(crate::ui::progress::bar(
                "catalog-instances-loading",
                None,
                cx,
            )));
        } else if explorer.instances.is_empty() {
            filters = filters.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(cx, "No instances yet.")),
            );
        }
        if let Some(error) = &explorer.instance_error {
            filters = filters.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.warning))
                            .child(crate::i18n::shown(cx, &error)),
                    )
                    .child(button(
                        "catalog-reload-instances",
                        crate::i18n::text(cx, "Reintentar"),
                        self.working,
                        |this, _, cx| this.refresh_instances(cx),
                        cx,
                    )),
            );
        }
        filters
    }
    pub(super) fn render_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let width = self.explorer.as_ref().unwrap().width;
        let width = if width > 0. {
            width
        } else {
            (f32::from(window.viewport_size().width) - 268.).max(1.)
        };
        // Breakpoints grow with the text size, as the text they make room for.
        let stacked = width < crate::ui::typography::grow(540.);
        let height = self.explorer.as_ref().unwrap().height;
        let scroll_page = stacked || (height > 0. && height < 520.);
        self.sort_select
            .update(cx, |select, cx| select.set_disabled(self.working, cx));
        self.version_select.update(cx, |select, cx| {
            select.set_disabled(self.working || self.loading_details, cx)
        });
        self.explorer
            .as_ref()
            .unwrap()
            .type_select
            .update(cx, |select, cx| select.set_disabled(self.working, cx));
        let explorer = self.explorer.as_ref().unwrap();
        explorer.instance_select.update(cx, |select, cx| {
            select.set_disabled(self.working || explorer.loading_instances, cx)
        });
        let pane = cx.entity().downgrade();
        let mut root = div()
            .w_full()
            .h_full()
            .min_h_0()
            .when(scroll_page, |root| {
                root.h_auto().min_h(px(if stacked { 930. } else { 650. }))
            })
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(crate::ui::typography::text(
                crate::ui::typography::COMPACT_SIZE,
            ))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" && this.query.focus_handle(cx).is_focused(window)
                {
                    this.search(0, cx);
                    cx.stop_propagation();
                }
            }))
            .font_family(crate::ui::typography::body(cx))
            .text_color(rgb(p.text))
            .when(!crate::platform::OWN_TITLEBAR, |root| {
                root.child(
                    div()
                        .text_size(crate::ui::typography::xl())
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(crate::i18n::localized_format!(
                            cx,
                            "Explore {}",
                            "Explorar {}",
                            self.provider.label()
                        )),
                )
            });
        root = root.child(crate::ui::zone::zone(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .flex_shrink_0()
                .min_w_0()
                .child(self.explorer_filters(width < 430., cx))
                .child(self.catalog_filter_controls(width, cx)),
            &self.zones.filters,
        ));
        if self
            .compatibility
            .as_ref()
            .is_some_and(|c| !c.can_install())
        {
            root = root.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.warning))
                    .child(crate::i18n::text(
                        cx,
                        "Vanilla cannot load mods. Select an instance with a modloader.",
                    )),
            );
        }
        root = root.child(if self.pending_pack.is_some() && self.merge.is_none() {
            self.manual_pack_panel(cx)
        } else {
            self.browse_content(stacked, window, cx)
        });
        let can_select = !self.working
            && self
                .selected_release()
                .is_some_and(|release| release.file.is_some());
        let install = self.installs_to_instance();
        let mut footer = div()
            .flex()
            .flex_wrap()
            .max_w_full()
            .items_center()
            .justify_end()
            .gap_2()
            .flex_shrink_0();
        if self.pending_pack.is_some() && self.merge.is_none() {
            footer = footer
                .child(
                    button(
                        "curseforge-add-files",
                        crate::i18n::localized_format!(
                            cx,
                            "Select downloaded files",
                            "Seleccionar archivos descargados"
                        ),
                        self.download_control.is_some(),
                        |this, _, cx| this.choose_manual_pack_files(cx),
                        cx,
                    )
                    .map(view::compact_action)
                    .debug_selector(|| "curseforge-add-files".into()),
                )
                .child(
                    button(
                        "curseforge-cancel-pack",
                        crate::i18n::text(cx, "Cancel"),
                        false,
                        |this, _, cx| this.abort_download(cx),
                        cx,
                    )
                    .map(view::compact_action),
                );
        } else if install {
            footer = footer.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(self.selection_button("catalog-select", cx))
                    .child(
                        button(
                            "catalog-review",
                            crate::i18n::text(cx, "Revisar e instalar"),
                            self.queue.is_empty() || self.working,
                            |this, _, cx| this.review(cx),
                            cx,
                        )
                        .map(view::compact_action)
                        .debug_selector(|| "catalog-review-button".into())
                        .when(!self.queue.is_empty() && !self.working, |button| {
                            button.text_color(rgb(p.action))
                        }),
                    ),
            );
        } else if explorer.kind == BrowseType::Modpack {
            footer = footer
                .when(stacked, |row| row.flex_wrap())
                .child(
                    button(
                        "catalog-merge-modpack",
                        crate::i18n::localized_format!(
                            cx,
                            "Add to existing instance",
                            "Añadir a instancia existente"
                        ),
                        (!can_select && self.merge.is_none()) || explorer.instances.is_empty(),
                        |this, _, cx| this.open_merge(cx),
                        cx,
                    )
                    .map(view::compact_action)
                    .debug_selector(|| "modpack-merge-button".into()),
                )
                .child(
                    button(
                        "catalog-install-modpack",
                        crate::i18n::localized_format!(
                            cx,
                            "Install as new instance",
                            "Instalar como nueva instancia"
                        ),
                        !can_select || self.merge.is_some(),
                        |this, _, cx| this.install_modpack(cx),
                        cx,
                    )
                    .map(view::compact_action)
                    .debug_selector(|| "modpack-install-button".into()),
                );
        } else {
            footer = footer.child(
                button(
                    "catalog-save",
                    crate::i18n::text(cx, "Download file"),
                    !can_select,
                    |this, _, cx| this.save_file(cx),
                    cx,
                )
                .map(view::compact_action)
                .debug_selector(|| "catalog-save-button".into()),
            );
        }
        if self.merge.is_none()
            && let Some(progress) = self.download_panel(cx)
        {
            root = root.child(progress);
            footer = footer.child(
                button(
                    "catalog-abort",
                    crate::i18n::text(cx, "Abort"),
                    !self.can_abort_download(),
                    |this, _, cx| this.abort_download(cx),
                    cx,
                )
                .map(view::compact_action),
            );
        }
        root = root.children(self.render_pack_success(cx));
        if self.merge.is_none()
            && let Some(status) = &self.status
        {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(crate::ui::motion::notice(
                        status,
                        div()
                            .id("catalog-status")
                            .role(Role::Label)
                            .aria_label(crate::i18n::text(cx, status))
                            .text_size(crate::ui::typography::xs())
                            .text_color(rgb(p.warning))
                            .child(crate::i18n::text(cx, status)),
                        cx,
                    ))
                    .children(self.undo_button(cx)),
            );
        }
        let footer = self.bottom_controls(footer, install, cx);
        let outer = div().relative().size_full().min_w_0().min_h_0();
        outer
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let _ = pane.update(cx, |this, cx| {
                            let explorer = this.explorer.as_mut().unwrap();
                            let width = f32::from(bounds.size.width);
                            let height = f32::from(bounds.size.height);
                            if (explorer.width - width).abs() > 1.
                                || (explorer.height - height).abs() > 1.
                            {
                                explorer.width = width;
                                explorer.height = height;
                                cx.defer_in(window, |_, _, cx| cx.notify());
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .id("catalog-page-scroll")
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .with_scrollbars()
                    .child(root.child(footer)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use noxmera_core::LauncherPaths;

    #[gpui::test]
    fn catalog_footer_shares_one_control_row_and_keeps_version_next_to_actions(
        cx: &mut TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let window = cx.open_window(gpui::size(px(900.), px(620.)), |window, cx| {
            let mut browser = ModBrowser::new_catalog(
                InstanceStore::new(LauncherPaths::new(root.path())),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                Provider::Modrinth,
                window,
                cx,
            );
            browser.operation = None;
            browser.loading = false;
            let explorer = browser.explorer.as_mut().unwrap();
            explorer.loading_instances = false;
            browser.filters.loading_categories = false;
            browser.filters.category_task = None;
            browser.filters.task = None;
            browser.filters.loading = false;
            browser
        });
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        for language in [theme::Language::English, theme::Language::Spanish] {
            cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
            for install in [false, true] {
                window
                    .update(cx, |browser, _, cx| {
                        let explorer = browser.explorer.as_mut().unwrap();
                        explorer.instances = vec![Instance::new("Example".into(), "1.21.1".into())];
                        explorer.selected = install.then_some(0);
                        browser.compatibility = install.then(|| Compatibility {
                            kind: ContentKind::Mod,
                            minecraft: "1.21.1".into(),
                            loader: "fabric".into(),
                        });
                        cx.notify();
                    })
                    .unwrap();
                for width in [900., 452.] {
                    visual.simulate_resize(gpui::size(px(width), px(620.)));
                    for _ in 0..3 {
                        cx.update_window(window.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                        })
                        .unwrap();
                        cx.run_until_parked();
                    }
                    let sort = visual.debug_bounds("catalog-sort-field").unwrap();
                    let version = visual.debug_bounds("catalog-version-field").unwrap();
                    let actions = visual.debug_bounds("catalog-download-actions").unwrap();
                    for bounds in [sort, version, actions] {
                        assert!(
                            bounds.left() >= px(0.) && bounds.right() <= px(width),
                            "{bounds:?}"
                        );
                    }
                    assert_eq!(sort.size.width, px(200.));
                    let sort_trigger = visual.debug_bounds("select-trigger-Ordenar").unwrap();
                    let version_trigger = visual.debug_bounds("select-trigger-Versión").unwrap();
                    let label = visual.debug_bounds("select-label-Ordenar").unwrap();
                    let arrow = visual.debug_bounds("select-arrow-Ordenar").unwrap();
                    assert!(arrow.left() - label.right() >= px(8.));
                    assert_eq!(arrow.size.width, px(12.));
                    let action = visual
                        .debug_bounds(if install {
                            "catalog-review-button"
                        } else {
                            "catalog-save-button"
                        })
                        .unwrap();
                    for control in [sort_trigger, version_trigger, action] {
                        assert_eq!(control.size.height, px(32.));
                    }
                    if width == 900. {
                        assert!((sort.bottom() - version.bottom()).abs() < px(1.));
                        assert!((actions.bottom() - version.bottom()).abs() < px(1.));
                        assert!(version.right() <= actions.left());
                        assert!(
                            visual
                                .debug_bounds("catalog-bottom-controls")
                                .unwrap()
                                .size
                                .height
                                < px(64.)
                        );
                    }
                }
            }
        }
    }

    #[gpui::test]
    fn modpack_install_action_fits_narrow_and_wide_catalogs(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let runtime = NetworkRuntime::new().unwrap();
        let window = cx.open_window(gpui::size(px(760.), px(600.)), move |window, cx| {
            let mut browser = ModBrowser::new_catalog(
                store,
                GameLauncher::default(),
                runtime,
                Provider::Modrinth,
                window,
                cx,
            );
            browser.operation = None;
            browser.api = None;
            browser.loading = false;
            let explorer = browser.explorer.as_mut().unwrap();
            explorer.kind = BrowseType::Modpack;
            explorer.loading_instances = false;
            browser.filters.category_task = None;
            browser.filters.loading_categories = false;
            browser.filters.task = None;
            browser.filters.loading = false;
            browser
        });
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        for (provider, width, language) in [theme::Language::English, theme::Language::Spanish]
            .into_iter()
            .flat_map(|language| {
                [
                    (Provider::Modrinth, 1400.),
                    (Provider::Modrinth, 760.),
                    (Provider::Modrinth, 452.),
                    (Provider::CurseForge, 760.),
                    (Provider::CurseForge, 452.),
                ]
                .map(|(provider, width)| (provider, width, language))
            })
        {
            cx.update(|cx| cx.global_mut::<theme::Theme>().language = language);
            window
                .update(cx, |browser, _, _| browser.provider = provider)
                .unwrap();
            visual.simulate_resize(gpui::size(px(width), px(600.)));
            cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
            let bounds = visual.debug_bounds("modpack-install-button").unwrap();
            let merge = visual.debug_bounds("modpack-merge-button").unwrap();
            let optional = visual.debug_bounds("modpack-optional").unwrap();
            let snapshots = visual.debug_bounds("catalog-non-release-versions").unwrap();
            for control in [merge, optional, snapshots] {
                assert!(
                    control.left() >= px(0.) && control.right() <= px(width),
                    "{control:?}"
                );
                assert!(control.size.height >= px(32.));
            }
            if width == 1400. {
                assert!(snapshots.right() <= optional.left());
                assert_eq!(snapshots.bottom(), optional.bottom());
            }
            assert!(optional.top() < bounds.top());
            assert!(merge.left() < bounds.left() || merge.top() < bounds.top());
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= px(width),
                "{bounds:?}"
            );
            assert!(bounds.size.height > px(20.), "{bounds:?}");
        }
    }

    #[gpui::test]
    fn switching_catalog_context_clears_downloads_and_preserves_only_valid_filters(
        cx: &mut TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| cx.set_global(crate::theme::Theme::default_at(root.path())));
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        let runtime = NetworkRuntime::new().unwrap();
        let window = cx.add_window(move |window, cx| {
            let mut browser = ModBrowser::new_catalog(
                store,
                GameLauncher::default(),
                runtime,
                Provider::Modrinth,
                window,
                cx,
            );
            // Local state test: no remote calls or real instance mutation.
            browser.operation = None;
            browser.loading = false;
            browser.api = None;
            let explorer = browser.explorer.as_mut().unwrap();
            explorer.loading_instances = false;
            browser.filters.task = None;
            browser.filters.loading = false;
            explorer.instances = vec![
                Instance {
                    name: "Fabric".into(),
                    version: "26.3".into(),
                    loader: Some("fabric".into()),
                    ..Default::default()
                },
                Instance {
                    name: "Forge".into(),
                    version: "1.20.1".into(),
                    loader: Some("forge".into()),
                    ..Default::default()
                },
            ];
            browser
        });
        window
            .update(cx, |browser, _, cx| {
                browser.installed_projects.insert("previous-context".into());
                browser.select_latest_pending = true;
                browser.choose_instance(Some(0), cx);
                assert!(browser.installed_projects.is_empty());
                assert!(!browser.select_latest_pending);
                assert_eq!(browser.compatibility.as_ref().unwrap().minecraft, "26.3");
                assert!(browser.installs_to_instance());
                browser.queue.push(ChosenMod {
                    provider: Provider::Modrinth,
                    project: "mod".into(),
                    version: "old".into(),
                    title: "Example".into(),
                    icon: None,
                });
                browser.choose_instance(Some(1), cx);
                assert!(browser.queue.is_empty());
                assert_eq!(browser.name, "Forge");
                assert_eq!(browser.compatibility.as_ref().unwrap().loader, "forge");
                browser.filters.categories = vec![mod_catalog::CategoryTerm {
                    id: "technology".into(),
                    exclude: false,
                }];
                browser.choose_instance(Some(0), cx);
                assert_eq!(
                    browser.filters.categories.first().map(|t| t.id.as_str()),
                    Some("technology"),
                    "An instance changes compatibility without losing the category"
                );
                browser.choose_instance(Some(1), cx);
                browser.change_type(BrowseType::Modpack, cx);
                assert!(
                    browser.filters.categories.is_empty(),
                    "A type cannot reuse categories from the previous type"
                );
                assert!(browser.compatibility.is_none());
                assert!(!browser.installs_to_instance());
                browser.change_type(BrowseType::ResourcePack, cx);
                assert_eq!(browser.name, "Forge");
                assert!(!browser.compatibility.as_ref().unwrap().filters_loader());
                browser.queue.push(ChosenMod {
                    provider: Provider::Modrinth,
                    project: "pack".into(),
                    version: "v1".into(),
                    title: "Pack".into(),
                    icon: None,
                });
                browser.filters.categories = vec![mod_catalog::CategoryTerm {
                    id: "16x".into(),
                    exclude: false,
                }];
                browser.set_catalog_provider(Provider::CurseForge, cx);
                assert!(
                    browser.filters.categories.is_empty(),
                    "Providers have different category identifiers"
                );
                assert!(browser.queue.is_empty());
                assert_eq!(browser.name, "Forge");
                assert_eq!(browser.kind, ContentKind::ResourcePack);
                assert_eq!(browser.catalog_provider(), Provider::CurseForge);
                browser.working = true;
                browser.set_catalog_provider(Provider::Modrinth, cx);
                assert_eq!(
                    browser.catalog_provider(),
                    Provider::CurseForge,
                    "An active download cannot change providers"
                );
                browser.working = false;
                browser.choose_instance(Some(1), cx);
                assert!(browser.compatibility.is_none());
                assert!(browser.name.is_empty());
                // Manual filters are browse-only, survive a temporary instance target,
                // and cannot turn Download file into an installation.
                browser.change_type(BrowseType::Mod, cx);
                browser.change_manual_filter(true, "1.21.1".into(), cx);
                browser.change_manual_filter(false, "neoforge".into(), cx);
                let manual = browser.browse_compatibility();
                assert_eq!(manual.minecraft.as_deref(), Some("1.21.1"));
                assert_eq!(manual.loader.as_deref(), Some("neoforge"));
                assert!(browser.compatibility.is_none());
                assert!(!browser.installs_to_instance());
                browser.choose_instance(Some(0), cx);
                assert_eq!(
                    browser.browse_compatibility().minecraft.as_deref(),
                    Some("26.3")
                );
                assert_eq!(
                    browser.browse_compatibility().loader.as_deref(),
                    Some("fabric")
                );
                browser.change_manual_filter(true, "1.10.2".into(), cx);
                browser.choose_instance(None, cx);
                assert_eq!(browser.browse_compatibility(), manual);
                browser.change_type(BrowseType::ResourcePack, cx);
                assert!(browser.browse_compatibility().loader.is_none());
                browser.change_type(BrowseType::Modpack, cx);
                assert_eq!(browser.browse_compatibility(), manual);
                browser.change_type(BrowseType::Mod, cx);
                browser.filters.categories = vec![mod_catalog::CategoryTerm {
                    id: "category".into(),
                    exclude: false,
                }];
                browser.queue.push(ChosenMod {
                    provider: Provider::CurseForge,
                    project: "1".into(),
                    version: "1".into(),
                    title: "Mod".into(),
                    icon: None,
                });
                browser.change_manual_filter(false, "neoforge".into(), cx);
                assert_eq!(
                    browser.queue.len(),
                    1,
                    "Repeating a filter preserves the queue"
                );
                browser.change_manual_filter(false, "fabric".into(), cx);
                assert!(
                    browser.queue.is_empty(),
                    "A compatibility change invalidates the queue"
                );
                assert_eq!(
                    browser.filters.categories.first().map(|t| t.id.as_str()),
                    Some("category")
                );
                browser.change_manual_filter(true, String::new(), cx);
                assert_eq!(
                    browser.browse_compatibility().loader.as_deref(),
                    Some("fabric")
                );
                browser.change_manual_filter(false, "forge".into(), cx);
                assert_eq!(
                    browser.browse_compatibility().loader.as_deref(),
                    Some("forge")
                );
                browser.set_catalog_provider(Provider::Modrinth, cx);
                browser.change_manual_filter(false, "forge".into(), cx);
                assert_eq!(
                    browser.browse_compatibility().loader.as_deref(),
                    Some("forge")
                );
                browser.set_catalog_provider(Provider::CurseForge, cx);
                assert_eq!(
                    browser.browse_compatibility().loader.as_deref(),
                    Some("forge")
                );
                browser.working = true;
                browser.change_manual_filter(true, "1.20.1".into(), cx);
                assert!(browser.browse_compatibility().minecraft.is_none());
                browser.choose_instance(Some(0), cx);
                assert!(
                    browser.compatibility.is_none(),
                    "The target cannot change during an installation"
                );
            })
            .unwrap();
    }
}
