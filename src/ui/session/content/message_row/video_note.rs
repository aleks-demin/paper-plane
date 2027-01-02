use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::FileStatus;
use super::MediaDownloadButton;
use super::MediaLoader;
use super::MediaThumbnail;
use crate::model;
use crate::model::MediaType;
use crate::ui;
use crate::ui::session::playback_manager;
use crate::ui::session::playback_manager::PlaybackOptions;
use crate::ui::CircularProgressBar;
use crate::ui::MessageBodyExt;

/// The side length of the circular video note.
const NOTE_SIZE: i32 = 384;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageVideoNote {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) loader_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) loader: MediaLoader,
        /// The shared playback engine, while this note owns its current
        /// playback.
        pub(super) playback: RefCell<Option<playback_manager::PlaybackManager>>,
        /// The token identifying this note's playback in the shared engine.
        pub(super) playback_token: Cell<Option<playback_manager::PlaybackToken>>,
        /// Whether the playback should start once the download of the video
        /// note finishes.
        pub(super) play_when_downloaded: Cell<bool>,
        /// The ID of the video file currently bound to the body.
        pub(super) file_id: Cell<i32>,
        /// Set when the stream fails while `play_file` is still returning its
        /// token.
        pub(super) playback_failed: Cell<bool>,
        pub(super) overlay: OnceCell<gtk::Overlay>,
        pub(super) thumbnail: OnceCell<MediaThumbnail>,
        pub(super) picture: OnceCell<gtk::Picture>,
        pub(super) progress: OnceCell<CircularProgressBar>,
        pub(super) play_image: OnceCell<gtk::Image>,
        pub(super) mute_button: OnceCell<gtk::Button>,
        pub(super) mute_image: OnceCell<gtk::Image>,
        pub(super) download_button: OnceCell<MediaDownloadButton>,
        pub(super) duration_label: OnceCell<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVideoNote {
        const NAME: &'static str = "PaplMessageVideoNote";
        type Type = super::MessageVideoNote;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("messagevideonote");
        }
    }

    impl ObjectImpl for MessageVideoNote {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "message" => self.obj().set_message(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            let overlay = gtk::Overlay::new();
            overlay.set_cursor_from_name(Some("pointer"));

            let picture = gtk::Picture::new();
            picture.set_content_fit(gtk::ContentFit::Cover);
            picture.set_can_shrink(true);
            picture.set_hexpand(true);
            picture.set_vexpand(true);
            picture.set_can_target(false);
            overlay.set_child(Some(&picture));

            let thumbnail = MediaThumbnail::default();
            thumbnail.set_hexpand(true);
            thumbnail.set_vexpand(true);
            thumbnail.set_can_target(false);
            overlay.add_overlay(&thumbnail);

            let progress = CircularProgressBar::default();
            progress.set_size_request(NOTE_SIZE, NOTE_SIZE);
            progress.set_border_thickness(4);
            progress.set_halign(gtk::Align::Center);
            progress.set_valign(gtk::Align::Center);
            progress.set_can_target(false);
            progress.set_visible(false);
            progress.add_css_class("video-note-progress");
            overlay.add_overlay(&progress);

            let play_image = gtk::Image::new();
            play_image.set_icon_name(Some("media-playback-start-symbolic"));
            play_image.set_pixel_size(48);
            play_image.set_halign(gtk::Align::Center);
            play_image.set_valign(gtk::Align::Center);
            play_image.set_can_target(false);
            play_image.add_css_class("video-note-play");
            overlay.add_overlay(&play_image);

            let download_button = MediaDownloadButton::default();
            download_button.set_halign(gtk::Align::Center);
            download_button.set_valign(gtk::Align::Center);
            download_button.set_can_target(false);
            download_button.set_visible(false);
            overlay.add_overlay(&download_button);

            let mute_button = gtk::Button::new();
            mute_button.add_css_class("flat");
            mute_button.add_css_class("video-note-mute");
            mute_button.set_halign(gtk::Align::End);
            mute_button.set_valign(gtk::Align::End);
            mute_button.set_margin_end(10);
            mute_button.set_margin_bottom(10);
            mute_button.set_visible(false);
            let mute_image = gtk::Image::new();
            mute_image.set_pixel_size(16);
            mute_button.set_child(Some(&mute_image));
            overlay.add_overlay(&mute_button);

            let duration_label = gtk::Label::new(None);
            duration_label.add_css_class("osd-indicator");
            duration_label.set_halign(gtk::Align::Start);
            duration_label.set_valign(gtk::Align::Start);
            duration_label.set_margin_start(8);
            duration_label.set_margin_top(8);
            duration_label.set_can_target(false);
            overlay.add_overlay(&duration_label);

            let click = gtk::GestureClick::new();
            click.set_button(1);
            click.connect_released(clone!(
                #[weak]
                obj,
                move |_, _, _, _| {
                    obj.handle_click();
                }
            ));
            overlay.add_controller(click);

            self.overlay.set(overlay).unwrap();
            self.thumbnail.set(thumbnail).unwrap();
            self.picture.set(picture).unwrap();
            self.progress.set(progress).unwrap();
            self.play_image.set(play_image).unwrap();
            self.mute_button.set(mute_button.clone()).unwrap();
            self.mute_image.set(mute_image).unwrap();
            self.download_button.set(download_button).unwrap();
            self.duration_label.set(duration_label).unwrap();
            self.overlay.get().unwrap().set_parent(&*obj);

            let handler_id = self.loader.connect_status_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.update_status_ui();
                }
            ));
            *self.loader_handler_id.borrow_mut() = Some(handler_id);

            mute_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.toggle_muted();
                }
            ));
        }

        fn dispose(&self) {
            let obj = self.obj();

            obj.stop_playback();

            if let Some(handler_id) = self.loader_handler_id.borrow_mut().take() {
                self.loader.disconnect(handler_id);
            }

            if let Some(overlay) = self.overlay.get() {
                overlay.unparent();
            }
        }
    }

    impl WidgetImpl for MessageVideoNote {
        // Keep this widget free of a layout manager: GTK ignores `measure()`
        // when one is installed, which lets the video picture's natural size
        // leak into the bubble when playback starts.
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (NOTE_SIZE, NOTE_SIZE, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(overlay) = self.overlay.get() else {
                return;
            };

            let side = width.min(height);
            if side <= 0 {
                return;
            }

            // GTK requires a child to be measured before it is allocated. The
            // result is deliberately ignored: the note's size is fixed by
            // `measure()` and must not follow the media's natural size.
            let _ = overlay.measure(gtk::Orientation::Horizontal, -1);
            let _ = overlay.measure(gtk::Orientation::Vertical, side);

            let x = (width - side) / 2;
            let y = (height - side) / 2;
            let transform = (x != 0 || y != 0).then(|| {
                gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32))
            });
            overlay.allocate(side, side, baseline, transform);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(overlay) = self.overlay.get() else {
                return;
            };

            // Media surfaces rendered by `GtkPicture` do not reliably follow
            // CSS border radii, so clip the whole note with a GskRoundedRect.
            let width = self.obj().width() as f32;
            let height = self.obj().height() as f32;
            let side = width.min(height);
            if side <= 0.0 {
                return;
            }

            let x = (width - side) / 2.0;
            let y = (height - side) / 2.0;
            let rect = graphene::Rect::new(x, y, side, side);
            let clip = gsk::RoundedRect::from_rect(rect, side / 2.0);
            snapshot.push_rounded_clip(&clip);
            self.obj().snapshot_child(overlay, snapshot);
            snapshot.pop();
        }

        fn map(&self) {
            self.parent_map();

            let obj = self.obj();
            obj.imp().loader.maybe_start_auto_download();
            if let Some(thumbnail) = obj.imp().thumbnail.get() {
                thumbnail.maybe_download_thumbnail();
                thumbnail.try_show_thumbnail();
            }
        }

        fn unmap(&self) {
            self.obj().stop_playback();
            self.parent_unmap();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageVideoNote(ObjectSubclass<imp::MessageVideoNote>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBodyExt for MessageVideoNote {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        if let Some(old_message) = old_message {
            if let Some(handler_id) = imp.handler_id.take() {
                old_message.disconnect(handler_id);
            }
        }

        self.stop_playback();
        imp.file_id.set(0);
        imp.play_when_downloaded.set(false);
        imp.playback_failed.set(false);
        if let Some(thumbnail) = imp.thumbnail.get() {
            thumbnail.clear();
        }
        imp.picture
            .get()
            .unwrap()
            .set_paintable(None::<&gdk::Paintable>);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_row(message);
            }
        ));
        imp.handler_id.replace(Some(handler_id));

        imp.message.set(Some(message));
        self.update_row(message);

        self.notify("message");
    }

    fn clear(&self) {
        let imp = self.imp();

        if let Some(old_message) = imp.message.upgrade() {
            if let Some(handler_id) = imp.handler_id.take() {
                old_message.disconnect(handler_id);
            }
        }

        self.stop_playback();
        imp.play_when_downloaded.set(false);
        imp.playback_failed.set(false);
        imp.file_id.set(0);
        imp.loader.unbind();

        if let Some(thumbnail) = imp.thumbnail.get() {
            thumbnail.clear();
            thumbnail.set_visible(true);
        }
        if let Some(picture) = imp.picture.get() {
            picture.set_paintable(None::<&gdk::Paintable>);
        }
        if let Some(download_button) = imp.download_button.get() {
            download_button.set_visible(false);
        }
        if let Some(play_image) = imp.play_image.get() {
            play_image.set_visible(false);
        }
        if let Some(mute_button) = imp.mute_button.get() {
            mute_button.set_visible(false);
        }

        imp.message.set(None);
    }
}

