//! A slider over a short list of positions (Minecraft's fullscreen resolution): click,
//! drag, arrows and the mouse wheel move it; the owner keeps the value.
use crate::theme;
use gpui::{
    Bounds, Context, Div, FocusHandle, MouseButton, Pixels, Role, SharedString, Stateful,
    WeakEntity, canvas, div, prelude::*, px, relative, rgb,
};
use std::{cell::Cell, rc::Rc};

type Change<T> = Rc<dyn Fn(&mut T, usize, &mut Context<T>)>;

#[derive(Clone)]
pub(crate) struct StepSlider {
    focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    dragging: Rc<Cell<bool>>,
    wheel: Rc<Cell<f32>>,
}

impl StepSlider {
    pub fn new(cx: &mut gpui::App) -> Self {
        Self {
            focus: cx.focus_handle(),
            bounds: Default::default(),
            dragging: Default::default(),
            wheel: Default::default(),
        }
    }

    fn position(bounds: Bounds<Pixels>, x: Pixels, count: usize) -> usize {
        if count < 2 || bounds.size.width <= px(12.) {
            return 0;
        }
        let fraction =
            ((x - bounds.origin.x - px(6.)) / (bounds.size.width - px(12.))).clamp(0., 1.);
        (fraction * (count - 1) as f32).round() as usize
    }

    /// `index` of `count` positions; `change` gets the new position.
    #[allow(clippy::too_many_arguments)]
    pub fn view<T: 'static>(
        &self,
        id: &'static str,
        label: SharedString,
        count: usize,
        index: usize,
        disabled: bool,
        change: impl Fn(&mut T, usize, &mut Context<T>) + 'static,
        cx: &mut Context<T>,
    ) -> Stateful<Div> {
        let palette = theme::palette(cx);
        let last = count.saturating_sub(1);
        let index = index.min(last);
        let amount = if last == 0 {
            0.
        } else {
            index as f32 / last as f32
        };
        let color = if disabled {
            palette.disabled
        } else {
            palette.focus
        };
        let change: Change<T> = Rc::new(change);
        let entity: WeakEntity<T> = cx.entity().downgrade();
        let measured = self.bounds.clone();
        let pointer = (self.clone(), change.clone());
        let keys = change.clone();
        let wheel = (self.clone(), change.clone());
        let events = (self.clone(), change, entity);
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Slider)
            .aria_label(label)
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_w(px(80.))
            .h(px(32.))
            .when(!disabled && count > 1, |track| {
                track
                    .tab_index(0)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            let (slider, change) = &pointer;
                            slider.focus.focus(window, cx);
                            slider.dragging.set(true);
                            let position =
                                Self::position(slider.bounds.get(), event.position.x, count);
                            change(this, position, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        let position = match event.keystroke.key.as_str() {
                            "left" | "down" => index.saturating_sub(1),
                            "right" | "up" => (index + 1).min(last),
                            "home" => 0,
                            "end" => last,
                            _ => return,
                        };
                        keys(this, position, cx);
                        cx.stop_propagation();
                    }))
                    .on_scroll_wheel(cx.listener(
                        move |this, event: &gpui::ScrollWheelEvent, window, cx| {
                            let (slider, change) = &wheel;
                            let steps = crate::ui::memory_slider::wheel_steps(
                                event,
                                window.line_height(),
                                &slider.wheel,
                            );
                            if steps != 0 {
                                let moved = (index as i64 + i64::from(steps)).clamp(0, last as i64);
                                change(this, moved as usize, cx);
                            }
                            cx.stop_propagation();
                        },
                    ))
            })
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(14.))
                    .h(px(4.))
                    .bg(rgb(palette.border)),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(14.))
                    .w(relative(amount))
                    .h(px(4.))
                    .bg(rgb(color)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(amount))
                    .ml(px(-12. * amount))
                    .top(px(8.))
                    .w(px(12.))
                    .h(px(16.))
                    .bg(rgb(color)),
            )
            .child(
                canvas(
                    move |bounds, _, _| measured.set(bounds),
                    move |_, (), window, _| {
                        if disabled {
                            return;
                        }
                        let moving = events.clone();
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                            let (slider, change, entity) = &moving;
                            if !phase.capture() || !slider.dragging.get() {
                                return;
                            }
                            if event.pressed_button != Some(MouseButton::Left) {
                                slider.dragging.set(false);
                                return;
                            }
                            let position =
                                Self::position(slider.bounds.get(), event.position.x, count);
                            let change = change.clone();
                            let _ = entity.update(cx, |this, cx| change(this, position, cx));
                            cx.stop_propagation();
                        });
                        let releasing = events.0.clone();
                        window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, _| {
                            if phase.capture() && event.button == MouseButton::Left {
                                releasing.dragging.set(false);
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}
