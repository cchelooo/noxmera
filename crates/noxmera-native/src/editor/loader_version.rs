//! Settings → General: the version of the loader the instance already has. The choice is
//! part of the settings draft; the list is read once, when the page first opens.
use super::{settings_view::tr, *};
use crate::{
    ui::panels as form,
    ui::select::{OptionItem, Select, Selection},
};
use noxmera_core::loaders::{self, Loader};

pub(super) struct LoaderVersions {
    select: Entity<Select>,
    /// Newest first. Empty until it loads.
    versions: Vec<String>,
    task: Option<Task<()>>,
    error: Option<String>,
    _subscription: gpui::Subscription,
}

impl LoaderVersions {
    pub(super) fn new(cx: &mut Context<InstanceEditor>) -> Self {
        let select = cx.new(|cx| Select::new("Seleccionar versión del modloader", cx));
        let subscription = cx.subscribe(
            &select,
            |this: &mut InstanceEditor, _, selection: &Selection, cx| {
                if !this.busy
                    && let Some(editor) = &mut this.editor
                {
                    editor.draft.loader_version = Some(selection.0.clone());
                    this.message = None;
                }
                this.show_loader_version(cx);
                cx.notify();
            },
        );
        Self {
            select,
            versions: Vec::new(),
            task: None,
            error: None,
            _subscription: subscription,
        }
    }
}

impl InstanceEditor {
    /// The instance's loader, or `None` for Vanilla.
    fn loader(&self) -> Option<Loader> {
        let key = self.editor.as_ref()?.document.instance.loader.as_deref()?;
        Loader::ALL
            .into_iter()
            .find(|loader| loader.key() == Some(key))
    }

    pub(super) fn load_loader_versions(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Settings
            || self.settings_page != SettingsPage::General
            || self.loader_versions.task.is_some()
            || !self.loader_versions.versions.is_empty()
            // The network thread breaks GPUI's deterministic tests.
            || cfg!(test)
        {
            return;
        }
        let (Some(loader), Some(editor)) = (self.loader(), &self.editor) else {
            return;
        };
        let minecraft = editor.document.instance.version.clone();
        self.loader_versions.error = None;
        let mut request = self
            .runtime
            .spawn(async move { loaders::versions(loader, &minecraft).await });
        self.loader_versions.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.loader_versions.task = None;
                match result {
                    Ok(versions) => this.set_loader_versions(versions, cx),
                    Err(error) => {
                        log::warn!("Could not list loader versions: {error}");
                        this.loader_versions.error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn set_loader_versions(&mut self, versions: Vec<String>, cx: &mut Context<Self>) {
        self.loader_versions.versions = versions;
        let items = self
            .loader_versions
            .versions
            .iter()
            .map(|version| OptionItem::new(version.clone(), version.clone()))
            .collect();
        self.loader_versions
            .select
            .update(cx, |select, cx| select.set_items(items, None, cx));
        self.show_loader_version(cx);
    }

    /// The selector shows the draft, also before the list arrives or if the list
    /// lacks that version.
    pub(super) fn show_loader_version(&mut self, cx: &mut Context<Self>) {
        let version = self
            .editor
            .as_ref()
            .and_then(|editor| editor.draft.loader_version.clone());
        self.loader_versions.select.update(cx, |select, cx| {
            if let Some(version) = &version {
                select.ensure_item(OptionItem::new(version.clone(), version.clone()), cx);
            }
            select.set_selected(version, cx);
        });
    }

    pub(super) fn loader_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let loader = self.loader()?;
        let state = &self.loader_versions;
        let mut card = form::card("Modloader", div(), cx).child(form::row(
            crate::i18n::localized_format!(
                cx,
                "{loader} version",
                "Versión de {loader}",
                loader = loader.label()
            ),
            div()
                .debug_selector(|| "editor-loader-version".into())
                .w(px(crate::ui::typography::grow(220.)))
                .min_w_0()
                .child(state.select.clone()),
        ));
        if state.task.is_some() {
            card = card.child(crate::ui::progress::loading(
                "editor-loader-loading",
                crate::i18n::text(cx, "Cargando versiones compatibles…"),
                cx,
            ));
        } else if state.error.is_some() {
            card = card
                .child(form::note(
                    tr(
                        cx,
                        "The list of versions could not be loaded. Check your connection.",
                        "No se pudo cargar la lista de versiones. Comprueba tu conexión.",
                    ),
                    cx,
                ))
                .child(div().flex().child(button(
                    "editor-loader-retry",
                    crate::i18n::text(cx, "Reintentar"),
                    self.busy,
                    |this: &mut Self, _, cx| this.load_loader_versions(cx),
                    cx,
                )));
        }
        Some(card)
    }
}