impl MessageVideoNote {
    /// The shared playback engine of the session, if it is still alive.
    fn playback_manager(&self) -> Option<playback_manager::PlaybackManager> {
        self.ancestor(ui::Session::static_type())
            .and_downcast::<ui::Session>()
            .map(|session| session.playback_manager().clone())
    }

    /// The path of the video note, if it has been downloaded.
    fn media_path(&self) -> Option<glib::GString> {
        let imp = self.imp();
        if imp.loader.status() != FileStatus::Downloaded {
            return None;
        }
        imp.loader.path()
    }

    fn update_row(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageVideoNote(data) = message.content().0 else {
            return;
        };
        let imp = self.imp();
        let note = data.video_note;

        if imp.file_id.get() != 0 && imp.file_id.get() != note.video.id {
            self.stop_playback();
        }
        imp.file_id.set(note.video.id);

        if let Some(duration_label) = imp.duration_label.get() {
            duration_label.set_label(&format_duration(note.duration));
        }

        let session = message.chat_().session_();
        if let Some(thumbnail) = imp.thumbnail.get() {
            thumbnail.set_preview(note.minithumbnail.as_ref());
            thumbnail.set_thumbnail(&session, note.thumbnail.as_ref());
        }

        imp.loader.bind(&session, MediaType::Video, &note.video);
        imp.loader.maybe_start_auto_download();

        if let Some(thumbnail) = imp.thumbnail.get() {
            thumbnail.maybe_download_thumbnail();
            thumbnail.try_show_thumbnail();
        }

        self.update_status_ui();
    }

