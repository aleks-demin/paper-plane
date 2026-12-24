use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use glib::clone;
use glib::Properties;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::FileStatus;
use crate::model;
use crate::model::MediaType;
use crate::ui::BlurOverlay;
use crate::ui::ViewerItem;
use crate::utils;

/// The duration of the crossfade animation, in ms.
const CROSSFADE_DURATION: u32 = 500;

mod imp {
    use super::*;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::MediaPhotoTile)]
    pub(crate) struct MediaPhotoTile {
        /// The aspect ratio (width over height) of the photo shown by this
        /// tile, used by the album grid to compute the tile size.
        #[property(get, default = 1.0)]
        pub(super) aspect_ratio: Cell<f64>,
        /// Whether the photo is shown fully over a blurred backdrop instead
        /// of being cropped to fill the tile.
        pub(super) fit_mode: Cell<bool>,
        pub(super) overlay: gtk::Overlay,
        pub(super) spoiler_overlay: OnceCell<BlurOverlay>,
        pub(super) picture: super::super::MediaPicture,
        pub(super) download_button: super::super::MediaDownloadButton,
        pub(super) click: gtk::GestureClick,
        pub(super) loader: super::super::MediaLoader,
        /// The shared preview component rendering the minithumbnail or the
        /// high-resolution photo while the full-resolution photo is not
        /// displayed yet.
        pub(super) thumbnail: super::super::MediaThumbnail,
        /// The API to keep track of the animation that fades the thumbnail
        /// out once the full-resolution photo is ready.
        pub(super) thumbnail_fade_animation: OnceCell<adw::TimedAnimation>,
        /// Incremented every time the displayed photo is reset, used to
        /// discard the results of out-of-date decodes.
        pub(super) image_generation: Cell<u64>,
        /// Whether decoding the full-resolution photo has been requested for
        /// the current generation.
        pub(super) image_loading: Cell<bool>,
        /// The photo that is currently displayed.
        pub(super) photo: RefCell<Option<tdlib::types::Photo>>,
        /// The callback to invoke when the user opens the media.
        ///
        /// Callers use it to show the media viewer, and may perform
        /// additional actions such as reporting a sponsored message click.
        pub(super) open_callback: RefCell<Option<Rc<dyn Fn()>>>,
        pub(super) click_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) loader_handler_id: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaPhotoTile {
        const NAME: &'static str = "PaplMediaPhotoTile";
        type Type = super::MediaPhotoTile;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for MediaPhotoTile {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.set_layout_manager(Some(gtk::BinLayout::new()));

            self.aspect_ratio.set(1.0);

            self.picture.set_hexpand(true);
            self.picture.set_vexpand(true);
            self.overlay.set_child(Some(&self.picture));

            self.thumbnail.set_hexpand(true);
            self.thumbnail.set_vexpand(true);
            self.overlay.add_overlay(&self.thumbnail);

            self.download_button.set_halign(gtk::Align::Center);
            self.download_button.set_valign(gtk::Align::Center);
            self.overlay.add_overlay(&self.download_button);

            self.click.set_button(1);
            self.overlay.add_controller(self.click.clone());

            let spoiler_overlay = BlurOverlay::new();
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

            obj.connect_scale_factor_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.update_photo_size();
                }
            ));
        }

        fn dispose(&self) {
            if let Some(handler_id) = self.loader_handler_id.borrow_mut().take() {
                self.loader.disconnect(handler_id);
            }

            self.thumbnail.unparent();
            if let Some(spoiler_overlay) = self.spoiler_overlay.get() {
                spoiler_overlay.clear_child();
                spoiler_overlay.unparent();
            }
        }
    }

    impl WidgetImpl for MediaPhotoTile {
        fn map(&self) {
            self.parent_map();

            // The download is started when the widget is shown, so that
            // photos that are only scrolled past are not downloaded.
            self.obj().imp().loader.maybe_start_auto_download();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MediaPhotoTile(ObjectSubclass<imp::MediaPhotoTile>)
        @extends gtk::Widget;
}

impl Default for MediaPhotoTile {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// A tile of a media album (or a single media message) showing a photo.
impl MediaPhotoTile {
    /// Sets whether the photo is shown fully over a blurred backdrop instead
    /// of being cropped to fill the tile.
    ///
    /// This is used for single photos, whose tile can be wider than the photo
    /// because of a caption. Album tiles keep the default cropping behavior.
    pub(crate) fn set_fit_mode(&self, fit_mode: bool) {
        self.imp().fit_mode.set(fit_mode);
        self.update_fit_mode();
    }

    /// Applies the fit mode to the picture and its preview backdrop.
    fn update_fit_mode(&self) {
        let imp = self.imp();

        if !imp.fit_mode.get() {
            imp.picture.set_content_fit(gtk::ContentFit::Cover);
            imp.picture.set_backdrop(None::<&gdk::Paintable>);
            return;
        }

        imp.picture.set_content_fit(gtk::ContentFit::Contain);
        let preview = imp.thumbnail.preview_texture();
        imp.picture.set_backdrop(preview.as_ref());
        imp.thumbnail.set_visible(false);
    }

    /// Sets whether the media of this tile must be hidden under a spoiler
    /// overlay.
    pub(crate) fn set_has_spoiler(&self, has_spoiler: bool) {
        let imp = self.imp();
        let Some(spoiler_overlay) = imp.spoiler_overlay.get() else {
            return;
        };

        spoiler_overlay.set_hidden(has_spoiler);
    }

    /// Shows the given photo.
    ///
    /// The photo size is chosen based on the scale factor and re-evaluated
    /// when it changes.
    pub(crate) fn set_photo(
        &self,
        session: &model::ClientStateSession,
        photo: &tdlib::types::Photo,
    ) {
        let imp = self.imp();

        self.disconnect_click_handler();
        *imp.photo.borrow_mut() = Some(photo.clone());

        imp.thumbnail.bump_generation();
        self.reset_to_preview();
        self.update_photo_size_with_session(session);
    }

    fn update_photo_size(&self) {
        let Some(session) = self.imp().loader.session() else {
            return;
        };

        self.update_photo_size_with_session(&session);
    }

    fn update_photo_size_with_session(&self, session: &model::ClientStateSession) {
        let imp = self.imp();
        let Some(photo) = &*imp.photo.borrow() else {
            return;
        };

        // Choose the right photo size based on the screen scale factor.
        let Some(photo_size) =
            utils::photo_size_for_scale_factor(&photo.sizes, self.scale_factor())
        else {
            return;
        };

        let aspect_ratio = photo_size.width as f64 / photo_size.height as f64;

        imp.aspect_ratio.set(aspect_ratio);
        self.notify("aspect-ratio");

        imp.picture.set_aspect_ratio(aspect_ratio);

        self.reset_to_preview();

        imp.thumbnail.set_preview(photo.minithumbnail.as_ref());
        imp.thumbnail.set_thumbnail(None);
        self.update_fit_mode();

        imp.loader
            .bind(session, MediaType::Photo, &photo_size.photo);

        // Show a low-resolution preview of the photo while it is not
        // downloaded.
        if imp.loader.status() != FileStatus::Downloaded {
            imp.thumbnail.show_preview();
        }

        self.update_status();

        // If the widget is already shown, the pending auto-download must be
        // started right away instead of waiting for the next mapping.
        if self.is_mapped() {
            imp.loader.maybe_start_auto_download();
        }
    }

    /// Updates the widgets according to the status of the loader.
    fn update_status(&self) {
        let imp = self.imp();
        let status = imp.loader.status();

        match status {
            FileStatus::Downloaded => {
                imp.download_button.set_visible(false);
                self.disconnect_click_handler();

                if let Some(path) = imp.loader.path() {
                    self.load_image(path.to_string());
                }

                // Downloaded photos are opened in the media viewer.
                self.connect_open_viewer_handler();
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
                imp.thumbnail.show_preview();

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
            // Photos are never uploaded by this client.
            FileStatus::Uploading(_) => {}
        }
    }

    /// Shows the preview immediately and discards any pending decode of the
    /// full-resolution photo.
    fn reset_to_preview(&self) {
        let imp = self.imp();

        imp.image_generation.set(imp.image_generation.get() + 1);
        imp.image_loading.set(false);

        if let Some(animation) = imp.thumbnail_fade_animation.get() {
            animation.pause();
        }
        imp.thumbnail.set_opacity(1.0);
        imp.thumbnail.set_visible(!imp.fit_mode.get());
        imp.picture.set_paintable(gdk::Paintable::NONE);
        imp.picture.set_backdrop(None::<&gdk::Paintable>);
    }

    /// Decodes the full-resolution image located at `path` on a worker thread
    /// and shows it, fading the preview out once it is ready.
    fn load_image(&self, path: String) {
        let imp = self.imp();

        if imp.image_loading.get() {
            return;
        }
        imp.image_loading.set(true);

        let generation = imp.image_generation.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = gio::spawn_blocking(move || utils::decode_image_from_path(&path))
                    .await
                    .unwrap();

                if obj.imp().image_generation.get() != generation {
                    return;
                }

                match result {
                    Ok(texture) => {
                        let imp = obj.imp();
                        imp.picture.set_paintable(Some(&texture));

                        if imp.fit_mode.get() {
                            imp.picture.set_backdrop(Some(&texture));
                            imp.thumbnail.set_visible(false);
                        } else {
                            obj.fade_out_thumbnail();
                        }
                    }
                    Err(e) => {
                        log::warn!("Error decoding an image: {e:?}");
                        obj.imp().image_loading.set(false);
                    }
                }
            }
        ));
    }

    /// Fades the thumbnail out over the full-resolution photo.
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

    /// Connects the click gesture to open the media viewer.
    fn connect_open_viewer_handler(&self) {
        self.replace_click_handler(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| {
                obj.open_viewer();
            }
        ));
    }

    /// Sets the maximum height of the media shown by this tile.
    pub(crate) fn set_max_height(&self, max_height: i32) {
        let imp = self.imp();
        imp.picture.set_max_height(max_height);
        imp.thumbnail.set_max_height(max_height);
    }

    /// Sets the callback called when the user opens the media.
    pub(crate) fn set_on_open_callback<F: Fn() + 'static>(&self, callback: F) {
        self.imp().open_callback.replace(Some(Rc::new(callback)));
    }

    /// Clears the callback called when the user opens the media.
    pub(crate) fn clear_on_open_callback(&self) {
        self.imp().open_callback.replace(None);
    }

    /// Builds the viewer item of the photo of this tile.
    ///
    /// The viewer shows the full-resolution version of the photo, which may
    /// still have to be downloaded.
    pub(crate) fn viewer_item(&self) -> Option<ViewerItem> {
        let imp = self.imp();

        let photo = imp.photo.borrow().clone()?;
        let photo_size = photo.sizes.last()?.clone();

        Some(ViewerItem::Photo {
            file: photo_size.photo,
            placeholder: imp.thumbnail.preview_texture(),
        })
    }

    /// Invokes the callback that opens the media viewer.
    fn open_viewer(&self) {
        let Some(callback) = self.imp().open_callback.borrow().clone() else {
            return;
        };
        callback();
    }

    /// Replaces the click gesture handler of the media preview.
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
}
