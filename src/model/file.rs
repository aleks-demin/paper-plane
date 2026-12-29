use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use FileStatus::*;

/// The state of a file as far as downloading and uploading are concerned.
#[derive(Debug, Clone, Copy, Default, PartialEq, glib::Boxed)]
#[boxed_type(name = "FileStatus")]
pub(crate) enum FileStatus {
    Downloading(f64),
    Uploading(f64),
    #[default]
    CanBeDownloaded,
    Downloaded,
}

impl FileStatus {
    fn from_tdlib_file(file: &tdlib::types::File) -> Self {
        let local = &file.local;
        let remote = &file.remote;

        let size = file.size.max(file.expected_size) as f64;

        if local.is_downloading_active {
            let progress = if size == 0.0 {
                0.0
            } else {
                local.downloaded_size as f64 / size
            };
            Downloading(progress)
        } else if remote.is_uploading_active {
            let progress = if size == 0.0 {
                0.0
            } else {
                remote.uploaded_size as f64 / size
            };
            Uploading(progress)
        } else if local.is_downloading_completed {
            Downloaded
        } else {
            // TDLib can report files that can neither be downloaded nor are
            // uploaded, for example an expired remote file. Keep them in the
            // least surprising state instead of panicking while handling an
            // update. A download request will simply fail.
            CanBeDownloaded
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::File)]
    pub(crate) struct File {
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<i32>,
        /// The size of the file in bytes.
        #[property(get, explicit_notify)]
        pub(super) size: Cell<u64>,
        /// The current transfer state of the file.
        #[property(get, explicit_notify)]
        pub(super) status: Cell<FileStatus>,
        /// The local path of the file, set only while the file is downloaded
        /// and present on disk.
        #[property(get, explicit_notify)]
        pub(super) path: RefCell<Option<glib::GString>>,
        /// Whether the state is known to be current. A model created from a
        /// message-content snapshot starts unsynchronized until TDLib answers
        /// or sends an update.
        #[property(get, explicit_notify)]
        pub(super) synced: Cell<bool>,
        pub(super) data: RefCell<Option<tdlib::types::File>>,
        /// Incremented whenever a new snapshot is applied. Used to discard
        /// asynchronous results that have been superseded by an update.
        pub(super) revision: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for File {
        const NAME: &'static str = "File";
        type Type = super::File;
    }

    impl ObjectImpl for File {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }
}

glib::wrapper! {
    pub(crate) struct File(ObjectSubclass<imp::File>);
}

impl File {
    pub(crate) fn new(id: i32) -> Self {
        glib::Object::builder().property("id", id).build()
    }

    /// Seeds a newly created model from a possibly stale snapshot.
    ///
    /// The properties are populated immediately so that widgets can render,
    /// but [`Self::is_synced`] stays false until TDLib confirms the state.
    pub(crate) fn apply_seed(&self, file: tdlib::types::File) {
        self.apply_inner(file, false);
    }

    /// Applies a snapshot of this file received from TDLib.
    pub(crate) fn apply(&self, file: tdlib::types::File) {
        self.apply_inner(file, true);
    }

    fn apply_inner(&self, file: tdlib::types::File, synced: bool) {
        if file.id != self.id() {
            log::warn!(
                "Ignoring snapshot of file {} applied to file {}",
                file.id,
                self.id()
            );
            return;
        }

        let imp = self.imp();
        let status = FileStatus::from_tdlib_file(&file);
        let size = file.size.max(file.expected_size) as u64;
        let path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
            Some(file.local.path.clone().into())
        } else {
            None
        };

        *imp.data.borrow_mut() = Some(file);
        imp.revision.set(imp.revision.get() + 1);

        let size_changed = imp.size.get() != size;
        let path_changed = imp.path.borrow().as_ref() != path.as_ref();
        let status_changed = imp.status.get() != status;
        let synced_changed = imp.synced.get() != synced;

        // Update all properties before notifying, so that listeners observe a
        // consistent snapshot when they react to any of them.
        imp.size.set(size);
        *imp.path.borrow_mut() = path;
        imp.status.set(status);
        imp.synced.set(synced);

        if size_changed {
            self.notify_size();
        }
        if path_changed {
            self.notify_path();
        }
        if status_changed {
            self.notify_status();
        }
        if synced_changed {
            self.notify_synced();
        }
    }

    /// Whether the current state has been confirmed by TDLib.
    pub(crate) fn is_synced(&self) -> bool {
        self.imp().synced.get()
    }

    /// Applies the snapshot only if no newer snapshot has been applied since
    /// `revision` was observed.
    pub(crate) fn apply_if_revision(&self, revision: u64, file: tdlib::types::File) -> bool {
        if self.revision() != revision {
            return false;
        }
        self.apply(file);
        true
    }

    /// The current revision of the file state.
    pub(crate) fn revision(&self) -> u64 {
        self.imp().revision.get()
    }

    /// The latest snapshot of this file reported by TDLib.
    pub(crate) fn data(&self) -> Option<tdlib::types::File> {
        self.imp().data.borrow().clone()
    }
}