    fn is_playback_owner(&self) -> bool {
        let imp = self.imp();
        imp.playback
            .borrow()
            .as_ref()
            .zip(imp.playback_token.get())
            .is_some_and(|(manager, token)| manager.is_owner(token))
    }

    /// Updates the download and playback controls according to the loader
    /// state.
    fn update_status_ui(&self) {
        let imp = self.imp();
        let status = imp.loader.status();

        if status != FileStatus::Downloaded && self.is_playback_owner() {
            self.stop_playback();
        }

        if let Some(download_button) = imp.download_button.get() {
            let download_visible = matches!(
                status,
                FileStatus::CanBeDownloaded | FileStatus::Downloading(_)
            );
            download_button.set_visible(download_visible);
            if download_visible {
                download_button.set_status(status);
            }
        }

        if status == FileStatus::Downloaded && imp.play_when_downloaded.take() {
            self.start_playback();
        }

        self.refresh_controls();
    }

    /// Updates the play/pause and mute indicators from the current playback
    /// state.
    fn refresh_controls(&self) {
        let imp = self.imp();
        let active = self.is_playback_owner();
        let playing = active
            && imp
                .playback
                .borrow()
                .as_ref()
                .is_some_and(|manager| manager.is_playing());

        if let Some(progress) = imp.progress.get() {
            progress.set_visible(active);
        }

        if let Some(play_image) = imp.play_image.get() {
            let show_play = if active {
                !playing
            } else {
                imp.loader.status() == FileStatus::Downloaded
            };
            play_image.set_visible(show_play);
        }

        if let Some(mute_button) = imp.mute_button.get() {
            mute_button.set_visible(active);
        }
        if active {
            if let Some(manager) = imp.playback.borrow().as_ref() {
                self.update_mute_icon(manager.is_muted());
            }
        }
    }

    fn update_mute_icon(&self, muted: bool) {
        let imp = self.imp();
        let icon_name = if muted {
            "audio-volume-muted-symbolic"
        } else {
            "audio-volume-high-symbolic"
        };
        let tooltip = if muted {
            gettext("Unmute")
        } else {
            gettext("Mute")
        };

        if let Some(mute_image) = imp.mute_image.get() {
            mute_image.set_icon_name(Some(icon_name));
        }
        if let Some(mute_button) = imp.mute_button.get() {
            mute_button.set_tooltip_text(Some(&tooltip));
        }
    }

