//! World backups in the editor's Worlds section: back up now, and list the
//! selected world's backups (automatic before Global/Sync, or manual) with
//! «Restore». Restoring keeps the current world as another backup and in trash.
use super::WorldManager;
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{theme, ui::button::button};
use gpui::{Context, Role, Window, div, prelude::*, px, rgb};
use noxmera_core::world_backups::{self, Reason, WorldBackup};

#[derive(Clone)]
pub(super) struct BackupsDialog {
    pub world: String,
    pub list: Vec<WorldBackup>,
}

use crate::i18n::tr;

fn reason_label(reason: Reason, cx: &gpui::App) -> String {
    match reason {
        Reason::Global => tr(cx, "Before a Global update", "Antes de actualizar Global"),
        Reason::Sync => tr(cx, "Before Sync", "Antes de Sync"),
        Reason::Manual => tr(cx, "Manual", "Manual"),
        Reason::Restore => tr(cx, "Before restoring", "Antes de restaurar"),
    }
}

/// Local date and time of a backup, like the rest of the editor.
fn when(created: u64) -> String {
    chrono::DateTime::from_timestamp(created as i64, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%d/%m/%Y %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.)
    }
}

impl WorldManager {
    /// Back up the selected worlds (or all) now, skipping unchanged ones.
    pub(super) fn backup_now(&mut self, cx: &mut Context<Self>) {
        let Ok(directory) = self.instances.directory(&self.name) else {
            return;
        };
        let game = self.game.clone();
        let name = self.name.clone();
        self.job(
            move || {
                let _reservation = game.reserve_modification(&name)?;
                world_backups::backup_worlds(&directory, Reason::Manual)
            },
            |this, made, cx| {
                this.message = Some(if made.is_empty() {
                    tr(
                        cx,
                        "No changes since the last backup.",
                        "Sin cambios desde la última copia.",
                    )
                } else if crate::i18n::is_english(cx) {
                    format!("Backed up {} world(s).", made.len())
                } else {
                    format!("Copia hecha de {} mundo(s).", made.len())
                });
            },
            cx,
        );
    }

    pub(super) fn open_backups(&mut self, cx: &mut Context<Self>) {
        let Some(world) = self.selected.iter().next().cloned() else {
            return;
        };
        let Ok(directory) = self.instances.directory(&self.name) else {
            return;
        };
        let selected = world.clone();
        self.job(
            move || {
                Ok(world_backups::list_backups(&directory)
                    .into_iter()
                    .filter(|backup| backup.world == selected)
                    .collect::<Vec<_>>())
            },
            move |this, list, _| {
                this.backups = Some(BackupsDialog { world, list });
            },
            cx,
        );
    }

    fn restore_backup(&mut self, backup: WorldBackup, cx: &mut Context<Self>) {
        let Ok(directory) = self.instances.directory(&self.name) else {
            return;
        };
        self.backups = None;
        self.restore_focus = true;
        let done = tr(cx, "World restored.", "Mundo restaurado.");
        self.mutate(
            move |_| {
                world_backups::restore(&directory, &backup)?;
                Ok(done)
            },
            cx,
        );
    }

