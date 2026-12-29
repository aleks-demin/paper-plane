use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::ui::LottieAnimation;
use crate::ui::WebmAnimation;
use crate::utils;

/// The data needed to display a sticker once its file is available.
#[derive(Clone)]
struct StickerBinding {
    looped: bool,
    format: tdlib::enums::StickerFormat,
    thumbnail: Option<tdlib::types::Thumbnail>,
    session: model::ClientStateSession,
}

impl std::fmt::Debug for StickerBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StickerBinding")
            .field("looped", &self.looped)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, glib::Properties)]
    #[properties(wrapper_type = super::Sticker)]
    pub(crate) struct Sticker {
        pub(super) file_id: Cell<i32>,
        pub(super) aspect_ratio: Cell<f64>,
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// The shared file model of the current sticker.
        pub(super) file: RefCell<Option<model::File>>,
        pub(super) file_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) binding: RefCell<Option<super::StickerBinding>>,
        /// Incremented whenever the sticker is replaced or its file becomes
        /// unavailable, to discard results of out-of-date asynchronous loads.
        pub(super) generation: Cell<u64>,

        #[property(get, set = Self::set_longer_side_size)]
        pub(super) longer_side_size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sticker {
        const NAME: &'static str = "PaplSticker";
        type Type = super::Sticker;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Sticker {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            Self::derived_set_property(self, id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            Self::derived_property(self, id, pspec)
        }

        fn dispose(&self) {
            if let Some(child) = self.child.replace(None) {
                child.unparent()
            }
        }
    }

    impl WidgetImpl for Sticker {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = self.longer_side_size.get();
            let aspect_ratio = self.aspect_ratio.get();

            let min_size = 1;

            let size = if let gtk::Orientation::Horizontal = orientation {
                if aspect_ratio >= 1.0 {
                    size
                } else {
                    (size as f64 * aspect_ratio) as i32
                }
            } else if aspect_ratio >= 1.0 {
                (size as f64 / aspect_ratio) as i32
            } else {
                size
            }
            .max(min_size);

            (size, size, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = &*self.child.borrow() {
                // GTK requires the child to be measured before it is
                // allocated, even if its size is fully determined by the
                // aspect ratio.
                child.measure(gtk::Orientation::Horizontal, -1);
                child.measure(gtk::Orientation::Vertical, -1);

                child.allocate(width, height, baseline, None);
            }
        }

        fn map(&self) {
            self.parent_map();

            self.obj().maybe_start_download();
        }
    }

    impl Sticker {
        fn set_longer_side_size(&self, size: i32) {
            self.longer_side_size.set(size);
            self.obj().queue_resize();
        }
    }
}

