use std::cell::Cell;
use std::cell::RefCell;

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// How an image should fit into the circular avatar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AvatarImageFit {
    #[default]
    Cover,
    Contain,
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct AvatarImage {
        pub(super) texture: RefCell<Option<gdk::Texture>>,
        pub(super) background: RefCell<Option<gdk::RGBA>>,
        pub(super) scale: Cell<f32>,
        pub(super) fit: Cell<AvatarImageFit>,
        pub(super) size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AvatarImage {
        const NAME: &'static str = "PaplAvatarImage";
        type Type = super::AvatarImage;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for AvatarImage {
        fn constructed(&self) {
            self.parent_constructed();
            self.scale.set(1.0);
            self.fit.set(super::AvatarImageFit::Cover);
        }
    }

    impl WidgetImpl for AvatarImage {
        fn measure(
            &self,
            _orientation: gtk::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let size = self.size.get().max(0);
            (size, size, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let width = self.obj().width() as f32;
            let height = self.obj().height() as f32;
            let side = width.min(height);

            if side <= 0.0 {
                return;
            }

            let x = (width - side) / 2.0;
            let y = (height - side) / 2.0;
            let rect = graphene::Rect::new(x, y, side, side);
            let rounded_clip = gsk::RoundedRect::from_rect(rect, side / 2.0);

            snapshot.push_rounded_clip(&rounded_clip);

            if let Some(background) = self.background.borrow().as_ref() {
                snapshot.append_color(background, &rect);
            }

            if let Some(texture) = self.texture.borrow().as_ref() {
                let texture_width = texture.width() as f32;
                let texture_height = texture.height() as f32;

                if texture_width > 0.0 && texture_height > 0.0 {
                    let box_size = side * self.scale.get().clamp(0.0, 1.0);
                    let scale_x = box_size / texture_width;
                    let scale_y = box_size / texture_height;

                    let scale = match self.fit.get() {
                        AvatarImageFit::Cover => scale_x.max(scale_y),
                        AvatarImageFit::Contain => scale_x.min(scale_y),
                    };

                    let image_width = texture_width * scale;
                    let image_height = texture_height * scale;
                    let image_rect = graphene::Rect::new(
                        x + (side - image_width) / 2.0,
                        y + (side - image_height) / 2.0,
                        image_width,
                        image_height,
                    );

                    snapshot.append_scaled_texture(
                        texture,
                        gsk::ScalingFilter::Trilinear,
                        &image_rect,
                    );
                }
            }

            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub(crate) struct AvatarImage(ObjectSubclass<imp::AvatarImage>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AvatarImage {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AvatarImage {
    pub(crate) fn set_content(
        &self,
        texture: &gdk::Texture,
        background: Option<gdk::RGBA>,
        scale: f32,
        fit: AvatarImageFit,
    ) {
        self.imp().texture.replace(Some(texture.clone()));
        self.imp().background.replace(background);
        self.imp().scale.set(scale);
        self.imp().fit.set(fit);
        self.queue_draw();
    }

    pub(crate) fn set_size(&self, size: i32) {
        if self.imp().size.replace(size) != size {
            self.queue_resize();
        }
    }

    pub(crate) fn clear(&self) {
        self.imp().texture.replace(None);
        self.imp().background.replace(None);
        self.queue_draw();
    }
}