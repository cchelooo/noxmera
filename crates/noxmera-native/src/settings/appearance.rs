//! Settings → Appearance: theme, icon and Cat Pack folders, the instance library view and
//! their dropdown items.
use super::*;

impl Settings {
    pub(super) fn reload_packs(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let root = self.root.clone();
        let assets = cx
            .try_global::<crate::appearance_packs::CustomPacks>()
            .map(|packs| packs.assets())
            .unwrap_or_default();
        let work = cx
            .background_executor()
            .spawn(async move { crate::appearance_packs::CustomPacks::load(&root, assets) });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let mut packs = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.error = !packs.warnings.is_empty();
                this.message = Some(if let Some(error) = packs.warnings.first() {
                    format!(
                        "{}: {error}",
                        tr(
                            cx,
                            "Some files were skipped",
                            "Se omitieron algunos archivos"
                        )
                    )
                    .into()
                } else {
                    format!(
                        "{}: {} Icons, {} Cat Packs",
                        tr(cx, "Packs loaded", "Paquetes cargados"),
                        packs.icons.len(),
                        packs.cats.len()
                    )
                    .into()
                });
                packs.install();
                cx.set_global(packs);
                this.icon_select.update(cx, |select, cx| {
                    select.set_items(
                        icon_items(cx, &this.icon_pack),
                        Some(this.icon_pack.key()),
                        cx,
                    );
                });
                this.cat_select.update(cx, |select, cx| {
                    select.set_items(
                        cat_items(cx, &this.draft.cat.pack),
                        Some(this.draft.cat.pack.key()),
                        cx,
                    );
                });
                cx.refresh_windows();
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn open_appearance_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let root = self.root.clone();
        let work = cx.background_executor().spawn(async move {
            let folder = crate::appearance_packs::prepare_folder(&root, index)?;
            gpui::http_client::Url::from_directory_path(folder)
                .map_err(|_| String::from("Ruta de carpeta inválida"))
        });
        self.busy = true;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(url) => cx.open_url(url.as_str()),
                    Err(error) => {
                        this.message = Some(crate::i18n::message(cx, &error).into());
                        this.error = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn appearance(&self, compact: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let mut appearance = section(cx, tr(cx, "Theme and icons", "Tema e iconos"));
        for index in 0usize..4 {
            let label = match index {
                0 => tr(cx, "Theme", "Tema"),
                1 => tr(cx, "Icons", "Iconos"),
                2 => "Logo".into(),
                _ => "Cat Pack".into(),
            };
            let chooser = if index == 0 {
                div().flex_1().min_w_0().child(self.theme_select.clone())
            } else if index == 1 {
                div().flex_1().min_w_0().child(self.icon_select.clone())
            } else if index == 2 {
                div().flex_1().min_w_0().child(self.logo_select.clone())
            } else {
                div().flex_1().min_w_0().child(self.cat_select.clone())
            };
            appearance = appearance.child(
                div()
                    .flex()
                    .gap_2()
                    .when(compact, |row| row.flex_col())
                    .when(!compact, |row| row.items_center())
                    .child(div().w(appearance_column(cx)).flex_shrink_0().child(label))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(chooser)
                            .when(index == 2, |row| {
                                row.child(crate::assets::logo_variant(32., self.logo, window, cx))
                            })
                            .when(index != 2, |row| {
                                row.child(
                                    button(
                                        ("appearance-open-folder", index),
                                        tr(cx, "Open folder", "Abrir carpeta"),
                                        self.busy,
                                        move |this, _, cx| {
                                            this.open_appearance_folder(
                                                if index == 3 { 2 } else { index },
                                                cx,
                                            )
                                        },
                                        cx,
                                    )
                                    .flex_shrink_0(),
                                )
                            }),
                    ),
            );
            if index == 0 {
                appearance = appearance.child(self.theme_actions(cx));
            }
        }
        appearance = appearance.child(button("appearance-reload", tr(cx, "Reload all", "Recargar todo"), self.busy, |this, _, cx| this.reload_packs(cx), cx))
            .child(note(cx, "Add a subfolder per custom icon or Cat Pack. Each folder includes instructions. Reload, select the pack and Apply.",
                "Añade una subcarpeta por paquete de iconos o Cat Pack. Cada carpeta incluye instrucciones. Recarga, elige el paquete y aplica."))
            .child(note(cx, "Cat Pack: use a PNG with any filename, up to 4 MiB and 1024 × 1024 pixels. No need to rename it.",
                "Cat Pack: usa un PNG con cualquier nombre, de hasta 4 MiB y 1024 × 1024 píxeles. No hace falta renombrarlo."));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(appearance)
            .child(self.interface_font_options(compact, cx))
            .child(self.cat_options(cx))
            .child(self.library_options(compact, cx))
            .children(self.custom_editor.as_ref().map(|editor| {
                section(cx, tr(cx, "Custom theme", "Tema personalizado")).child(editor.clone())
            }))
            // Last: the console font is the least visited (30/11).
            .child(
                section(cx, tr(cx, "Console font", "Fuente de consola")).child(
                    div()
                        .flex()
                        .gap_3()
                        .when(compact, |row| row.flex_col())
                        .child(div().flex_1().min_w_0().child(self.font_select.clone()))
                        .child(self.numeric(true, cx)),
                ),
            )
    }

    /// Settings → Appearance → Interface font: one for the text, one for titles.
    fn interface_font_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let mut fonts = section(cx, tr(cx, "Interface font", "Fuente de la interfaz"));
        for (index, select) in self.interface_fonts.iter().enumerate() {
            let label = match index {
                0 => tr(cx, "Text", "Texto"),
                _ => tr(cx, "Titles", "Títulos"),
            };
            fonts = fonts.child(
                div()
                    .flex()
                    .gap_2()
                    .when(compact, |row| row.flex_col())
                    .when(!compact, |row| row.items_center())
                    .child(div().w(appearance_column(cx)).flex_shrink_0().child(label))
                    .child(div().flex_1().min_w_0().child(select.clone()))
                    .child(self.interface_size(index, cx)),
            );
        }
        fonts.child(note(
            cx,
            "Titles include the name Noxmera and the names on the cards.",
            "Los títulos incluyen el nombre Noxmera y los nombres de las tarjetas.",
        ))
    }
    /// − 100% + beside each font.
    fn interface_size(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let mut draft = self.draft.fonts.clone();
        let size = *interface_size(&mut draft, index);
        let limits = noxmera_core::launcher_settings::InterfaceFonts::SIZES;
        let step = |id: &'static str, label: &'static str, next: u16, cx: &mut Context<Self>| {
            crate::ui::panels::step_button(
                (id, index),
                label,
                self.busy || !limits.contains(&next),
                move |this: &mut Self, _, cx| {
                    *interface_size(&mut this.draft.fonts, index) = next;
                    this.changed(cx);
                },
                cx,
            )
            .debug_selector(move || format!("{id}-{index}"))
        };
        let less = step("interface-size-less", "−", size - 10, cx);
        let more = step("interface-size-more", "+", size + 10, cx);
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .child(less)
            .child(
                div()
                    .id(("interface-size", index))
                    .role(gpui::Role::Label)
                    .aria_label(format!("{} {size}%", tr(cx, "Size", "Tamaño")))
                    .w(px(crate::ui::typography::grow(44.)))
                    .text_center()
                    .child(format!("{size}%")),
            )
            .child(more)
    }