glib::wrapper! {
    pub(crate) struct Sticker(ObjectSubclass<imp::Sticker>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Sticker {
    /// Stops playback and drops the currently loaded sticker child.
    pub(crate) fn reset(&self) {
        let imp = self.imp();
        imp.file_id.set(0);
        imp.generation.set(imp.generation.get() + 1);
        self.disconnect_file();
        *imp.binding.borrow_mut() = None;
        self.set_child(None);
    }

    pub(crate) fn update_sticker(
        &self,
        sticker: tdlib::types::Sticker,
        looped: bool,
        session: model::ClientStateSession,
    ) {
        let imp = self.imp();

        let file_id = sticker.sticker.id;
        if self.imp().file_id.replace(file_id) == file_id {
            return;
        }

        // TODO: draw sticker outline with cairo
        self.disconnect_file();
        imp.generation.set(imp.generation.get() + 1);
        self.set_child(None);

        let aspect_ratio = sticker.width as f64 / sticker.height as f64;
        imp.aspect_ratio.set(aspect_ratio);

        let file = session.file(&sticker.sticker);
        let handler_id = file.connect_status_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.sync_sticker_from_file();
            }
        ));
        imp.file.replace(Some(file));
        imp.file_handler_id.replace(Some(handler_id));
        imp.binding.replace(Some(StickerBinding {
            looped,
            format: sticker.format,
            thumbnail: sticker.thumbnail,
            session,
        }));

        self.sync_sticker_from_file();
        if self.is_mapped() {
            self.maybe_start_download();
        }
    }

    fn disconnect_file(&self) {
        let imp = self.imp();
        if let Some(file) = imp.file.borrow_mut().take() {
            if let Some(handler_id) = imp.file_handler_id.borrow_mut().take() {
                file.disconnect(handler_id);
            }
        }
    }

    /// Updates the displayed sticker according to its shared file state.
    fn sync_sticker_from_file(&self) {
        let imp = self.imp();
        let Some(file) = imp.file.borrow().clone() else {
            return;
        };

        if file.status() == model::FileStatus::Downloaded {
            if imp.child.borrow().is_some() {
                return;
            }
            let Some(path) = file.path().map(|path| path.to_string()) else {
                return;
            };
            let Some(binding) = imp.binding.borrow().clone() else {
                return;
            };
            let generation = imp.generation.get();

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    obj.load_sticker(path, file.id(), generation, binding)
                        .await;
                }
            ));
        } else {
            imp.generation.set(imp.generation.get() + 1);
            self.set_child(None);
        }
    }

    /// Requests the download of the sticker when the widget is shown.
    fn maybe_start_download(&self) {
        if !self.is_mapped() {
            return;
        }

        let imp = self.imp();
        let Some(file) = imp.file.borrow().clone() else {
            return;
        };
        if file.status() != model::FileStatus::CanBeDownloaded {
            return;
        }
        let Some(session) = imp
            .binding
            .borrow()
            .as_ref()
            .map(|binding| binding.session.clone())
        else {
            return;
        };

        session.media_manager().download_file(file.id());
    }

    pub(crate) fn play_animation(&self) {
        if let Some(animation) = &*self.imp().child.borrow() {
            if let Some(animation) = animation.downcast_ref::<LottieAnimation>() {
                if !animation.is_playing() {
                    animation.play();
                }
            } else if let Some(animation) = animation.downcast_ref::<WebmAnimation>() {
                if !animation.is_playing() {
                    animation.replay();
                }
            }
        }
    }

    async fn load_sticker(
        &self,
        path: String,
        file_id: i32,
        generation: u64,
        binding: StickerBinding,
    ) {
        let looped = binding.looped;
        let widget: gtk::Widget = match binding.format {
            tdlib::enums::StickerFormat::Tgs => {
                let animation = LottieAnimation::from_filename(&path);
                animation.set_loop(looped);
                animation.use_cache(looped);
                animation.play();
                animation.upcast()
            }
            tdlib::enums::StickerFormat::Webm => {
                let animation = WebmAnimation::new(&path, looped);
                let thumbnail = binding.thumbnail.clone();
                let session = binding.session.clone();
                animation.connect_error(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.show_webm_fallback(file_id, thumbnail.clone(), session.clone())
                ));
                animation.upcast()
            }
            tdlib::enums::StickerFormat::Webp => {
                let result = gio::spawn_blocking(move || gdk::Texture::from_filename(&path))
                    .await
                    .unwrap();

                match result {
                    Ok(texture) => {
                        let picture = gtk::Picture::new();
                        picture.set_paintable(Some(&texture));
                        picture.upcast()
                    }
                    Err(e) => {
                        log::warn!("Error decoding a sticker: {e:?}");
                        return;
                    }
                }
            }
        };

        // Skip if widget was recycled or the file became unavailable.
        if self.imp().file_id.get() == file_id && self.imp().generation.get() == generation {
            self.set_child(Some(widget));
        }
    }

    /// Shows the thumbnail of a sticker whose animation failed to play.
    fn show_webm_fallback(
        &self,
        file_id: i32,
        thumbnail: Option<tdlib::types::Thumbnail>,
        session: model::ClientStateSession,
    ) {
        let Some(thumbnail) = thumbnail else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let path = match session.download_file(thumbnail.file.id).await {
                    Ok(file) => file.local.path,
                    Err(e) => {
                        log::warn!("Failed to download a sticker thumbnail: {e:?}");
                        return;
                    }
                };

                let result = gio::spawn_blocking(move || gdk::Texture::from_filename(&path))
                    .await
                    .unwrap();

                match result {
                    Ok(texture) => {
                        // Skip if widget was recycled by ListView
                        if obj.imp().file_id.get() == file_id {
                            let picture = gtk::Picture::new();
                            picture.set_paintable(Some(&texture));
                            obj.set_child(Some(picture.upcast()));
                        }
                    }
                    Err(e) => {
                        log::warn!("Error decoding a sticker thumbnail: {e:?}");
                    }
                }
            }
        ));
    }

    fn set_child(&self, child: Option<gtk::Widget>) {
        let imp = self.imp();

        if let Some(ref child) = child {
            child.set_parent(self);
        }

        if let Some(old) = imp.child.replace(child) {
            old.unparent()
        }
    }
}
