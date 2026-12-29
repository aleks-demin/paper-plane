use std::cell::Cell;
use std::cell::RefCell;

use glib::clone;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::model::FileStatus;
use crate::model::MediaType;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::MediaLoader)]
    pub(crate) struct MediaLoader {
        /// The session used to download the bound file.
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        /// The shared file model this loader is bound to.
        pub(super) file: RefCell<Option<model::File>>,
        /// The size of the bound file in bytes.
        #[property(get)]
        pub(super) size: Cell<u64>,
        /// The current status of the bound file.
        #[property(get, explicit_notify)]
        pub(super) status: Cell<FileStatus>,
        /// The local path of the bound file, if it has been downloaded.
        #[property(get)]
        pub(super) path: RefCell<Option<glib::GString>>,
        /// Whether the ongoing download was started automatically according
        /// to the auto-download settings instead of a user action.
        #[property(get)]
        pub(super) is_auto: Cell<bool>,
        /// Whether the bound file should be downloaded automatically
        /// according to the auto-download settings, but the download has not
        /// been started yet.
        ///
        /// Downloads are not started by [`MediaLoader::bind`] itself, but
        /// when the widget showing the file is mapped, so that media that is
        /// only scrolled past is not downloaded. See
        /// [`MediaLoader::maybe_start_auto_download`].
        pub(super) auto_download_pending: Cell<bool>,
        pub(super) file_handler_ids: RefCell<Vec<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaLoader {
        const NAME: &'static str = "MediaLoader";
        type Type = super::MediaLoader;
    }

    impl ObjectImpl for MediaLoader {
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
    pub(crate) struct MediaLoader(ObjectSubclass<imp::MediaLoader>);
}

impl Default for MediaLoader {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// A widget-facing binding to a shared [`model::File`].
///
/// Progress, completion, cancellation, and cache eviction are all received
/// through the same file model. The loader only adds the widget-oriented
/// auto-download policy and exposes the current state as properties.
impl MediaLoader {
    /// Binds this loader to the given file, resetting all previous state.
    pub(crate) fn bind(
        &self,
        session: &model::ClientStateSession,
        media_type: MediaType,
        file: &tdlib::types::File,
    ) {
        let imp = self.imp();

        self.disconnect_file_handlers();

        let model_file = session.file(file);
        let status = model_file.status();

        imp.session.set(Some(session));
        imp.is_auto.set(false);
        imp.auto_download_pending.set(false);

        let status_handler_id = model_file.connect_status_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.sync_from_file();
            }
        ));
        let path_handler_id = model_file.connect_path_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.sync_from_file();
            }
        ));
        let size_handler_id = model_file.connect_size_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.sync_from_file();
            }
        ));
        *imp.file_handler_ids.borrow_mut() =
            vec![status_handler_id, path_handler_id, size_handler_id];
        imp.file.replace(Some(model_file));

        self.sync_from_file();

        if matches!(status, FileStatus::CanBeDownloaded) {
            let size = imp.size.get();
            if session
                .media_manager()
                .should_auto_download(media_type, size)
            {
                imp.auto_download_pending.set(true);
            }
        }
    }

    /// Clears the bound file, resetting all state.
    ///
    /// Used when a tile is recycled for another media item. Ongoing downloads
    /// are owned by the media manager and are not canceled, since another tile
    /// may still display the same file.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();

        self.disconnect_file_handlers();

        imp.session.set(None);
        imp.file.replace(None);
        imp.size.set(0);
        imp.is_auto.set(false);
        imp.auto_download_pending.set(false);
        imp.path.replace(None);
        self.notify("size");
        self.notify("path");
        self.set_status(FileStatus::CanBeDownloaded);
    }

    fn disconnect_file_handlers(&self) {
        let imp = self.imp();
        if let Some(file) = imp.file.borrow_mut().take() {
            let mut handler_ids = imp.file_handler_ids.borrow_mut();
            for handler_id in handler_ids.drain(..) {
                file.disconnect(handler_id);
            }
        }
    }

    fn sync_from_file(&self) {
        let imp = self.imp();
        let Some(file) = imp.file.borrow().clone() else {
            return;
        };

        let size = file.size();
        if imp.size.get() != size {
            imp.size.set(size);
            self.notify("size");
        }

        let path = if file.status() == FileStatus::Downloaded {
            file.path()
        } else {
            None
        };
        if *imp.path.borrow() != path {
            imp.path.replace(path);
            self.notify("path");
        }

        let status = file.status();
        if !matches!(status, FileStatus::Downloading(_)) {
            imp.is_auto.set(false);
        }
        self.set_status(status);
    }

    /// Starts the download of the bound file, if it should be downloaded
    /// automatically and the download has not been started yet.
    ///
    /// This is called when the widget showing the file is mapped, so that
    /// media that is only scrolled past is not downloaded.
    pub(crate) fn maybe_start_auto_download(&self) {
        if !self.imp().auto_download_pending.take() {
            return;
        }

        if self.imp().status.get() != FileStatus::CanBeDownloaded {
            return;
        }

        self.start_download(true);
    }

    /// Starts downloading the bound file as a result of a user action.
    ///
    /// The progress is reported through the `status` property until the file
    /// is fully downloaded or the download is canceled with
    /// [`Self::cancel_download`].
    pub(crate) fn request_download(&self) {
        if self.imp().status.get() != FileStatus::CanBeDownloaded {
            return;
        }
        self.start_download(false);
    }

    /// Cancels the download of the bound file.
    pub(crate) fn cancel_download(&self) {
        let imp = self.imp();
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let Some(file) = imp.file.borrow().clone() else {
            return;
        };

        session.media_manager().cancel_download_file(file.id());
    }

    /// Returns the session this loader is bound to, if it is still alive.
    pub(crate) fn session(&self) -> Option<model::ClientStateSession> {
        self.imp().session.upgrade()
    }

    /// Returns the latest snapshot of the bound file reported by TDLib.
    pub(crate) fn file(&self) -> Option<tdlib::types::File> {
        self.imp()
            .file
            .borrow()
            .as_ref()
            .and_then(|file| file.data())
    }

    fn start_download(&self, auto: bool) {
        let imp = self.imp();
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let Some(file) = imp.file.borrow().clone() else {
            return;
        };

        imp.is_auto.set(auto);
        session.media_manager().download_file(file.id());
    }

    fn set_status(&self, status: FileStatus) {
        let imp = self.imp();

        if imp.status.get() == status {
            return;
        }
        imp.status.set(status);
        self.notify("status");
    }
}