    /// Settings → Appearance → Instance library: how the main window shows cards,
    /// in the same label + dropdown rows as Theme and Icons.
    pub(super) fn library_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let mut library = section(cx, tr(cx, "Instance library", "Biblioteca de instancias"));
        for (index, select) in self.library_selects.iter().enumerate() {
            let label = match index {
                0 => tr(cx, "Card size", "Tamaño"),
                1 => tr(cx, "View as", "Ver como"),
                2 => tr(cx, "Card text", "Texto"),
                _ => tr(cx, "Order", "Orden"),
            };
            library = library.child(
                div()
                    .flex()
                    .gap_2()
                    .when(compact, |row| row.flex_col())
                    .when(!compact, |row| row.items_center())
                    .child(div().w(appearance_column(cx)).flex_shrink_0().child(label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(move || format!("library-select-{index}"))
                            .child(select.clone()),
                    ),
            );
        }
        library.child(note(
            cx,
            "Horizontal: each group is one row that scrolls sideways. Vertical: cards wrap into rows, like Prism. Apply to use the changes.",
            "Horizontal: cada grupo es una fila que se desplaza de lado. Vertical: las tarjetas bajan a la fila siguiente, como en Prism. Aplica para usar los cambios.",
        ))
    }
    pub(super) fn set_cat_opacity(&mut self, x: gpui::Pixels, cx: &mut Context<Self>) {
        if self.busy || !self.draft.cat.enabled {
            return;
        }
        let bounds = self.cat_opacity_bounds.get();
        if bounds.size.width <= px(0.) {
            return;
        }
        let amount = ((x - bounds.left()) / bounds.size.width).clamp(0., 1.);
        self.draft.cat.opacity = (amount * 100.).round() as u8;
        self.changed(cx);
    }

