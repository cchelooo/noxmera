//! Dragging files out of Noxmera (to the Explorer, Discord or a browser). Inside
//! the window it is an ordinary GPUI drag with a small label; when it leaves the
//! window, the Windows platform crate hands it to the system as a copy
//! (`vendor/gpui_platform_windows`, upstream #316).
use gpui::{
    App, AppContext as _, Context, ExternalDragPayload, FileDragPaths, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, rgb,
};
use std::{path::PathBuf, rc::Rc};

/// Reads the dragged paths when the drag leaves the window.
type Paths = Rc<dyn Fn(&App) -> Vec<PathBuf>>;

/// The files a drag carries. The paths are read when the drag leaves the window,
/// so they follow the selection at that moment.
#[derive(Clone)]
pub struct DraggedFiles {
    label: SharedString,
    paths: Paths,
}
impl Render for DraggedFiles {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::palette(cx);
        div()
            .px_3()
            .py_2()
            .border_1()
            .border_color(rgb(p.action))
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .text_size(crate::ui::typography::sm())
            .child(self.label.clone())
    }
}

/// The label for `count` files, or the one file's name.
pub fn label(name: &str, count: usize, cx: &App) -> SharedString {
    if count > 1 {
        crate::i18n::localized_format!(cx, "{} files", "{} archivos", count).into()
    } else {
        name.to_owned().into()
    }
}

/// `element` starts a drag of the files `paths` gives; out of the window they are
/// copied wherever they are dropped.
pub fn draggable<E: StatefulInteractiveElement>(
    element: E,
    label: SharedString,
    paths: impl Fn(&App) -> Vec<PathBuf> + 'static,
) -> E {
    element
        .on_drag(
            DraggedFiles {
                label,
                paths: Rc::new(paths),
            },
            |drag, _, _, cx| cx.new(|_| drag.clone()),
        )
        .external_drag_payload(|drag: &DraggedFiles, _, cx| payload((drag.paths)(cx)))
}

/// Absolute paths that still exist; nothing to offer otherwise.
fn payload(paths: Vec<PathBuf>) -> Option<ExternalDragPayload> {
    let entries: Vec<_> = paths
        .into_iter()
        .filter(|path| path.is_absolute())
        .filter_map(|path| {
            let metadata = std::fs::metadata(&path).ok()?;
            Some((path, metadata.is_dir()))
        })
        .collect();
    (!entries.is_empty()).then(|| ExternalDragPayload::Files(FileDragPaths::new(entries)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_existing_absolute_paths_are_offered() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("mod.jar");
        std::fs::write(&file, b"jar").unwrap();
        let Some(ExternalDragPayload::Files(paths)) = payload(vec![
            file.clone(),
            folder.path().to_owned(),
            folder.path().join("gone.jar"),
            PathBuf::from("relative.jar"),
        ]) else {
            panic!("expected files");
        };
        assert_eq!(
            paths.entries(),
            [(file, false), (folder.path().to_owned(), true)]
        );
        assert!(payload(vec![PathBuf::from("relative.jar")]).is_none());
    }
}
