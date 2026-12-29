//! The `MediaManager` is responsible for deciding whether media should be
//! downloaded automatically and for performing downloads requested by the
//! user (either manually or as a result of the auto-download settings).

use std::cell::RefCell;
use std::collections::HashSet;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::config;
use crate::model;
use crate::utils;

/// The kind of media that can be downloaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaType {
    /// A photo.
    Photo,
    /// A video or an animation (GIF).
    Video,
    /// A regular file.
    File,
}

/// The media download manager.
///
/// It holds a reference to the [`ClientStateSession`] so that it can download
/// files on demand. The auto-download decisions are based on the global
/// application settings and are evaluated on every call, so they always
/// reflect the current settings.
#[derive(Debug)]
pub(crate) struct MediaManager {
    session: glib::WeakRef<model::ClientStateSession>,
    settings: gio::Settings,
    /// Files for which a download request is currently being sent to TDLib.
    /// Actual download state is observed through the shared file models.
    requests_in_flight: RefCell<HashSet<i32>>,
}

impl MediaManager {
    /// Creates a new `MediaManager` for the given session.
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        let session_ref = glib::WeakRef::new();
        session_ref.set(Some(session));

        Self {
            session: session_ref,
            settings: gio::Settings::new(config::APP_ID),
            requests_in_flight: RefCell::new(HashSet::new()),
        }
    }

    /// Returns whether media of the given `kind` and `size` should be
    /// downloaded automatically.
    ///
    /// When the master `auto-download-media` switch is disabled, nothing is
    /// downloaded automatically. When the per-content switch is disabled, or
    /// when the file is too large for the configured limit (videos and files
    /// only), the media is not downloaded automatically either.
    pub(crate) fn should_auto_download(&self, kind: MediaType, size: u64) -> bool {
        if !self.settings.boolean("auto-download-media") {
            return false;
        }

        match kind {
            MediaType::Photo => self.settings.boolean("auto-download-photos"),
            MediaType::Video => {
                if !self.settings.boolean("auto-download-videos") {
                    return false;
                }

                let max_size = self.settings.uint("auto-download-videos-max-size");
                size <= max_size as u64
            }
            MediaType::File => {
                if !self.settings.boolean("auto-download-files") {
                    return false;
                }

                let max_size = self.settings.uint("auto-download-files-max-size");
                size <= max_size as u64
            }
        }
    }

    /// Requests the download of the file of the given `id`.
    ///
    /// Progress and completion are delivered through the shared
    /// [`model::File`], so this only sends the request and deduplicates
    /// concurrent requests for the same file.
    pub(crate) fn download_file(&self, file_id: i32) {
        let Some(session) = self.session.upgrade() else {
            return;
        };

        let file = session.try_file(file_id);
        if file.as_ref().is_some_and(|file| {
            matches!(
                file.status(),
                model::FileStatus::Downloaded | model::FileStatus::Downloading(_)
            )
        }) {
            return;
        }

        if !self.requests_in_flight.borrow_mut().insert(file_id) {
            return;
        }

        let revision = file.as_ref().map(model::File::revision);
        let weak_file = glib::WeakRef::new();
        weak_file.set(file.as_ref());
        let client_id = session.client_().id();

        utils::spawn(glib::clone!(
            #[weak]
            session,
            async move {
                let result =
                    tdlib::functions::download_file(file_id, 5, 0, 0, false, client_id).await;

                match result {
                    Ok(tdlib::enums::File::File(data)) => {
                        if let (Some(file), Some(revision)) = (weak_file.upgrade(), revision) {
                            file.apply_if_revision(revision, data);
                        }
                    }
                    Err(e) => {
                        log::warn!("Error downloading file {file_id}: {e:?}");
                    }
                }

                session
                    .media_manager()
                    .requests_in_flight
                    .borrow_mut()
                    .remove(&file_id);
            }
        ));
    }

    /// Cancels the download of the file of the given `id`.
    pub(crate) fn cancel_download_file(&self, file_id: i32) {
        if let Some(session) = self.session.upgrade() {
            session.cancel_download_file(file_id);
        }
    }
}
