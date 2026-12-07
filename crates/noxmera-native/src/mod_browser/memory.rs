//! Keep navigation/download state, reclaim disposable pixels after a focus grace period.
use super::*;
use std::time::Duration;

const INACTIVE_GRACE: Duration = Duration::from_secs(30);

impl ModBrowser {
    pub(super) fn images_enabled(&self) -> bool {
        self.visible && !self.images_suspended
    }

    pub(crate) fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.update_image_activity(cx);
        cx.notify();
    }

    pub(super) fn window_activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        self.update_image_activity(cx);
    }

    fn suspend_images(&mut self, cx: &mut Context<Self>) {
        self.images_suspended = true;
        self.inactive_task = None;
        self.icon_task = None;
        self.icon_range = 0..0;
        self.clear_images(cx);
        // Retain only dimensions so the README's scroll position/layout survives.
        self.release_readme_images(cx);
        cx.notify();
    }

    pub(super) fn update_image_activity(&mut self, cx: &mut Context<Self>) {
        self.inactive_task = None;
        if !self.visible {
            self.suspend_images(cx);
        } else if self.window_active {
            self.images_suspended = false;
            self.load_icons(cx);
            self.load_readme_images(cx);
            self.load_mod_icons(cx);
            cx.notify();
        } else if !self.images_suspended {
            // A single cancelable timer, never polling or restarted from render.
            self.inactive_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(INACTIVE_GRACE).await;
                let _ = this.update(cx, |this, cx| {
                    if !this.window_active {
                        this.suspend_images(cx);
                    }
                });
            }));
        }
    }
}