    pub(super) fn render_backups(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Deferred> {
        let dialog = self.backups.as_ref()?;
        let p = theme::palette(cx);
        let blocked = self.busy || self.game.is_active(&self.name);
        let mut list = div()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.border));
        if dialog.list.is_empty() {
            list = list.child(div().p_3().text_size(crate::ui::typography::sm()).text_color(rgb(p.muted)).child(tr(
                cx,
                "No backups yet. Noxmera makes one before updating a Global pack or applying Sync.",
                "Todavía no hay copias. Noxmera hace una antes de actualizar un pack de Global o aplicar Sync.",
            )));
        }
        for (index, backup) in dialog.list.iter().enumerate() {
            let chosen = backup.clone();
            list = list.child(
                div()
                    .id(("world-backup", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(crate::ui::typography::sm())
                                    .truncate()
                                    .child(when(backup.created)),
                            )
                            .child(
                                div()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.muted))
                                    .truncate()
                                    .child(format!(
                                        "{} | {}",
                                        reason_label(backup.reason, cx),
                                        size(backup.size)
                                    )),
                            ),
                    )
                    .child(button(
                        ("world-backup-restore", index),
                        tr(cx, "Restore", "Restaurar"),
                        blocked,
                        move |this: &mut Self, _, cx| this.restore_backup(chosen.clone(), cx),
                        cx,
                    )),
            );
        }
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.backups = None;
            this.restore_focus = true;
            cx.notify();
        };
        Some(
            crate::ui::closing::deferred(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::motion::dialog(
                        div()
                            .id("world-backups-dialog")
                            .debug_selector(|| "world-backups-dialog".into())
                            .role(Role::Dialog)
                            .w((window.viewport_size().width - px(32.)).min(px(480.)))
                            .max_h(window.viewport_size().height - px(32.))
                            .overflow_y_scroll().with_scrollbars()
                            .p_5()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(p.border))
                            .on_key_down(cx.listener(
                                move |this, event: &gpui::KeyDownEvent, _, cx| {
                                    if event.keystroke.key == "escape" {
                                        close(this, cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .child(div().text_size(crate::ui::typography::lg()).truncate().child(
                                if crate::i18n::is_english(cx) {
                                    format!("Backups of “{}”", dialog.world)
                                } else {
                                    format!("Copias de «{}»", dialog.world)
                                },
                            ))
                            .child(div().text_size(crate::ui::typography::sm()).text_color(rgb(p.muted)).child(tr(
                                cx,
                                "Restoring replaces the world; the current one is backed up first and moved to the trash, so nothing is lost.",
                                "Restaurar reemplaza el mundo; el actual se copia antes y va a la papelera, así que no se pierde nada.",
                            )))
                            .child(list)
                            .child(
                                div().flex().justify_end().child(button(
                                    "world-backups-close",
                                    tr(cx, "Close", "Cerrar"),
                                    false,
                                    move |this: &mut Self, _, cx| close(this, cx),
                                    cx,
                                )),
                            ), cx)),
            )
            .priority(2),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::NetworkRuntime;
    use noxmera_core::{InstanceStore, game::GameLauncher};

    #[gpui::test]
    fn backup_now_lists_the_selected_world_and_restores_it(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        instances
            .create(&noxmera_core::Instance::new("test".into(), "1.20.1".into()))
            .unwrap();
        let world = instances.directory("test").unwrap().join("saves/Survival");
        std::fs::create_dir_all(world.join("region")).unwrap();
        std::fs::write(world.join("level.dat"), b"level").unwrap();
        std::fs::write(world.join("region/r.0.0.mca"), b"good chunks").unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
            crate::ui::list_search::init(cx);
        });
        let view = cx.open_window(gpui::size(px(800.), px(500.)), |_, cx| {
            WorldManager::new(
                instances.clone(),
                "test".into(),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                cx,
            )
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| this.backup_now(cx)).unwrap();
        cx.run_until_parked();
        std::fs::write(world.join("region/r.0.0.mca"), b"broken by an update").unwrap();
        view.update(cx, |this, _, cx| {
            this.selected.insert("Survival".into());
            this.open_backups(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        assert!(
            gpui::VisualTestContext::from_window(view.into(), cx)
                .debug_bounds("world-backups-dialog")
                .is_some()
        );
        let backup = view
            .read_with(cx, |this, _| {
                let dialog = this.backups.as_ref().unwrap();
                assert_eq!(dialog.list.len(), 1);
                assert_eq!(dialog.list[0].reason, Reason::Manual);
                dialog.list[0].clone()
            })
            .unwrap();
        view.update(cx, |this, _, cx| this.restore_backup(backup, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(world.join("region/r.0.0.mca")).unwrap(),
            b"good chunks"
        );
        view.read_with(cx, |this, _| assert!(this.backups.is_none()))
            .unwrap();
    }
}
