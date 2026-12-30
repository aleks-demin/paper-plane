use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::LazyLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use super::super::playback_manager;
use super::media_viewer::MediaViewer;
use super::media_viewer::ViewerItem;
use super::message_row::FileStatus;
use super::message_row::MediaLoader;
use super::save;
use super::save::SaveDestination;
use crate::model;
use crate::model::MediaType;
use crate::ui::BlurredPicture;
use crate::ui::ZoomablePicture;
use crate::utils;

/// The duration of the crossfade animation, in ms.
const CROSSFADE_DURATION: u32 = 180;

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/media_viewer_page.ui")]
    pub(crate) struct MediaViewerPage {
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) media_stack: TemplateChild<gtk::Stack>,
        /// The low-resolution preview shown until the media is displayed.
        #[template_child]
        pub(super) placeholder: TemplateChild<BlurredPicture>,
        /// The zoomable picture rendering the decoded photo.
        #[template_child]
        pub(super) zoomable: TemplateChild<ZoomablePicture>,
        /// Offload wrapper around the video picture.
        #[template_child]
        pub(super) offload: TemplateChild<gtk::GraphicsOffload>,
        /// The picture rendering the shared media stream as a paintable.
        #[template_child]
        pub(super) video_picture: TemplateChild<gtk::Picture>,
        /// The API to keep track of the animation that fades the decoded
        /// photo in over the placeholder.
        pub(super) photo_fade_animation: OnceCell<adw::TimedAnimation>,
        /// The API to keep track of the animation that fades the placeholder
        /// out to reveal a playing video.
        pub(super) placeholder_fade_animation: OnceCell<adw::TimedAnimation>,
        pub(super) click: gtk::GestureClick,
        pub(super) loader: MediaLoader,
        /// Loader for the high-resolution preview thumbnail of videos.
        pub(super) thumbnail_loader: MediaLoader,
        /// The item shown by this page.
        pub(super) item: RefCell<Option<ViewerItem>>,
        /// The shared playback engine used to play the video of this page.
        pub(super) playback: RefCell<Option<playback_manager::PlaybackManager>>,
        /// The low-resolution preview shown until the media is displayed.
        pub(super) placeholder_texture: RefCell<Option<gdk::Texture>>,
        /// The decoded high-resolution preview of a video, if available.
        pub(super) preview_texture: RefCell<Option<gdk::Texture>>,
        /// Whether decoding the high-resolution video preview was started.
        pub(super) preview_decoded: Cell<bool>,
        /// Whether this page is the one displayed by the viewer.
        pub(super) displayed: Cell<bool>,
        /// Whether the photo of this page has been decoded already.
        pub(super) photo_decoded: Cell<bool>,
        /// Whether the picture shows the media stream of the playback
        /// engine, in which case it must be restored to the preview when
        /// the playback is taken over or stopped.
        pub(super) is_stream_bound: Cell<bool>,
        /// Incremented every time new media is set, used to discard the
        /// results of asynchronous operations that became out-of-date.
        pub(super) generation: Cell<u64>,
        pub(super) loader_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) thumbnail_loader_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        /// A save requested while the media is still being downloaded.
        pub(super) pending_save: RefCell<Option<SaveDestination>>,
        /// Whether a save copy is currently being performed.
        pub(super) is_saving: Cell<bool>,
        /// A pending single-click chrome toggle, waiting for a possible
        /// double-click.
        pub(super) click_timeout: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaViewerPage {
        const NAME: &'static str = "PaplMediaViewerPage";
        type Type = super::MediaViewerPage;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MediaViewerPage {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: LazyLock<Vec<glib::subclass::Signal>> = LazyLock::new(|| {
                vec![
                    glib::subclass::Signal::builder("zoom-changed")
                        .param_types([f64::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("status-changed")
                        .param_types([f64::static_type()])
                        .build(),
                ]
            });
            SIGNALS.as_ref()
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.zoomable.connect_zoom_changed(clone!(
                #[weak]
                obj,
                move |_, percent| {
                    obj.emit_by_name::<()>("zoom-changed", &[&percent]);
                }
            ));

            self.click.set_button(1);
            self.overlay.add_controller(self.click.clone());

            let handler_id = self.loader.connect_status_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.update_status();
                }
            ));
            *self.loader_handler_id.borrow_mut() = Some(handler_id);

            let handler_id = self.thumbnail_loader.connect_status_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.update_video_preview();
                }
            ));
            *self.thumbnail_loader_handler_id.borrow_mut() = Some(handler_id);

            self.click.connect_released(clone!(
                #[weak]
                obj,
                move |_, n_press, _, _| {
                    obj.handle_page_click(n_press);
                }
            ));

            let photo_target = adw::CallbackAnimationTarget::new(clone!(
                #[weak]
                obj,
                move |value| {
                    obj.imp().zoomable.set_opacity(value);
                }
            ));
            let photo_animation =
                adw::TimedAnimation::new(&*obj, 0.0, 1.0, CROSSFADE_DURATION, photo_target);
            photo_animation.set_easing(adw::Easing::EaseOutCubic);
            photo_animation.set_follow_enable_animations_setting(true);
            photo_animation.connect_done(clone!(
                #[weak]
                obj,
                move |_| {
                    let imp = obj.imp();
                    imp.zoomable.set_opacity(1.0);
                    imp.placeholder.set_visible(false);
                    imp.placeholder.set_paintable(None::<&gdk::Paintable>);
                    imp.placeholder.set_opacity(1.0);
                }
            ));
            self.photo_fade_animation
                .set(photo_animation)
                .expect("animation is uninitialized");

            let placeholder_target = adw::CallbackAnimationTarget::new(clone!(
                #[weak]
                obj,
                move |value| {
                    obj.imp().placeholder.set_opacity(value);
                }
            ));
            let placeholder_animation =
                adw::TimedAnimation::new(&*obj, 1.0, 0.0, CROSSFADE_DURATION, placeholder_target);
            placeholder_animation.set_easing(adw::Easing::EaseOutCubic);
            placeholder_animation.set_follow_enable_animations_setting(true);
            placeholder_animation.connect_done(clone!(
                #[weak]
                obj,
                move |_| {
                    let imp = obj.imp();
                    imp.placeholder.set_visible(false);
                    imp.placeholder.set_paintable(None::<&gdk::Paintable>);
                    imp.placeholder.set_opacity(1.0);
                }
            ));
            self.placeholder_fade_animation
                .set(placeholder_animation)
                .expect("animation is uninitialized");
        }

        fn dispose(&self) {
            if let Some(handler_id) = self.loader_handler_id.borrow_mut().take() {
                self.loader.disconnect(handler_id);
            }
            if let Some(handler_id) = self.thumbnail_loader_handler_id.borrow_mut().take() {
                self.thumbnail_loader.disconnect(handler_id);
            }
            if let Some(source_id) = self.click_timeout.borrow_mut().take() {
                source_id.remove();
            }

            self.dispose_template();
        }
    }

    impl WidgetImpl for MediaViewerPage {}
}

