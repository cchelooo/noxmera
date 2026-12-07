use super::*;

fn init(cx: &mut gpui::TestAppContext, root: &std::path::Path) {
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root));
        crate::ui::input::init(cx);
        cx.bind_keys([
            gpui::KeyBinding::new("tab", crate::FocusNext, None),
            gpui::KeyBinding::new("shift-tab", crate::FocusPrevious, None),
            gpui::KeyBinding::new("escape", crate::CloseWindow, None),
        ]);
    });
}

#[gpui::test]
fn editors_keep_drafts_validate_and_inherit_independently(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(temp.path());
    init(cx, temp.path());
    for component in Component::ALL {
        let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
            RecipeSettings::new(paths.clone(), Default::default(), component, cx)
        });
        cx.run_until_parked();
        view.update(cx, |this, _, cx| {
            assert!(!this.apply_existing && !this.busy);
            assert!(this.store.load().unwrap().is_none());
            let (&index, input) = this.inputs.first_key_value().unwrap();
            let input = input.clone();
            let key = this.fields[index].key.clone();
            input.update(cx, |input, cx| input.set_value("invalid", cx));
            this.save(cx);
            assert!(!this.busy && this.message.is_some());
            assert!(this.store.load().unwrap().is_none());
            input.clone().update(cx, |input, cx| {
                input.set_value(&this.profile.values[&key].to_string(), cx)
            });
            this.profile.enabled = component != Component::Rei;
            this.save(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let saved = SettingsStore::new(paths.clone(), component)
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(saved.enabled, component != Component::Rei);
        saved.validate().unwrap();
        for english in [true, false] {
            cx.update(|cx| {
                cx.global_mut::<theme::Theme>().language = if english {
                    theme::Language::English
                } else {
                    theme::Language::Spanish
                }
            });
            for size in [(560., 400.), (760., 620.), (1000., 720.)] {
                cx.simulate_window_resize(view.into(), gpui::size(px(size.0), px(size.1)));
                let categories = view
                    .read_with(cx, |this, _| {
                        this.fields
                            .iter()
                            .map(|d| d.category.clone())
                            .collect::<std::collections::BTreeSet<_>>()
                    })
                    .unwrap();
                for category in categories {
                    view.update(cx, |this, _, _| {
                        this.category = category;
                        this.scroll = UniformListScrollHandle::new();
                    })
                    .unwrap();
                    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                }
                // Every complex control draws inside a bounded modal, including empty lists.
                let complex = view
                    .read_with(cx, |this, _| {
                        this.fields
                            .iter()
                            .enumerate()
                            .filter(|(_, d)| {
                                matches!(
                                    d.kind,
                                    Kind::Keys
                                        | Kind::List
                                        | Kind::Panels
                                        | Kind::Alignment
                                        | Kind::Integers
                                )
                            })
                            .map(|(i, _)| i)
                            .collect::<Vec<_>>()
                    })
                    .unwrap();
                for index in complex {
                    view.update(cx, |this, window, cx| this.edit(index, window, cx))
                        .unwrap();
                    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                        .unwrap();
                    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
                    let bounds = visual.debug_bounds("recipe-edit-dialog").unwrap();
                    assert!(
                        bounds.size.height > px(80.)
                            && bounds.size.height <= px(size.1 - 32.) + px(1.)
                    );
                    assert!(bounds.origin.x >= px(0.) && bounds.origin.y >= px(0.));
                    view.update(cx, |this, _, cx| this.close_edit(cx)).unwrap();
                }
            }
        }
        cx.update_window(view.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
    let instances = noxmera_core::InstanceStore::new(paths);
    instances
        .create(&noxmera_core::Instance::new("future".into(), "26.2".into()))
        .unwrap();
    let dir = instances.directory("future").unwrap();
    for component in Component::ALL {
        assert_eq!(
            dir.join(component.pending()).exists(),
            component != Component::Rei
        );
    }
}

#[gpui::test]
fn recipe_bindings_capture_tab_mouse_modifiers_and_cancel_draft(cx: &mut gpui::TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    init(cx, temp.path());
    let view = cx.open_window(gpui::size(px(560.), px(400.)), |_, cx| {
        RecipeSettings::new(
            LauncherPaths::new(temp.path()),
            Default::default(),
            Component::Emi,
            cx,
        )
    });
    cx.run_until_parked();
    let index = view
        .read_with(cx, |this, _| {
            this.fields
                .iter()
                .position(|d| d.key == "binds.view-recipes")
                .unwrap()
        })
        .unwrap();
    view.update(cx, |this, window, cx| {
        this.edit(index, window, cx);
        this.record(0, window, cx);
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "tab");
    view.update(cx, |this, window, cx| {
        assert_eq!(this.editing.as_ref().unwrap().value[0], "key.keyboard.tab");
        assert!(this.recording.is_none());
        this.change_modifier(0, "ctrl", cx);
        this.change_modifier(0, "alt", cx);
        this.record(0, window, cx);
    })
    .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    visual.simulate_mouse_down(
        gpui::point(px(80.), px(260.)),
        gpui::MouseButton::Navigate(gpui::NavigationDirection::Back),
        Default::default(),
    );
    cx.run_until_parked();
    view.update(cx, |this, window, cx| {
        assert_eq!(
            this.editing.as_ref().unwrap().value[0],
            "ctrl alt key.mouse.4"
        );
        this.record(0, window, cx);
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "escape");
    view.update(cx, |this, _, cx| {
        assert!(this.recording.is_none() && this.editing.is_some());
        this.commit_edit(cx);
    })
    .unwrap();
    view.update(cx, |this, window, cx| {
        assert_eq!(
            this.profile.values["binds.view-recipes"][0],
            "ctrl alt key.mouse.4"
        );
        this.edit(index, window, cx);
        this.change_modifier(0, "shift", cx);
    })
    .unwrap();
    cx.simulate_keystrokes(view.into(), "escape");
    view.update(cx, |this, _, cx| {
        assert!(this.editing.is_none());
        assert_eq!(
            this.profile.values["binds.view-recipes"][0],
            "ctrl alt key.mouse.4"
        );
        this.save(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let saved = SettingsStore::new(LauncherPaths::new(temp.path()), Component::Emi)
        .load()
        .unwrap()
        .unwrap();
    assert_eq!(
        saved.values["binds.view-recipes"][0],
        "ctrl alt key.mouse.4"
    );
}
