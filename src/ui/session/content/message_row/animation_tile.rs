use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::FileStatus;
use crate::model;
use crate::model::MediaType;
use crate::ui::SpoilerOverlay;

const INDICATOR_LABEL: &str = "GIF";
/// The duration of the crossfade animation, in ms.
const CROSSFADE_DURATION: u32 = 180;

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct AnimationTile {
        /// Whether the animation is shown fully over a blurred backdrop
        /// instead of being cropped to fill the tile.
        pub(super) fit_mode: Cell<bool>,
        pub(super) overlay: gtk::Overlay,
        pub(super) spoiler_overlay: OnceCell<SpoilerOverlay>,
        pub(super) picture: super::super::MediaPicture,
        pub(super) indicator: gtk::Label,
        pub(super) download_button: super::super::MediaDownloadButton,
        pub(super) click: gtk::GestureClick,
        pub(super) loader: super::super::MediaLoader,
        /// The loaded animation stream, if any.
        pub(super) media: RefCell<Option<gtk::MediaFile>>,
        pub(super) prepared_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        /// Whether the playback should start as soon as the media stream is
        /// ready, as a result of an explicit user action.
        pub(super) pending_play: Cell<bool>,
        /// Whether the animation file has been loaded into a media stream.
        /// This is set to true in [`Self::prepare_animation`] and reset when
        /// the stream is closed, so that the stream is only created once
        /// per media lifetime.
        pub(super) media_prepared: Cell<bool>,
        /// The shared preview component rendering the minithumbnail or the
        /// high-resolution thumbnail.
        pub(super) thumbnail: super::super::MediaThumbnail,
        /// The API to keep track of the animation that fades the thumbnail
        /// out once the animation starts playing.
        pub(super) thumbnail_fade_animation: OnceCell<adw::TimedAnimation>,
        /// Whether the playback was paused with an explicit user action.
        ///
        /// A playback paused this way is never resumed automatically,
        /// in contrast to a playback paused because the content went out
        /// of sight.
        pub(super) user_paused: Cell<bool>,
        /// Whether enough of the preview intersects with the visible area
        /// of the chat history.
        pub(super) visible_on_screen: Cell<bool>,
        /// The scroll adjustments of the enclosing scrolled window together
        /// with their connected signal handler ids, used for tracking the
        /// visibility on screen. It is only set while this widget is mapped.
        /// The vertical adjustment comes first.
        pub(super) adjustment_handlers: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
        /// The list view showing this widget, used as a coordinate space
        /// for computing the visibility on screen.
        pub(super) list_view: glib::WeakRef<gtk::ListView>,
        pub(super) click_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) loader_handler_id: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AnimationTile {
        const NAME: &'static str = "PaplAnimationTile";
        type Type = super::AnimationTile;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for AnimationTile {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.set_layout_manager(Some(gtk::BinLayout::new()));

            self.picture.set_hexpand(true);
            self.picture.set_vexpand(true);
            self.overlay.set_child(Some(&self.picture));

            self.thumbnail.set_hexpand(true);
            self.thumbnail.set_vexpand(true);
            self.overlay.add_overlay(&self.thumbnail);

            self.indicator.set_label(INDICATOR_LABEL);
            self.indicator.set_halign(gtk::Align::Start);
            self.indicator.set_valign(gtk::Align::Start);
            self.indicator.add_css_class("osd-indicator");
            self.overlay.add_overlay(&self.indicator);

            self.download_button.set_halign(gtk::Align::Center);
            self.download_button.set_valign(gtk::Align::Center);
            self.overlay.add_overlay(&self.download_button);

            self.click.set_button(1);
            self.overlay.add_controller(self.click.clone());

            let spoiler_overlay = SpoilerOverlay::new();
            spoiler_overlay.set_child(&self.overlay);
            spoiler_overlay.add_css_class("media-spoiler");
            spoiler_overlay.set_overflow(gtk::Overflow::Hidden);
            spoiler_overlay.set_parent(&*obj);
            self.spoiler_overlay.set(spoiler_overlay).unwrap();

            let handler_id = self.loader.connect_status_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.update_status();
                }
            ));
            *self.loader_handler_id.borrow_mut() = Some(handler_id);

            let target = adw::CallbackAnimationTarget::new(clone!(
                #[weak]
                obj,
                move |value| {
                    obj.imp().thumbnail.set_opacity(value);
                }
            ));
            let animation = adw::TimedAnimation::new(&*obj, 1.0, 0.0, CROSSFADE_DURATION, target);
            animation.set_easing(adw::Easing::EaseOutCubic);
            animation.set_follow_enable_animations_setting(true);
            animation.connect_done(clone!(
                #[weak]
                obj,
                move |_| {
                    let imp = obj.imp();
                    imp.thumbnail.set_visible(false);
                    imp.thumbnail.set_opacity(1.0);
                }
            ));
            self.thumbnail_fade_animation
                .set(animation)
                .expect("animation is uninitialized");
        }

        fn dispose(&self) {
            if let Some(handler_id) = self.loader_handler_id.borrow_mut().take() {
                self.loader.disconnect(handler_id);
            }

            if let Some(handler_id) = self.prepared_handler_id.take() {
                if let Some(media) = self.media.borrow().as_ref() {
                    media.disconnect(handler_id);
                }
            }

            if let Some(media) = self.media.borrow_mut().take() {
                media.pause();
                media.clear();
            }

            for (adjustment, handler_id) in self.adjustment_handlers.borrow_mut().drain(..) {
                adjustment.disconnect(handler_id);
            }
            self.list_view.set(None);

            self.thumbnail.unparent();
            if let Some(spoiler_overlay) = self.spoiler_overlay.get() {
                spoiler_overlay.clear_child();
                spoiler_overlay.unparent();
            }
        }
    }

    impl WidgetImpl for AnimationTile {
        fn map(&self) {
            self.parent_map();

            // The download is started when the widget is shown, so that
            // animations that are only scrolled past are not downloaded.
            let obj = self.obj();
            let imp = obj.imp();
            imp.loader.maybe_start_auto_download();

            imp.thumbnail.maybe_download_thumbnail();

            // Reconnect the click handler in case the playback was closed
            // when the widget was unmapped.
            obj.update_status();
            obj.attach_visibility_tracker();
        }

        fn unmap(&self) {
            // The media pipeline is stopped as soon as the widget goes out
            // of sight. Leaving a merely paused pipeline behind would keep
            // its resources allocated, and its synchronous teardown on the
            // main thread at widget destruction could then freeze the whole
            // UI if the pipeline had gotten stuck in the meantime.
            let obj = self.obj();
            obj.close_media();
            obj.detach_visibility_tracker();
            self.parent_unmap();
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);

            if self.obj().is_mapped() {
                self.obj().update_visible_on_screen();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct AnimationTile(ObjectSubclass<imp::AnimationTile>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AnimationTile {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// A tile showing an animation (GIF), which is played inline in the chat.
impl AnimationTile {
    /// Sets whether the animation is shown fully over a blurred backdrop
    /// instead of being cropped to fill the tile.
    ///
    /// This is used for single animations, whose tile can be wider than the
    /// animation because of a caption.
    pub(crate) fn set_fit_mode(&self, fit_mode: bool) {
        let imp = self.imp();

        if imp.fit_mode.get() == fit_mode {
            return;
        }

        imp.fit_mode.set(fit_mode);
        imp.picture.set_content_fit(if fit_mode {
            gtk::ContentFit::Contain
        } else {
            gtk::ContentFit::Cover
        });
        if !fit_mode {
            imp.picture.set_backdrop(None::<&gdk::Paintable>);
        }
        imp.thumbnail.set_fit_mode(fit_mode);
    }

    /// Updates the blurred backdrop of the main picture, which is shown while
    /// the animation is playing.
    fn update_picture_backdrop(&self) {
        let imp = self.imp();

        if !imp.fit_mode.get() {
            imp.picture.set_backdrop(None::<&gdk::Paintable>);
            return;
        }

        let texture = imp.thumbnail.current_texture();
        imp.picture.set_backdrop(texture.as_ref());
    }

    /// Sets whether the animation of this tile must be hidden under a spoiler
    /// overlay.
    pub(crate) fn set_has_spoiler(&self, has_spoiler: bool) {
        let imp = self.imp();
        let Some(spoiler_overlay) = imp.spoiler_overlay.get() else {
            return;
        };

        spoiler_overlay.set_hidden(has_spoiler);
    }

    /// Shows the given animation (GIF).
    pub(crate) fn set_animation(
        &self,
        session: &model::ClientStateSession,
        animation: &tdlib::types::Animation,
    ) {
        let imp = self.imp();

        // This widget may be reused for other animations, in which case the
        // playback of the previous one needs to be stopped.
        self.reset_media_state();
        imp.thumbnail.bump_generation();

        imp.picture.set_paintable(gdk::Paintable::NONE);
        imp.picture.set_backdrop(None::<&gdk::Paintable>);

        let aspect_ratio = animation.width as f64 / animation.height.max(1) as f64;
        imp.picture.set_aspect_ratio(aspect_ratio);

        // Store the low-resolution preview and the high-resolution thumbnail,
        // so that the preview is never empty. The component's generation is
        // bumped before binding the media, so that in-flight asynchronous
        // operations for the previous animation are discarded.
        imp.thumbnail.set_preview(animation.minithumbnail.as_ref());
        imp.thumbnail
            .set_thumbnail(session, animation.thumbnail.as_ref());

        imp.loader
            .bind(session, MediaType::Video, &animation.animation);
        self.update_status();

        // If the widget is already shown, the pending downloads must be
        // started right away instead of waiting for the next mapping.
        if self.is_mapped() {
            imp.loader.maybe_start_auto_download();
            imp.thumbnail.maybe_download_thumbnail();
            self.try_show_thumbnail();
        }
    }

    /// Updates the widgets according to the status of the loader.
    fn update_status(&self) {
        let imp = self.imp();
        let status = imp.loader.status();

        match status {
            FileStatus::Downloaded => {
                imp.download_button.set_visible(false);

                // Show the preview until the animation is playing, so that
                // the tile is not empty.
                self.try_show_thumbnail();

                // Animations are played manually by clicking.
                self.connect_playback_toggle_handler();
            }
            FileStatus::Downloading(progress) => {
                let manual = !imp.loader.is_auto();

                imp.download_button.set_visible(manual);
                imp.download_button
                    .set_status(FileStatus::Downloading(progress));

                if manual {
                    // Clicking again cancels the download.
                    self.replace_click_handler(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move |_, _, _, _| {
                            obj.imp().loader.cancel_download();
                        }
                    ));
                } else {
                    self.disconnect_click_handler();
                }
            }
            FileStatus::CanBeDownloaded => {
                self.reset_media_state();
                self.try_show_thumbnail();

                imp.download_button.set_visible(true);
                imp.download_button.set_status(FileStatus::CanBeDownloaded);

                self.replace_click_handler(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _, _, _| {
                        obj.imp().loader.request_download();
                    }
                ));
            }
            // Animations are never uploaded by this client.
            FileStatus::Uploading(_) => {}
        }
    }

    /// Loads the animation located at `path` into a media stream without
    /// starting the playback.
    ///
    /// The playback is started as soon as the stream is ready, if a playback
    /// was requested meanwhile. Clicking the preview toggles the playback.
    fn prepare_animation(&self, path: &glib::GString) {
        let imp = self.imp();

        self.reset_media_state();

        // The animation may have been downloaded right before this call.
        imp.download_button.set_visible(false);

        let media = gtk::MediaFile::for_filename(path.as_str());
        media.set_muted(true);
        media.set_loop(true);

        // Start the playback as soon as the stream is ready, if a playback
        // was requested meanwhile.
        let handler_id = media.connect_prepared_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.imp().prepared_handler_id.take();
                obj.maybe_start_playback();
            }
        ));
        *imp.prepared_handler_id.borrow_mut() = Some(handler_id);

        *imp.media.borrow_mut() = Some(media.clone());
        imp.picture.set_paintable(Some(&media));

        imp.media_prepared.set(true);

        // Resetting the media state disconnected the click handler; connect
        // it again so that clicking can pause the playback.
        self.connect_playback_toggle_handler();
    }

    /// Stops the playback and drops the current media, resetting all
    /// associated state.
    fn reset_media_state(&self) {
        self.close_media();
        self.imp().user_paused.set(false);
    }

    /// Stops the playback and closes the current media stream, freeing the
    /// resources of the underlying pipeline.
    ///
    /// Closing the stream is essential: merely pausing it would leave a
    /// full media pipeline behind, whose teardown happens synchronously on
    /// the main thread when the stream is eventually dropped. If such a
    /// leftover pipeline got stuck, the whole UI would freeze. The loader
    /// binding is kept, so that the stream can be prepared again later with
    /// [`Self::maybe_prepare_media`].
    fn close_media(&self) {
        let imp = self.imp();

        if let Some(handler_id) = imp.prepared_handler_id.take() {
            if let Some(media) = imp.media.borrow().as_ref() {
                media.disconnect(handler_id);
            }
        }

        if let Some(media) = imp.media.borrow_mut().take() {
            media.pause();
            // Clearing the file closes the stream, stopping the pipeline
            // of the media backend. Merely dropping the stream would leave
            // the teardown to the object finalization.
            media.clear();
        }

        imp.pending_play.set(false);
        imp.media_prepared.set(false);
        imp.picture.set_paintable(gdk::Paintable::NONE);
        imp.picture.set_backdrop(None::<&gdk::Paintable>);

        self.disconnect_click_handler();

        // Show the preview, so that the tile is not empty once the
        // media stream is closed.
        self.restore_thumbnail();
    }

    /// Prepares the media stream from the bound file if it has been downloaded
    /// and the stream has not been prepared yet.
    ///
    /// This is only called when the user explicitly clicks to play, so that
    /// animations that are merely shown on screen do not keep a pipeline alive.
    fn maybe_prepare_media(&self) {
        let imp = self.imp();

        if imp.media_prepared.get() || imp.media.borrow().is_some() {
            return;
        }

        if imp.loader.status() == FileStatus::Downloaded {
            if let Some(path) = imp.loader.path() {
                self.prepare_animation(&path);
            }
        }

        // The thumbnail may have been downloaded already.
        self.try_show_thumbnail();
    }

    /// Shows the thumbnail as a preview if it has been downloaded already.
    ///
    /// The animation stream is not replaced while it is playing, so that the
    /// playback is not interrupted.
    fn try_show_thumbnail(&self) {
        let imp = self.imp();

        if imp.media.borrow().is_some() {
            // The animation stream is playing, so the thumbnail is not needed.
            return;
        }

        imp.thumbnail.try_show_thumbnail();
    }

    /// Starts the playback if it has been explicitly requested and the
    /// current state allows it: the media must be prepared and visible on
    /// screen, not paused by the user.
    fn maybe_start_playback(&self) {
        let imp = self.imp();

        if !imp.pending_play.get() {
            return;
        }

        if !imp.visible_on_screen.get() || imp.user_paused.get() {
            return;
        }

        let media = match imp.media.borrow().as_ref() {
            Some(media) => media.clone(),
            None => return,
        };

        if !media.is_prepared() || media.is_playing() {
            return;
        }

        media.play();
        imp.pending_play.set(false);

        self.update_picture_backdrop();
        self.fade_out_thumbnail();
    }

    /// Fades the thumbnail out over the playing animation.
    fn fade_out_thumbnail(&self) {
        let imp = self.imp();
        let animation = imp
            .thumbnail_fade_animation
            .get()
            .expect("animation is initialized");

        animation.pause();
        imp.thumbnail.set_visible(true);
        imp.thumbnail.set_opacity(1.0);
        animation.set_value_from(1.0);
        animation.set_value_to(0.0);
        animation.play();
    }

    /// Shows the thumbnail immediately, cancelling any fade in progress.
    fn restore_thumbnail(&self) {
        let imp = self.imp();

        if let Some(animation) = imp.thumbnail_fade_animation.get() {
            animation.pause();
        }
        imp.thumbnail.set_opacity(1.0);
        imp.thumbnail.set_visible(true);
        self.try_show_thumbnail();
    }

    /// Pauses the playback because the content went out of sight.
    ///
    /// The playback is only resumed when the user clicks to play again.
    fn pause_for_invisibility(&self) {
        if let Some(media) = &*self.imp().media.borrow() {
            if media.is_playing() {
                media.pause();
            }
        }
    }

    /// Clicking the animation preview starts or pauses the playback.
    ///
    /// If the animation has not been loaded into a media stream yet, the
    /// stream is created on demand and playback starts as soon as it is ready.
    fn toggle_playback(&self) {
        let imp = self.imp();

        if imp.media.borrow().is_none() {
            // The animation has not been decoded yet. Create the stream and
            // start playback as soon as it is ready.
            imp.pending_play.set(true);
            self.maybe_prepare_media();
            return;
        }

        let media = match imp.media.borrow().as_ref() {
            Some(media) => media.clone(),
            None => return,
        };

        if media.is_playing() {
            imp.user_paused.set(true);
            imp.pending_play.set(false);
            media.pause();
        } else {
            imp.user_paused.set(false);
            imp.pending_play.set(false);
            // If the stream is not ready yet, the playback starts as soon
            // as it is.
            if media.is_prepared() {
                media.play();
            } else {
                imp.pending_play.set(true);
            }
        }
    }

    /// Starts tracking whether this widget is visible on screen.
    ///
    /// This watches the adjustments of the enclosing scrolled window and
    /// computes the intersection between this widget and the visible area
    /// of the chat history on every change.
    fn attach_visibility_tracker(&self) {
        let imp = self.imp();

        if !imp.adjustment_handlers.borrow().is_empty() {
            return;
        }

        let scrolled_window = self
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>();
        let list_view = self
            .ancestor(gtk::ListView::static_type())
            .and_downcast::<gtk::ListView>();

        let (Some(scrolled_window), Some(list_view)) = (scrolled_window, list_view) else {
            log::warn!("Couldn't track the visibility of an animation: no chat history found");
            return;
        };

        imp.list_view.set(Some(&list_view));

        let handler_pairs = [scrolled_window.vadjustment(), scrolled_window.hadjustment()]
            .into_iter()
            .map(|adjustment| {
                let handler_id = adjustment.connect_value_changed(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| {
                        obj.update_visible_on_screen();
                    }
                ));
                (adjustment, handler_id)
            })
            .collect();
        *imp.adjustment_handlers.borrow_mut() = handler_pairs;

        self.update_visible_on_screen();
    }

    /// Stops tracking the visibility on screen and pauses the playback.
    fn detach_visibility_tracker(&self) {
        let imp = self.imp();

        for (adjustment, handler_id) in imp.adjustment_handlers.borrow_mut().drain(..) {
            adjustment.disconnect(handler_id);
        }

        imp.list_view.set(None);

        self.set_visible_on_screen(false);
    }

    /// Computes whether this widget is sufficiently visible on screen.
    ///
    /// The content counts as visible when at least one third of its preview
    /// intersects with the visible area of the chat history. Requiring more
    /// than a single pixel avoids starting the playback during fast
    /// scrolling.
    fn update_visible_on_screen(&self) {
        let imp = self.imp();

        let computed = (|| {
            let list_view = imp.list_view.upgrade()?;

            let width = imp.picture.width() as f32;
            let height = imp.picture.height() as f32;
            if width <= 0.0 || height <= 0.0 {
                return None;
            }

            let bounds = imp.picture.compute_bounds(&list_view)?;

            let handlers = imp.adjustment_handlers.borrow();
            let (vadjustment, _) = handlers.first()?;
            let (hadjustment, _) = handlers.get(1)?;

            // The area of the chat history that is currently visible.
            let viewport_rect = gtk::graphene::Rect::new(
                hadjustment.value() as f32,
                vadjustment.value() as f32,
                hadjustment.page_size() as f32,
                vadjustment.page_size() as f32,
            );

            let intersection = bounds.intersection(&viewport_rect)?;

            Some(intersection.area() * 3.0 >= bounds.area())
        })();

        let visible_on_screen = computed.unwrap_or(false);

        self.set_visible_on_screen(visible_on_screen);
    }

    /// Sets whether this widget is sufficiently visible on screen and
    /// pauses the playback when it goes out of sight. A playback that was
    /// requested by the user while the content was off screen is resumed
    /// once the content becomes visible again.
    fn set_visible_on_screen(&self, visible_on_screen: bool) {
        let imp = self.imp();

        if imp.visible_on_screen.get() == visible_on_screen {
            return;
        }
        imp.visible_on_screen.set(visible_on_screen);

        if visible_on_screen {
            if imp.pending_play.get() {
                self.maybe_start_playback();
            }
        } else {
            self.pause_for_invisibility();
        }
    }

    /// Replaces the click gesture handler of the animation preview.
    fn replace_click_handler<F: Fn(&gtk::GestureClick, i32, f64, f64) + 'static>(&self, f: F) {
        let click = self.imp().click.clone();

        let handler_id = click.connect_released(f);

        if let Some(handler_id) = self.imp().click_handler_id.borrow_mut().replace(handler_id) {
            click.disconnect(handler_id);
        }
    }

    fn disconnect_click_handler(&self) {
        if let Some(handler_id) = self.imp().click_handler_id.borrow_mut().take() {
            self.imp().click.disconnect(handler_id);
        }
    }

    /// Connects the click gesture to start or pause the playback.
    fn connect_playback_toggle_handler(&self) {
        self.replace_click_handler(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| {
                obj.toggle_playback();
            }
        ));
    }

    /// Sets the maximum height of the animation shown by this tile.
    pub(crate) fn set_max_height(&self, max_height: i32) {
        let imp = self.imp();
        imp.picture.set_max_height(max_height);
        imp.thumbnail.set_max_height(max_height);
    }
}
