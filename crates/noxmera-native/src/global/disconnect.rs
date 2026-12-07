//! Shared context-menu operation; keeps local game files and validates the reviewed binding.
use super::*;
impl Data {
    pub(super) fn mark_retired(&mut self, id: String) {
        self.local.remove(&id);
        if self
            .bound
            .as_ref()
            .is_some_and(|bound| bound.instance_id == id)
        {
            self.bound = None;
        }
        if let Some(source) = &mut self.snapshot
            && source
                .binding
                .as_ref()
                .is_some_and(|bound| bound.instance_id == id)
        {
            source.binding = None;
            source.manifest.instance_id = "0".repeat(32);
            source.manifest.revision = 1;
        }
        if self
            .details
            .as_ref()
            .is_some_and(|details| details.manifest.instance_id == id)
        {
            self.details = None;
            self.artwork = None;
            self.members.clear();
        }
        self.retired.insert(id);
    }
}
#[derive(Clone)]
pub(crate) struct Disconnect {
    pub name: String,
    pub id: String,
    pub endpoint: String,
    pub owner: String,
    pub viewer: String,
    pub local_names: Vec<String>,
}
impl Disconnect {
    pub fn sharing(&self) -> bool {
        self.owner == self.viewer
    }
    pub fn label(&self, english: bool) -> &'static str {
        match (self.sharing(), english) {
            (true, true) => "Stop sharing",
            (false, true) => "Stop following",
            (true, false) => "Dejar de compartir",
            (false, false) => "Dejar de seguir",
        }
    }
    pub fn description(&self, english: bool) -> String {
        let detail = match (self.sharing(), english) {
            (true, true) => {
                "The publication and its remote files will be removed. Everyone keeps their local copy."
            }
            (true, false) => {
                "Se retirarán la publicación y sus archivos remotos. Todos conservan su copia local."
            }
            (false, true) => "Your local instances and files will be kept.",
            (false, false) => "Se conservarán tus instancias locales y sus archivos.",
        };
        format!("{} «{}»? {detail}", self.label(english), self.name)
    }
    pub async fn execute(self, store: InstanceStore) -> Result<(), String> {
        let endpoint = ServiceSettings::load(&store)?.endpoint;
        let same_service = endpoint.trim_end_matches('/') == self.endpoint.trim_end_matches('/');
        if self.sharing() {
            if !same_service {
                return Err("This instance belongs to another Global service".into());
            }
            let client = Client::connect(&store).await?;
            if client.identity.uuid != self.viewer {
                return Err("The Minecraft account changed; review the action again".into());
            }
            client.unpublish(&self.id).await?;
        } else if same_service && let Ok(client) = Client::connect(&store).await {
            if client.identity.uuid != self.viewer {
                return Err("The Minecraft account changed; review the action again".into());
            }
            // Leaving locally also works offline, as in the existing editor action.
            let _ = client.unfollow(&self.id).await;
        }
        tokio::task::spawn_blocking(move || {
            for name in &self.local_names {
                if let Some(bound) = global::binding(&store, name)?
                    && bound.instance_id == self.id
                    && bound.owner.uuid == self.owner
                    && bound.endpoint.trim_end_matches('/') == self.endpoint.trim_end_matches('/')
                {
                    global::stop_following(&store, name)?;
                }
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|_| "Could not unlink Global instance")?
    }
}
impl GlobalPanel {
    pub(super) fn apply_retirements(&mut self, cx: &mut Context<Self>) {
        if self.data.retired.is_empty() {
            return;
        }
        self.installed.retain(|_, bound| {
            bound.endpoint.trim_end_matches('/') != self.data.endpoint.trim_end_matches('/')
                || !self.data.retired.contains(&bound.instance_id)
        });
        cx.emit(GlobalEvent::Changed);
        if self.name.is_some() {
            cx.defer(|cx| {
                if let Some(root) = cx.try_global::<crate::launch_ui::LauncherRoot>().cloned() {
                    let _ = root.0.update(cx, |root, cx| root.global_changed(cx));
                }
            });
        }
    }
    /// Whether the library knows `name` is linked to Global (tests).
    #[cfg(test)]
    pub(crate) fn is_linked(&self, name: &str) -> bool {
        self.installed.contains_key(name)
    }
    pub(crate) fn local_disconnect(&self, name: &str, cx: &gpui::App) -> Option<Disconnect> {
        let bound = self.installed.get(name)?;
        let viewer = global::uuid(self.accounts.read(cx).uuid()?).ok()?;
        Some(Disconnect {
            name: name.into(),
            id: bound.instance_id.clone(),
            endpoint: bound.endpoint.clone(),
            owner: bound.owner.uuid.clone(),
            viewer,
            local_names: vec![name.into()],
        })
    }
    pub(super) fn catalog_disconnect(
        &self,
        target: &Summary,
        cx: &gpui::App,
    ) -> Option<Disconnect> {
        let viewer = global::uuid(self.accounts.read(cx).uuid()?).ok()?;
        if self.data.identity.as_ref()?.uuid != viewer {
            return None;
        }
        let local_names = self
            .installed
            .iter()
            .filter(|(_, bound)| {
                bound.instance_id == target.instance_id
                    && bound.owner.uuid == target.owner.uuid
                    && bound.endpoint.trim_end_matches('/')
                        == self.data.endpoint.trim_end_matches('/')
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        if target.owner.uuid != viewer && local_names.is_empty() {
            return None;
        }
        Some(Disconnect {
            name: target.name.clone(),
            id: target.instance_id.clone(),
            endpoint: self.data.endpoint.clone(),
            owner: target.owner.uuid.clone(),
            viewer,
            local_names,
        })
    }
    pub(crate) fn working(&self) -> bool {
        self.busy
    }
}
