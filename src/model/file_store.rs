use std::cell::RefCell;
use std::collections::HashMap;

use gtk::glib;

use crate::model;

/// The registry of live [`model::File`] instances of a session.
///
/// The registry holds weak references: a file object is kept alive by the
/// widgets and other consumers interested in it. Updates that arrive while
/// nobody holds a file object are intentionally not retained; the next
/// consumer reconciles the file with TDLib.
#[derive(Debug, Default)]
pub(crate) struct FileStore {
    files: RefCell<HashMap<i32, glib::WeakRef<model::File>>>,
}

impl FileStore {
    /// Returns the shared file model of the given snapshot, creating it if
    /// necessary. The second value is `true` when the model was created.
    pub(crate) fn get_or_create(&self, seed: &tdlib::types::File) -> (model::File, bool) {
        if let Some(file) = self.get(seed.id) {
            return (file, false);
        }

        let file = model::File::new(seed.id);
        file.apply_seed(seed.clone());

        let mut files = self.files.borrow_mut();
        if files.len() > 1024 {
            files.retain(|_, weak| weak.upgrade().is_some());
        }
        let weak = glib::WeakRef::new();
        weak.set(Some(&file));
        files.insert(seed.id, weak);

        (file, true)
    }

    /// Returns the shared model of the specified file, if it is currently
    /// held by someone.
    pub(crate) fn get(&self, file_id: i32) -> Option<model::File> {
        self.files
            .borrow()
            .get(&file_id)
            .and_then(|file| file.upgrade())
    }

    /// Applies a TDLib update to the live model of the file, if there is one.
    pub(crate) fn update(&self, file: tdlib::types::File) {
        let file_id = file.id;
        if let Some(model) = self.get(file_id) {
            model.apply(file);
        }
    }
}