    fn handle_click(&self) {
        let imp = self.imp();

        match imp.loader.status() {
            // Clicking again cancels the download.
            FileStatus::Downloading(_) => {
                imp.play_when_downloaded.set(false);
                imp.loader.cancel_download();
            }
            // Download the video note and start playing it as soon as it is
            // ready.
            FileStatus::CanBeDownloaded => {
                imp.play_when_downloaded.set(true);
                imp.loader.request_download();
            }
            // Uploads are driven by the sender side.
            FileStatus::Uploading(_) => {}
            FileStatus::Downloaded => {
                if self.is_playback_owner() {
                    let imp = self.imp();
                    let playback = imp.playback.borrow().clone();
                    if let (Some(manager), Some(token)) = (playback, imp.playback_token.get()) {
                        manager.toggle_pause_owned(token);
                    }
                    self.refresh_controls();
                } else {
                    self.start_playback();
                }
            }
        }
    }

    fn toggle_muted(&self) {
        let imp = self.imp();
        let playback = imp.playback.borrow().clone();
        if let (Some(manager), Some(token)) = (playback, imp.playback_token.get()) {
            if let Some(muted) = manager.toggle_muted_owned(token) {
                self.update_mute_icon(muted);
            }
        }
    }

    /// Starts playback of the downloaded video note on the shared media
    /// stream, with sound and without looping so that reaching the end resets
    /// it.
    fn start_playback(&self) {
        let Some(manager) = self.playback_manager() else {
            return;
        };
        let Some(path) = self.media_path() else {
            return;
        };

        let imp = self.imp();
        imp.play_when_downloaded.set(false);
        imp.playback_failed.set(false);
        *imp.playback.borrow_mut() = Some(manager.clone());
        imp.playback_token.set(None);

        let token = manager.play_file_with_options(
            &path,
            Some(PlaybackOptions {
                muted: false,
                looping: false,
            }),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.reset_playback_ui();
                }
            ),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |media: &gtk::MediaFile| {
                    let imp = obj.imp();
                    if let Some(picture) = imp.picture.get() {
                        picture.set_paintable(Some(media));
                    }
                    if let Some(thumbnail) = imp.thumbnail.get() {
                        thumbnail.set_visible(false);
                    }
                    media.play();
                    obj.refresh_controls();
                }
            ),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.handle_playback_error();
                }
            ),
        );
        imp.playback_token.set(Some(token));

        if imp.playback_failed.take() {
            manager.stop_owned(token);
            return;
        }

        manager.connect_playing(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.refresh_controls();
            }
        ));
        manager.connect_ended(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                obj.finish_playback();
            }
        ));
        manager.connect_progress(clone!(
            #[weak(rename_to = obj)]
            self,
            move |fraction| {
                if let Some(progress) = obj.imp().progress.get() {
                    progress.set_percentage(fraction);
                }
            }
        ));

        self.refresh_controls();
    }

    /// Resets the video note once playback reaches the end of the video.
    fn finish_playback(&self) {
        let imp = self.imp();
        let playback = imp.playback.borrow().clone();
        if let (Some(manager), Some(token)) = (playback, imp.playback_token.get()) {
            if manager.is_owner(token) {
                manager.stop_owned(token);
                return;
            }
        }
        self.reset_playback_ui();
    }

    fn handle_playback_error(&self) {
        let imp = self.imp();
        let playback = imp.playback.borrow().clone();
        if let (Some(manager), Some(token)) = (playback, imp.playback_token.get()) {
            if manager.is_owner(token) {
                manager.stop_owned(token);
                return;
            }
            self.reset_playback_ui();
        } else {
            imp.playback_failed.set(true);
            self.reset_playback_ui();
        }
    }

    /// Stops the playback and releases the shared stream, if this note still
    /// owns it.
    fn stop_playback(&self) {
        let imp = self.imp();
        let playback = imp.playback.borrow().clone();
        if let (Some(manager), Some(token)) = (playback, imp.playback_token.get()) {
            manager.stop_owned(token);
        }
        self.reset_playback_ui();
    }

    /// Restores the thumbnail and the idle controls. Called when the
    /// playback is taken over, stopped, or fails.
    fn reset_playback_ui(&self) {
        let imp = self.imp();
        imp.playback_token.set(None);
        imp.playback.replace(None);

        if let Some(picture) = imp.picture.get() {
            picture.set_paintable(None::<&gdk::Paintable>);
        }
        if let Some(thumbnail) = imp.thumbnail.get() {
            thumbnail.set_visible(true);
            thumbnail.try_show_thumbnail();
        }
        if let Some(mute_button) = imp.mute_button.get() {
            mute_button.set_visible(false);
        }
        if let Some(progress) = imp.progress.get() {
            progress.set_percentage(0.0);
        }

        self.refresh_controls();
    }
}

fn format_duration(seconds: i32) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;

    format!("{minutes:02}:{seconds:02}")
}
