//! Shared editor search state and shortcuts. TextInput's inner context owns text editing.
use crate::ui::input::TextInput;
use gpui::{App, AppContext, Entity, KeyBinding, actions};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

actions!(
    editor_list,
    [
        SelectAll,
        DeleteSelection,
        FocusSearch,
        CopySelection,
        PasteFiles,
        RenameSelection
    ]
);
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-a", SelectAll, Some("EditorList")),
        KeyBinding::new("delete", DeleteSelection, Some("EditorList")),
        KeyBinding::new("secondary-f", FocusSearch, Some("EditorList")),
        // Same as the right-click menu (`ui::list_menu`); text fields keep their own.
        KeyBinding::new("secondary-c", CopySelection, Some("EditorList")),
        KeyBinding::new("secondary-v", PasteFiles, Some("EditorList")),
        KeyBinding::new("f2", RenameSelection, Some("EditorList")),
    ]);
}
pub struct Search {
    pub input: Entity<TextInput>,
    pub query: String,
    pub names: Arc<Vec<String>>,
    pub pending: bool,
    pub cancel: Arc<AtomicBool>,
}
impl Search {
    pub fn new(cx: &mut App) -> Self {
        let input =
            cx.new(|cx| TextInput::new(crate::i18n::text(cx, "Search…"), 256, cx).compact());
        Self {
            input,
            query: String::new(),
            names: Arc::new(vec![]),
            pending: false,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn changed(&mut self, cx: &App) -> bool {
        let query = self.input.read(cx).value();
        if query == self.query {
            return false;
        }
        self.query = query;
        self.pending = true;
        self.cancel.store(true, Ordering::Relaxed);
        true
    }
    pub fn begin(&mut self) -> Arc<AtomicBool> {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.pending = false;
        self.cancel.clone()
    }
}
impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
