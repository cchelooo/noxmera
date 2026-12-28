//! «Find the version for X on Modrinth» in the panel of a resource or data pack
//! made for another Minecraft version, and the swap for the version it finds.
use super::*;
use noxmera_core::mod_catalog::{Compatibility, PackVersion, Release};

pub(super) enum PackSearch {
    Searching,
    Answer(PackVersion),
    Replacing,
    Failed(String),
}
/// The search for one file; another selection shows the button again.
pub(super) struct PackLookup {
    file: String,
    state: PackSearch,
    _task: Option<Task<()>>,
}

impl ModManager {
    fn lookup_for(&self, file: &str) -> Option<&PackSearch> {
        self.pack_lookup
            .as_ref()
            .filter(|lookup| lookup.file == file)
            .map(|lookup| &lookup.state)
    }

    fn find_pack_version(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.detail_row() else {
            return;
        };
        let file = row.entry.file_name.clone();
        let (store, instances, name) = (
            self.store.clone(),
            self.instances.clone(),
            self.name.clone(),
        );
        let kind = self.store.kind();
        let paths = self.instances.paths().clone();
        let hashed = file.clone();
        let mut request = self.runtime.spawn(async move {
            let (sha1, compatibility) = tokio::task::spawn_blocking(move || {
                let sha1 = store.sha1(&hashed)?;
                let instance = instances.load(&name).map_err(|e| e.to_string())?.instance;
                Ok::<_, String>((sha1, Compatibility::for_content(&instance, kind)))
            })
            .await
            .map_err(|_| "No se pudo leer el pack".to_string())??;
            noxmera_core::mod_catalog::CatalogApi::new(&paths)
                .pack_version(&sha1, &compatibility)
                .await
        });
        let task = cx.spawn({
            let file = file.clone();
            async move |this, cx| {
                let result = (&mut request.handle).await;
                let _ = this.update(cx, |this, cx| {
                    this.answer_lookup(
                        &file,
                        match result {
                            Ok(Ok(version)) => PackSearch::Answer(version),
                            Ok(Err(error)) => PackSearch::Failed(error),
                            Err(_) => PackSearch::Failed("La búsqueda se interrumpió".into()),
                        },
                        cx,
                    )
                });
            }
        });
        self.pack_lookup = Some(PackLookup {
            file,
            state: PackSearch::Searching,
            _task: Some(task),
        });
        cx.notify();
    }

    fn answer_lookup(&mut self, file: &str, state: PackSearch, cx: &mut Context<Self>) {
        if let Some(lookup) = self
            .pack_lookup
            .as_mut()
            .filter(|lookup| lookup.file == file)
        {
            lookup.state = state;
            lookup._task = None;
            cx.notify();
        }
    }

    fn replace_pack(&mut self, cx: &mut Context<Self>) {
        if !self.can_change_files() {
            return;
        }
        let Some(lookup) = self.pack_lookup.as_mut() else {
            return;
        };
        let PackSearch::Answer(PackVersion::Found(release)) = &lookup.state else {
            return;
        };
        let (old, release) = (lookup.file.clone(), release.clone());
        lookup.state = PackSearch::Replacing;
        let store = self.store.clone();
        let mut request = self.runtime.spawn(noxmera_core::mod_catalog::replace_pack(
            store,
            old.clone(),
            *release,
        ));
        lookup._task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(new)) => {
                    this.pack_lookup = None;
                    this.message = Some(crate::i18n::localized_format!(
                        cx,
                        "{} was replaced by {}. The old file is in the {trash}.",
                        "{} se reemplazó por {}. El anterior está en la {trash}.",
                        old,
                        new,
                        trash = crate::platform::trash(cx)
                    ));
                    this.selected = BTreeSet::from([new]);
                    this.refresh_current(cx);
                }
                Ok(Err(error)) => this.answer_lookup(&old, PackSearch::Failed(error), cx),
                Err(_) => this.answer_lookup(
                    &old,
                    PackSearch::Failed("La descarga se interrumpió".into()),
                    cx,
                ),
            });
        }));
        cx.notify();
    }

    /// Under the explanation of a pack for another version: the button, then what
    /// Modrinth answered. One keyboard zone.
    pub(super) fn render_pack_lookup(
        &self,
        file: &str,
        minecraft: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = theme::palette(cx);
        let note = |text: String, color: u32| {
            div()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(color))
                .child(text)
        };
        let zone = crate::ui::zone::zone(div(), &self.detail_focus)
            .tab_group()
            .tab_index(2)
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .pt_1();
        match self.lookup_for(file) {
            None => zone.child(button(
                "pack-find-version",
                crate::i18n::localized_format!(
                    cx,
                    "Find the version for {} on Modrinth",
                    "Buscar en Modrinth la versión para {}",
                    minecraft
                ),
                !self.can_change_files(),
                |this, _, cx| this.find_pack_version(cx),
                cx,
            )),
            Some(PackSearch::Searching) => zone.child(note(
                crate::i18n::localized_format!(cx, "Searching Modrinth", "Buscando en Modrinth"),
                p.muted,
            )),
            Some(PackSearch::Replacing) => zone.child(note(
                crate::i18n::localized_format!(cx, "Replacing the pack", "Reemplazando el pack"),
                p.muted,
            )),
            Some(PackSearch::Failed(error)) => zone.child(note(
                crate::i18n::localized_format!(
                    cx,
                    "Could not search Modrinth: {}",
                    "No se pudo buscar en Modrinth: {}",
                    crate::i18n::shown(cx, error)
                ),
                p.warning,
            )),
            Some(PackSearch::Answer(PackVersion::NotOnModrinth)) => zone.child(note(
                crate::i18n::localized_format!(
                    cx,
                    "This pack is not on Modrinth.",
                    "Este pack no está en Modrinth."
                ),
                p.muted,
            )),
            Some(PackSearch::Answer(PackVersion::NoVersion)) => zone.child(note(
                crate::i18n::localized_format!(
                    cx,
                    "Modrinth has no version of this pack for Minecraft {}.",
                    "Modrinth no tiene una versión de este pack para Minecraft {}.",
                    minecraft
                ),
                p.muted,
            )),
            Some(PackSearch::Answer(PackVersion::Same)) => zone.child(note(
                crate::i18n::localized_format!(
                    cx,
                    "Modrinth lists this same file for Minecraft {}.",
                    "Modrinth indica este mismo archivo para Minecraft {}.",
                    minecraft
                ),
                p.muted,
            )),
            Some(PackSearch::Answer(PackVersion::Found(release))) => zone
                .child(note(found_text(release, minecraft, cx), p.text))
                .child(button(
                    "pack-replace-version",
                    crate::i18n::localized_format!(cx, "Replace", "Reemplazar"),
                    !self.can_change_files(),
                    |this, _, cx| this.replace_pack(cx),
                    cx,
                )),
        }
    }
}

fn found_text(release: &Release, minecraft: &str, cx: &gpui::App) -> String {
    let file = release
        .file
        .as_ref()
        .map(|file| file.name.as_str())
        .unwrap_or_default();
    crate::i18n::localized_format!(
        cx,
        "Modrinth has {} ({}) for Minecraft {}.",
        "Modrinth tiene {} ({}) para Minecraft {}.",
        release.name,
        file,
        minecraft
    )
}