    pub(super) fn cat_options(&self, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let disabled = self.busy || !self.draft.cat.enabled;
        let amount = f32::from(self.draft.cat.opacity) / 100.;
        let bounds = self.cat_opacity_bounds.clone();
        let slider = div()
            .id("cat-opacity")
            .debug_selector(|| "cat-opacity".into())
            .role(gpui::Role::Slider)
            .aria_label(format!(
                "{}: {}%",
                tr(cx, "Cat opacity", "Opacidad del gato"),
                self.draft.cat.opacity
            ))
            .relative()
            .h(px(24.))
            .w_full()
            .when(!disabled, |view| {
                view.cursor_pointer()
                    .tab_index(0)
                    .track_focus(&self.cat_opacity_focus)
                    .focus_visible(|style| style.bg(rgb(p.hover)))
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    if !this.busy && this.draft.cat.enabled {
                        this.cat_opacity_focus.focus(window, cx);
                    }
                    this.set_cat_opacity(event.position.x, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(gpui::MouseButton::Left) {
                    this.set_cat_opacity(event.position.x, cx);
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if this.busy || !this.draft.cat.enabled {
                    return;
                }
                this.draft.cat.opacity = match event.keystroke.key.as_str() {
                    "left" | "down" => this.draft.cat.opacity.saturating_sub(1),
                    "right" | "up" => this.draft.cat.opacity.saturating_add(1).min(100),
                    "home" => 0,
                    "end" => 100,
                    _ => return,
                };
                this.changed(cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .absolute()
                    .top(px(10.))
                    .h(px(4.))
                    .w_full()
                    .bg(rgb(p.border)),
            )
            .child(
                div()
                    .absolute()
                    .top(px(5.))
                    .left(gpui::relative(amount))
                    .ml(px(-14. * amount))
                    .size(px(14.))
                    .bg(rgb(if disabled { p.disabled } else { p.text })),
            )
            .child(gpui::canvas(move |area, _, _| bounds.set(area), |_, _, _, _| {}).size_full());
        section(cx, tr(cx, "Cat Pack options", "Opciones de Cat Pack"))
            .child(
                checkbox(
                    "settings-cat-enabled",
                    tr(cx, "Show background cat", "Mostrar gato de fondo"),
                    self.draft.cat.enabled,
                    self.busy,
                    |this, _, cx| {
                        this.draft.cat.enabled = !this.draft.cat.enabled;
                        this.changed(cx);
                    },
                    cx,
                )
                .debug_selector(|| "settings-cat-enabled".into()),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(tr(cx, "Cat opacity", "Opacidad del gato"))
                    .child(format!("{}%", self.draft.cat.opacity)),
            )
            .child(slider)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(tr(cx, "Transparent", "Transparente"))
                    .child(tr(cx, "Opaque", "Opaco")),
            )
            .child(tr(cx, "Cat scaling", "Escalado del gato"))
            .child(self.cat_scale_select.clone())
            .child(note(
                cx,
                "The cat appears behind your instances. Includes seasonal variants.",
                "El gato aparece detrás de tus instancias. Incluye variantes de temporada.",
            ))
    }
}
/// Accessible names of the instance library dropdowns, in `library_selects` order.
pub(super) const LIBRARY_OPTIONS: [&str; 4] = ["Card size", "View as", "Card text", "Order"];
pub(super) fn library_items(index: usize, cx: &gpui::App) -> Vec<OptionItem> {
    let items: &[(&str, &str, &str)] = match index {
        0 => &[
            ("small", "Small", "Pequeño"),
            ("medium", "Medium", "Mediano"),
            ("large", "Large", "Grande"),
        ],
        1 => &[
            ("horizontal", "Horizontal rows", "Filas horizontales"),
            ("vertical", "Vertical grid", "Cuadrícula vertical"),
        ],
        2 => &[
            (
                "details",
                "Name, version and loader",
                "Nombre, versión y loader",
            ),
            ("name", "Name only", "Solo el nombre"),
        ],
        _ => &[
            ("recent", "Recently played", "Jugadas recientemente"),
            ("name", "Name", "Nombre"),
        ],
    };
    items
        .iter()
        .map(|(key, en, es)| OptionItem::new((*key).into(), tr(cx, en, es).to_string()))
        .collect()
}
pub(super) fn library_key(
    index: usize,
    view: &noxmera_core::launcher_settings::LibraryView,
) -> &'static str {
    use noxmera_core::launcher_settings::{CardSize, LibraryLayout, LibrarySort};
    match index {
        0 => match view.card_size {
            CardSize::Small => "small",
            CardSize::Medium => "medium",
            CardSize::Large => "large",
        },
        1 => match view.layout {
            LibraryLayout::Horizontal => "horizontal",
            LibraryLayout::Vertical => "vertical",
        },
        2 if view.details => "details",
        2 => "name",
        _ => match view.sort {
            LibrarySort::Recent => "recent",
            LibrarySort::Name => "name",
        },
    }
}
pub(super) fn set_library(
    view: &mut noxmera_core::launcher_settings::LibraryView,
    index: usize,
    key: &str,
) {
    use noxmera_core::launcher_settings::{CardSize, LibraryLayout, LibrarySort};
    match index {
        0 => {
            view.card_size = match key {
                "small" => CardSize::Small,
                "large" => CardSize::Large,
                _ => CardSize::Medium,
            }
        }
        1 => {
            view.layout = if key == "vertical" {
                LibraryLayout::Vertical
            } else {
                LibraryLayout::Horizontal
            }
        }
        2 => view.details = key != "name",
        _ => {
            view.sort = if key == "name" {
                LibrarySort::Name
            } else {
                LibrarySort::Recent
            }
        }
    }
}
pub(super) fn cat_scale_key(scale: CatScale) -> &'static str {
    match scale {
        CatScale::Fit => "fit",
        CatScale::Fill => "fill",
        CatScale::Stretch => "stretch",
    }
}
pub(super) fn cat_scale_items(cx: &gpui::App) -> Vec<OptionItem> {
    [
        ("fit", "Fit", "Ajustar"),
        ("fill", "Fill", "Ampliar"),
        ("stretch", "Stretch", "Estirar"),
    ]
    .into_iter()
    .map(|(key, en, es)| OptionItem::new(key.into(), tr(cx, en, es).to_string()))
    .collect()
}
pub(super) fn language_items(cx: &gpui::App) -> Vec<OptionItem> {
    vec![
        OptionItem::new(
            "system".into(),
            tr(cx, "System language", "Idioma del sistema").to_string(),
        ),
        OptionItem::new("english".into(), "English".into()),
        OptionItem::new("spanish".into(), "Español".into()),
    ]
}
pub(super) fn logo_items(cx: &gpui::App) -> Vec<OptionItem> {
    vec![
        OptionItem::new("color".into(), "Color".into()),
        OptionItem::new(
            "monochrome".into(),
            tr(cx, "Monochrome", "Monocromático").to_string(),
        ),
    ]
}
pub(super) fn theme_items(cx: &gpui::App) -> Vec<OptionItem> {
    let mut items = vec![
        OptionItem::new("dark".into(), tr(cx, "Dark", "Oscuro").to_string()),
        OptionItem::new("light".into(), tr(cx, "Light", "Claro").to_string()),
    ];
    if let Some(theme) = cx.global::<Theme>().custom.as_ref() {
        items.push(OptionItem::new(
            theme.key(),
            format!("{} ({})", theme.name, tr(cx, "Custom", "Personalizado")),
        ));
    }
    items
}
pub(super) fn icon_items(cx: &gpui::App, selected: &IconPack) -> Vec<OptionItem> {
    let mut items = vec![
        OptionItem::new("lucide".into(), "Lucide (2.5 px)".into()),
        OptionItem::new("phosphor_bold".into(), "Phosphor Bold".into()),
    ];
    if let Some(packs) = cx.try_global::<crate::appearance_packs::CustomPacks>() {
        items.extend(
            packs
                .icons
                .keys()
                .map(|name| OptionItem::new(format!("custom:{name}"), name.clone())),
        );
    }
    if let IconPack::Custom(name) = selected {
        ensure_custom_item(&mut items, name);
    }
    items
}
pub(super) fn cat_items(cx: &gpui::App, selected: &CatPack) -> Vec<OptionItem> {
    let mut items: Vec<_> = CatPack::ALL
        .into_iter()
        .map(|pack| OptionItem::new(pack.key(), pack.label().into()))
        .collect();
    if let Some(packs) = cx.try_global::<crate::appearance_packs::CustomPacks>() {
        items.extend(
            packs
                .cats
                .keys()
                .map(|name| OptionItem::new(format!("custom:{name}"), name.clone())),
        );
    }
    if let CatPack::Custom(name) = selected {
        ensure_custom_item(&mut items, name);
    }
    items
}
pub(super) fn ensure_custom_item(items: &mut Vec<OptionItem>, name: &str) {
    let key = format!("custom:{name}");
    if !items.iter().any(|item| item.value == key) {
        items.push(OptionItem::new(key, name.into()));
    }
}

/// The draft's font of a selector: 0 text, 1 titles.
pub(super) fn interface_font(
    fonts: &mut noxmera_core::launcher_settings::InterfaceFonts,
    index: usize,
) -> &mut Option<String> {
    match index {
        0 => &mut fonts.text,
        _ => &mut fonts.titles,
    }
}
/// The draft's size (percent) of a selector: 0 text, 1 titles.
pub(super) fn interface_size(
    fonts: &mut noxmera_core::launcher_settings::InterfaceFonts,
    index: usize,
) -> &mut u16 {
    match index {
        0 => &mut fonts.text_size,
        _ => &mut fonts.titles_size,
    }
}
/// Fonts of drawings instead of letters: with one of them nobody could read the
/// way back to Settings.
fn is_symbol_font(name: &str) -> bool {
    const SYMBOLS: [&str; 9] = [
        "Wingdings",
        "Webdings",
        "Marlett",
        "Symbol",
        "Segoe Fluent Icons",
        "Segoe MDL2 Assets",
        "HoloLens MDL2 Assets",
        "Bookshelf Symbol",
        "MT Extra",
    ];
    SYMBOLS.iter().any(|symbol| name.starts_with(symbol))
}
/// The bundled font first (empty value), then the installed ones.
pub(super) fn interface_font_items(
    index: usize,
    chosen: &Option<String>,
    installed: &[String],
    cx: &gpui::App,
) -> Vec<OptionItem> {
    let bundled = match index {
        0 => crate::ui::typography::BODY,
        _ => crate::ui::typography::DISPLAY,
    };
    let default = format!("{bundled} ({})", tr(cx, "default", "predeterminada"));
    let mut items = vec![OptionItem::new(String::new(), default)];
    if let Some(name) = chosen.as_ref().filter(|name| !installed.contains(name)) {
        let label = format!("{name} ({})", tr(cx, "not installed", "no instalada"));
        items.push(OptionItem::new(name.clone(), label));
    }
    let mut names: Vec<_> = installed
        .iter()
        .filter(|name| name.len() <= 128 && *name != bundled && !is_symbol_font(name))
        .collect();
    names.sort_unstable();
    names.dedup();
    items.extend(
        names
            .into_iter()
            .map(|name| OptionItem::new(name.clone(), name.clone())),
    );
    items
}

/// One label column for the three cards of Appearance, so their controls line up.
fn appearance_column(cx: &gpui::App) -> gpui::Pixels {
    let labels = [
        tr(cx, "Theme", "Tema"),
        tr(cx, "Icons", "Iconos"),
        "Logo".into(),
        "Cat Pack".into(),
        tr(cx, "Text", "Texto"),
        tr(cx, "Titles", "Títulos"),
        tr(cx, "Card size", "Tamaño"),
        tr(cx, "View as", "Ver como"),
        tr(cx, "Card text", "Texto"),
        tr(cx, "Order", "Orden"),
    ];
    crate::ui::typography::label_column(cx, labels.iter().map(|label| label.as_ref()), 100.)
}