glib::wrapper! {
    pub(crate) struct MediaViewerPage(ObjectSubclass<imp::MediaViewerPage>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MediaViewerPage {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// A page of the media viewer, showing a single photo or video.
///
/// Only one media branch is installed in the widget tree at a time: a
/// `ZoomablePicture` for photos, or a `GtkGraphicsOffload` around a
/// `GtkPicture` bound to the shared `GtkMediaFile` for videos. A blurred
/// placeholder is overlaid until the real media is ready, and is unmapped
/// once it is no longer needed.
impl MediaViewerPage {
    pub(crate) fn connect_zoom_changed<F: Fn(&Self, f64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "zoom-changed",
            true,
            glib::closure_local!(move |obj: Self, percent: f64| {
                f(&obj, percent);
            }),
        )
    }

    pub(crate) fn connect_status_changed<F: Fn(&Self, f64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_closure(
            "status-changed",
            true,
            glib::closure_local!(move |obj: Self, progress: f64| {
                f(&obj, progress);
            }),
        )
    }

    pub(crate) fn is_video(&self) -> bool {
        matches!(*self.imp().item.borrow(), Some(ViewerItem::Video { .. }))
    }

    pub(crate) fn is_animation(&self) -> bool {
        matches!(
            *self.imp().item.borrow(),
            Some(ViewerItem::Video {
                is_animation: true,
                ..
            })
        )
    }

    /// The current download progress in `[0, 1]`, or `-1` if not downloading.
    pub(crate) fn download_progress(&self) -> f64 {
        match self.imp().loader.status() {
            FileStatus::Downloading(progress) => progress,
            _ => -1.0,
        }
    }

    /// Shows the given item.
    pub(crate) fn set_item(
        &self,
        session: &model::ClientStateSession,
        item: ViewerItem,
        playback: Option<&playback_manager::PlaybackManager>,
    ) {
        let imp = self.imp();

        imp.generation.set(imp.generation.get() + 1);
        self.cancel_click_timeout();
        imp.displayed.set(false);
        imp.photo_decoded.set(false);
        imp.is_stream_bound.set(false);
        imp.is_saving.set(false);
        imp.pending_save.borrow_mut().take();

        *imp.playback.borrow_mut() = playback.cloned();

        let placeholder = item.placeholder().cloned();
        *imp.placeholder_texture.borrow_mut() = placeholder;
        imp.placeholder
            .set_target_aspect_ratio(item.aspect_ratio().unwrap_or(0.0));
        let thumbnail = match &item {
            ViewerItem::Video { thumbnail, .. } => thumbnail.clone(),
            ViewerItem::Photo { .. } => None,
        };
        imp.thumbnail_loader.unbind();
        imp.preview_texture.borrow_mut().take();
        imp.preview_decoded.set(false);

        // Tear down both branches before choosing the one for this item.
        self.stop_transitions();
        imp.zoomable.clear();
        imp.zoomable.set_opacity(1.0);
        imp.zoomable.set_visible(false);
        imp.video_picture.set_paintable(None::<&gdk::Paintable>);
        imp.offload
            .set_enabled(gtk::GraphicsOffloadEnabled::Disabled);
        imp.offload.set_visible(false);

        let is_photo = matches!(item, ViewerItem::Photo { .. });
        imp.media_stack
            .set_visible_child_name(if is_photo { "photo" } else { "video" });

        self.apply_placeholder_paintable();
        imp.placeholder.set_opacity(1.0);
        imp.placeholder.set_visible(true);

        let media_type = match &item {
            ViewerItem::Photo { .. } => MediaType::Photo,
            ViewerItem::Video { .. } => MediaType::Video,
        };
        imp.loader.bind(session, media_type, item.file());

        *imp.item.borrow_mut() = Some(item);

        self.update_status();

        if let Some(thumbnail) = thumbnail.as_ref() {
            imp.thumbnail_loader
                .bind(session, MediaType::Photo, &thumbnail.file);
        }
        self.update_video_preview();

        // Preload the full-resolution media previews of every page in the
        // viewer window: decoded photos and high-resolution video previews.
        if is_photo {
            if imp.loader.status() == FileStatus::CanBeDownloaded {
                imp.loader.request_download();
            }
        } else if imp.thumbnail_loader.status() == FileStatus::CanBeDownloaded {
            imp.thumbnail_loader.request_download();
        }
    }

    /// Applies the best available placeholder to the placeholder widget.
    fn apply_placeholder_paintable(&self) {
        let imp = self.imp();

        if let Some(preview) = imp.preview_texture.borrow().clone() {
            imp.placeholder.set_paintable(Some(&preview));
            imp.placeholder.set_blurred(false);
        } else {
            imp.placeholder
                .set_paintable(imp.placeholder_texture.borrow().as_ref());
            imp.placeholder.set_blurred(true);
        }
    }

    /// The path of the media file of this item, if it has been downloaded.
    fn media_path(&self) -> Option<glib::GString> {
        if self.imp().loader.status() != FileStatus::Downloaded {
            return None;
        }

        self.imp().loader.path()
    }

    /// Displays the media of this page.
    pub(crate) fn activate(&self) {
        let imp = self.imp();

        imp.displayed.set(true);

        imp.loader.maybe_start_auto_download();

        match &*imp.item.borrow() {
            Some(ViewerItem::Photo { .. }) => {
                if !imp.zoomable.has_texture() {
                    self.apply_placeholder_paintable();
                    imp.placeholder.set_opacity(1.0);
                    imp.placeholder.set_visible(true);
                }
                if imp.loader.status() == FileStatus::CanBeDownloaded {
                    imp.loader.request_download();
                }
                self.maybe_decode_photo();
            }
            Some(ViewerItem::Video { .. }) => {
                if imp.loader.status() == FileStatus::CanBeDownloaded {
                    imp.loader.request_download();
                }
                if self.media_path().is_some() {
                    self.start_playback();
                }
            }
            None => {}
        }
    }

    /// Stops displaying the media of this page.
    ///
    /// Photos stay decoded while the page remains inside the preload window
    /// around the displayed item, so that swiping back and forth is instant.
    /// They are released when the page leaves the window, see [`Self::unload`].
    pub(crate) fn deactivate(&self) {
        let imp = self.imp();

        imp.displayed.set(false);
        self.cancel_click_timeout();

        if let (Some(manager), Some(path)) = (imp.playback.borrow().clone(), self.media_path()) {
            if manager.is_current(&path) {
                manager.stop();
            }
        }

        let is_video = self.is_video();
        if is_video {
            self.reset_playback_ui();
            self.show_placeholder_immediately();
        } else {
            // Keep the decoded photo ready for the next activation.
            self.stop_transitions();
            imp.zoomable.set_opacity(1.0);
            if imp.zoomable.has_texture() {
                imp.zoomable.set_visible(true);
                imp.placeholder.set_visible(false);
                imp.placeholder.set_paintable(None::<&gdk::Paintable>);
            }
        }
    }

    /// Releases all decoded media and invalidates pending async work when
    /// this page leaves the preload window around the displayed item.
    pub(crate) fn unload(&self) {
        let imp = self.imp();

        imp.generation.set(imp.generation.get() + 1);
        self.cancel_click_timeout();
        imp.displayed.set(false);

        if let (Some(manager), Some(path)) = (imp.playback.borrow().clone(), self.media_path()) {
            if manager.is_current(&path) {
                manager.stop();
            }
        }

        imp.is_stream_bound.set(false);
        imp.photo_decoded.set(false);
        imp.is_saving.set(false);
        imp.pending_save.borrow_mut().take();

        self.stop_transitions();
        imp.zoomable.clear();
        imp.zoomable.set_opacity(1.0);
        imp.zoomable.set_visible(false);
        imp.video_picture.set_paintable(None::<&gdk::Paintable>);
        imp.offload
            .set_enabled(gtk::GraphicsOffloadEnabled::Disabled);
        imp.offload.set_visible(false);
        imp.placeholder.set_paintable(None::<&gdk::Paintable>);
        imp.placeholder.set_visible(false);
        imp.placeholder.set_opacity(1.0);
        imp.placeholder.set_target_aspect_ratio(0.0);
        imp.placeholder_texture.borrow_mut().take();
        imp.preview_texture.borrow_mut().take();
        imp.preview_decoded.set(false);
        imp.thumbnail_loader.unbind();
        imp.item.borrow_mut().take();
        imp.loader.unbind();
        imp.playback.borrow_mut().take();
    }

    /// Stops any crossfade animation in progress.
    fn stop_transitions(&self) {
        let imp = self.imp();

        if let Some(animation) = imp.photo_fade_animation.get() {
            animation.pause();
        }
        if let Some(animation) = imp.placeholder_fade_animation.get() {
            animation.pause();
        }
    }

    /// Shows the low-resolution placeholder over the media area immediately,
    /// cancelling any transition in progress.
    fn show_placeholder_immediately(&self) {
        let imp = self.imp();

        self.stop_transitions();

        imp.zoomable.clear();
        imp.zoomable.set_opacity(1.0);
        imp.zoomable.set_visible(false);
        imp.video_picture.set_paintable(None::<&gdk::Paintable>);
        imp.offload
            .set_enabled(gtk::GraphicsOffloadEnabled::Disabled);
        imp.offload.set_visible(false);

        self.apply_placeholder_paintable();
        imp.placeholder.set_opacity(1.0);
        imp.placeholder.set_visible(true);
    }

    /// Fades the decoded photo in over the placeholder.
    fn show_photo_with_transition(&self, texture: &gdk::Texture) {
        let imp = self.imp();

        self.stop_transitions();
        self.apply_placeholder_paintable();
        imp.placeholder.set_opacity(1.0);
        imp.placeholder.set_visible(true);
        imp.zoomable.set_texture(Some(texture));
        imp.zoomable.set_opacity(0.0);
        imp.zoomable.set_visible(true);

        let animation = imp
            .photo_fade_animation
            .get()
            .expect("animation is initialized");
        animation.set_value_from(0.0);
        animation.set_value_to(1.0);
        animation.play();
    }

    /// Shows the decoded photo immediately, for a page that is preloaded
    /// while not displayed.
    fn show_photo_immediately(&self, texture: &gdk::Texture) {
        let imp = self.imp();

        self.stop_transitions();
        imp.placeholder.set_visible(false);
        imp.placeholder.set_paintable(None::<&gdk::Paintable>);
        imp.placeholder.set_opacity(1.0);
        imp.zoomable.set_texture(Some(texture));
        imp.zoomable.set_opacity(1.0);
        imp.zoomable.set_visible(true);
    }

    /// Fades the placeholder out to reveal the playing video beneath it.
    fn fade_out_placeholder(&self) {
        let imp = self.imp();

        self.stop_transitions();
        self.apply_placeholder_paintable();
        imp.placeholder.set_opacity(1.0);
        imp.placeholder.set_visible(true);

        let animation = imp
            .placeholder_fade_animation
            .get()
            .expect("animation is initialized");
        animation.set_value_from(1.0);
        animation.set_value_to(0.0);
        animation.play();
    }

    /// Unbinds the media stream and hides the video branch of this page.
    fn reset_playback_ui(&self) {
        let imp = self.imp();

        if imp.is_stream_bound.get() {
            imp.is_stream_bound.set(false);
            imp.video_picture.set_paintable(None::<&gdk::Paintable>);
            imp.offload
                .set_enabled(gtk::GraphicsOffloadEnabled::Disabled);
            imp.offload.set_visible(false);
            self.show_placeholder_immediately();
        }
    }

    fn cancel_click_timeout(&self) {
        if let Some(source_id) = self.imp().click_timeout.borrow_mut().take() {
            source_id.remove();
        }
    }

    /// Plays the video of this page on the shared media stream of the
    /// session.
    fn start_playback(&self) {
        let imp = self.imp();

        if imp.is_stream_bound.get() {
            return;
        }

        let is_animation = match &*imp.item.borrow() {
            Some(ViewerItem::Video { is_animation, .. }) => *is_animation,
            _ => return,
        };
        let Some(manager) = imp.playback.borrow().clone() else {
            return;
        };
        let Some(path) = self.media_path() else {
            return;
        };

        let media = manager.media_file();

        media.set_muted(is_animation);
        media.set_loop(is_animation);

        let generation = imp.generation.get();

        manager.play_file(
            &path,
            clone!(
                #[weak(rename_to = page)]
                self,
                move || {
                    page.reset_playback_ui();
                }
            ),
            clone!(
                #[weak(rename_to = page)]
                self,
                move |media: &gtk::MediaFile| {
                    let imp = page.imp();

                    if !imp.displayed.get() || imp.generation.get() != generation {
                        return;
                    }

                    imp.is_stream_bound.set(true);
                    imp.video_picture.set_paintable(Some(media));
                    imp.offload
                        .set_enabled(gtk::GraphicsOffloadEnabled::Enabled);
                    imp.offload.set_visible(true);

                    media.play();
                    page.fade_out_placeholder();
                }
            ),
            clone!(
                #[weak(rename_to = page)]
                self,
                move || {
                    page.reset_playback_ui();
                }
            ),
        );
    }

    /// Emits the current download progress to the viewer.
    fn emit_status(&self) {
        let progress = self.download_progress();
        self.emit_by_name::<()>("status-changed", &[&progress]);
    }

    /// Updates the widgets according to the status of the loader.
    fn update_status(&self) {
        let imp = self.imp();

        self.emit_status();

        match imp.loader.status() {
            FileStatus::Downloaded => {
                match &*imp.item.borrow() {
                    Some(ViewerItem::Photo { .. }) => self.maybe_decode_photo(),
                    Some(ViewerItem::Video { .. }) if imp.displayed.get() => self.start_playback(),
                    _ => {}
                }

                if let Some(destination) = imp.pending_save.borrow_mut().take() {
                    self.copy_media_to(destination);
                }
            }
            FileStatus::Downloading(_) | FileStatus::CanBeDownloaded | FileStatus::Uploading(_) => {
            }
        }
    }

    /// Updates the high-resolution preview of a video from its thumbnail
    /// loader.
    fn update_video_preview(&self) {
        let imp = self.imp();

        if !matches!(*imp.item.borrow(), Some(ViewerItem::Video { .. })) {
            return;
        }

        if imp.thumbnail_loader.status() == FileStatus::Downloaded {
            self.maybe_decode_video_preview();
        }
    }

    /// Decodes the high-resolution video preview on a worker thread.
    fn maybe_decode_video_preview(&self) {
        let imp = self.imp();

        if imp.preview_decoded.get() {
            return;
        }

        let Some(path) = imp.thumbnail_loader.path() else {
            return;
        };

        imp.preview_decoded.set(true);

        let generation = imp.generation.get();
        let path = path.to_string();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = gio::spawn_blocking(move || gdk::Texture::from_filename(&path))
                    .await
                    .unwrap();

                let imp = obj.imp();
                if imp.generation.get() != generation {
                    return;
                }

                match result {
                    Ok(texture) => {
                        *imp.preview_texture.borrow_mut() = Some(texture);
                        if imp.placeholder.is_visible() {
                            obj.apply_placeholder_paintable();
                        }
                    }
                    Err(e) => {
                        imp.preview_decoded.set(false);
                        log::warn!("Error decoding a video preview: {e:?}");
                    }
                }
            }
        ));
    }

    /// Decodes the photo of this page on a worker thread, if it has been
    /// downloaded and not decoded yet.
    fn maybe_decode_photo(&self) {
        let imp = self.imp();

        if imp.photo_decoded.get() {
            return;
        }

        let Some(path) = imp.loader.path() else {
            return;
        };

        imp.photo_decoded.set(true);

        let generation = imp.generation.get();
        let path = path.to_string();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = gio::spawn_blocking(move || gdk::Texture::from_filename(&path))
                    .await
                    .unwrap();

                if obj.imp().generation.get() != generation {
                    return;
                }

                match result {
                    Ok(texture) => {
                        let imp = obj.imp();
                        if imp.displayed.get() {
                            obj.show_photo_with_transition(&texture);
                        } else {
                            obj.show_photo_immediately(&texture);
                        }
                    }
                    Err(e) => {
                        obj.imp().photo_decoded.set(false);
                        log::warn!("Error decoding a photo: {e:?}");
                    }
                }
            }
        ));
    }

    /// Handles a click on the media surface, toggling chrome or zooming.
    ///
    /// Photos wait for the double-click timeout, so that a double-click zooms
    /// without flashing the chrome revealers. Videos react immediately.
    fn handle_page_click(&self, n_press: i32) {
        let Some(viewer) = self
            .ancestor(MediaViewer::static_type())
            .and_downcast::<MediaViewer>()
        else {
            return;
        };

        if viewer.is_carousel_swiping() {
            return;
        }

        let imp = self.imp();
        if imp.item.borrow().is_none() {
            return;
        }

        if self.is_video() {
            if n_press == 1 {
                viewer.toggle_chrome();
            }
            return;
        }

        if n_press >= 2 {
            self.cancel_click_timeout();
            imp.zoomable.double_click_zoom();
            return;
        }

        if n_press != 1 {
            return;
        }

        if !viewer.is_chrome_revealed() {
            viewer.handle_user_activity();
            return;
        }

        self.cancel_click_timeout();
        let delay = gtk::Settings::default()
            .map(|settings| settings.gtk_double_click_time().max(0) as u32)
            .unwrap_or(300);
        let generation = imp.generation.get();
        let timeout_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(delay as u64),
            clone!(
                #[weak(rename_to = page)]
                self,
                move || {
                    let imp = page.imp();
                    imp.click_timeout.borrow_mut().take();
                    if imp.generation.get() != generation || !imp.displayed.get() {
                        return;
                    }
                    if let Some(viewer) = page
                        .ancestor(MediaViewer::static_type())
                        .and_downcast::<MediaViewer>()
                    {
                        if !viewer.is_carousel_swiping() {
                            viewer.toggle_chrome();
                        }
                    }
                }
            ),
        );
        *imp.click_timeout.borrow_mut() = Some(timeout_id);
    }

    /// Zooms the photo in.
    pub(crate) fn zoom_in(&self) {
        self.imp().zoomable.zoom_in();
    }

    /// Zooms the photo out.
    pub(crate) fn zoom_out(&self) {
        self.imp().zoomable.zoom_out();
    }

    /// Resets the zoom and pan of the photo.
    pub(crate) fn reset_zoom(&self) {
        self.imp().zoomable.reset_zoom();
    }

    /// Rotates the photo clockwise.
    pub(crate) fn rotate_clockwise(&self) {
        self.imp().zoomable.rotate_clockwise();
    }

    /// The current zoom of the photo as an actual pixel percentage.
    pub(crate) fn zoom_percentage(&self) -> f64 {
        self.imp().zoomable.percentage()
    }

    /// Saves the media of this page to the user's Downloads directory.
    pub(crate) fn save_to_downloads(&self) {
        self.save_to_destination(SaveDestination::Downloads);
    }

    /// Asks the user where to save the media of this page and saves it there.
    pub(crate) fn save_as(&self) {
        let imp = self.imp();

        if imp.item.borrow().is_none() {
            return;
        }

        let generation = imp.generation.get();
        let local_path = self.media_path();
        let file_name = self.suggested_file_name(local_path.as_deref());
        let parent = self.root().and_downcast::<gtk::Window>();

        let dialog = gtk::FileDialog::new();
        let title = gettext("Save Media");
        dialog.set_title(&title);
        dialog.set_initial_name(Some(file_name.as_str()));

        utils::spawn(clone!(
            #[weak(rename_to = page)]
            self,
            async move {
                let Ok(destination) = dialog.save_future(parent.as_ref()).await else {
                    return;
                };

                if page.imp().generation.get() != generation {
                    return;
                }

                page.save_to_destination(SaveDestination::File(destination));
            }
        ));
    }

    /// Saves the media of this page to the given destination, downloading
    /// it first if needed.
    fn save_to_destination(&self, destination: SaveDestination) {
        let imp = self.imp();

        if imp.item.borrow().is_none() || imp.pending_save.borrow().is_some() || imp.is_saving.get()
        {
            return;
        }

        match imp.loader.status() {
            FileStatus::Downloaded => self.copy_media_to(destination),
            FileStatus::CanBeDownloaded => {
                utils::show_toast(self, gettext("Downloading media…"));
                *imp.pending_save.borrow_mut() = Some(destination);
                imp.loader.request_download();
            }
            FileStatus::Downloading(_) => {
                utils::show_toast(self, gettext("Downloading media…"));
                *imp.pending_save.borrow_mut() = Some(destination);
            }
            FileStatus::Uploading(_) => {
                utils::show_toast(self, gettext("Failed to save media"));
            }
        }
    }

    /// Copies the downloaded media of this page to the given destination.
    fn copy_media_to(&self, destination: SaveDestination) {
        let Some(path) = self.media_path() else {
            utils::show_toast(self, gettext("Failed to save media"));
            return;
        };

        let file_name = self.suggested_file_name(Some(path.as_str()));
        let source_path = path.to_string();
        let generation = self.imp().generation.get();
        self.imp().is_saving.set(true);

        utils::spawn(clone!(
            #[weak(rename_to = page)]
            self,
            async move {
                let is_downloads = destination.is_downloads();
                let result = save::save_file(&source_path, &file_name, destination).await;

                if page.imp().generation.get() == generation {
                    page.imp().is_saving.set(false);
                }

                if page.root().is_none() || page.imp().generation.get() != generation {
                    if let Err(error) = result {
                        log::warn!("Failed to save media: {error}");
                    }
                    return;
                }

                match result {
                    Ok(()) => {
                        let title = if is_downloads {
                            gettext("Saved to Downloads")
                        } else {
                            gettext("Saved")
                        };
                        utils::show_toast(&page, title);
                    }
                    Err(error) => {
                        log::warn!("Failed to save media: {error}");
                        utils::show_toast(&page, gettext("Failed to save media"));
                    }
                }
            }
        ));
    }

    /// The file name to suggest when saving the media of this page.
    fn suggested_file_name(&self, local_path: Option<&str>) -> String {
        self.imp()
            .item
            .borrow()
            .as_ref()
            .map(|item| item.suggested_file_name(local_path))
            .unwrap_or_else(|| "media".to_string())
    }

    /// The copied decoded texture of this page, if a photo is decoded.
    pub(crate) fn photo_texture(&self) -> Option<gdk::Texture> {
        let path = self.media_path()?;
        match gdk::Texture::from_filename(&path) {
            Ok(texture) => Some(texture),
            Err(error) => {
                log::warn!("Failed to load photo for clipboard: {error:?}");
                None
            }
        }
    }

    /// Opens the media of this page with the default application, downloading
    /// it first if needed.
    pub(crate) fn open_externally(&self) {
        if let Some(path) = self.media_path() {
            let file = gio::File::for_path(path.as_str());
            let launcher = gtk::FileLauncher::new(Some(&file));
            let parent = self.root().and_downcast::<gtk::Window>();
            launcher.launch(parent.as_ref(), gio::Cancellable::NONE, |result| {
                if let Err(error) = result {
                    log::warn!("Failed to open media externally: {error:?}");
                }
            });
            return;
        }

        match self.imp().loader.status() {
            FileStatus::CanBeDownloaded => {
                utils::show_toast(self, gettext("Downloading media…"));
                self.imp().loader.request_download();
            }
            FileStatus::Downloading(_) => {
                utils::show_toast(self, gettext("Downloading media…"));
            }
            FileStatus::Uploading(_) | FileStatus::Downloaded => {
                utils::show_toast(self, gettext("Failed to open media"));
            }
        }
    }
}
