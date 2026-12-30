use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// The blur radius applied to low-resolution previews.
const BLUR_RADIUS: f64 = 24.0;
/// The blur radius applied to a decorative backdrop.
const BACKDROP_BLUR_RADIUS: f64 = 32.0;
/// The backdrop and blurred previews are slightly enlarged before blurring,
/// so that the blur does not fade to transparent at the edges.
const BLUR_OVERSCAN: f32 = 1.15;

/// A picture that can render its paintable with a blur and, optionally, over a
/// blurred backdrop that fills the widget.
///
/// The CSS node is named `picture`, so that existing styles targeting pictures
/// apply to it as well.
mod imp {
    use super::*;

    pub(crate) struct BlurredPicture {
        pub(super) paintable: RefCell<Option<gdk::Paintable>>,
        pub(super) backdrop: RefCell<Option<gdk::Paintable>>,
        pub(super) content_fit: Cell<gtk::ContentFit>,
        pub(super) blurred: Cell<bool>,
        pub(super) blur_overscan: Cell<bool>,
        pub(super) target_aspect_ratio: Cell<f64>,
    }

    impl Default for BlurredPicture {
        fn default() -> Self {
            Self {
                paintable: RefCell::default(),
                backdrop: RefCell::default(),
                content_fit: Cell::new(gtk::ContentFit::Cover),
                blurred: Cell::new(false),
                blur_overscan: Cell::new(true),
                target_aspect_ratio: Cell::new(0.0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BlurredPicture {
        const NAME: &'static str = "PaplBlurredPicture";
        type Type = super::BlurredPicture;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("picture");
        }
    }

    impl ObjectImpl for BlurredPicture {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gdk::Paintable>("paintable")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<gdk::Paintable>("backdrop")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("blurred")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecEnum::builder_with_default(
                        "content-fit",
                        gtk::ContentFit::Cover,
                    )
                    .explicit_notify()
                    .build(),
                    glib::ParamSpecBoolean::builder("blur-overscan")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "paintable" => {
                    obj.set_paintable(value.get::<Option<&gdk::Paintable>>().unwrap());
                }
                "backdrop" => {
                    obj.set_backdrop(value.get::<Option<&gdk::Paintable>>().unwrap());
                }
                "blurred" => obj.set_blurred(value.get().unwrap()),
                "content-fit" => obj.set_content_fit(value.get().unwrap()),
                "blur-overscan" => obj.set_blur_overscan(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "paintable" => obj.paintable().to_value(),
                "backdrop" => obj.backdrop().to_value(),
                "blurred" => obj.blurred().to_value(),
                "content-fit" => obj.content_fit().to_value(),
                "blur-overscan" => obj.blur_overscan().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            self.obj().set_overflow(gtk::Overflow::Hidden);
        }
    }

    impl WidgetImpl for BlurredPicture {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let paintable = self.paintable.borrow();
            let natural = match orientation {
                gtk::Orientation::Horizontal => paintable
                    .as_ref()
                    .map_or(0, gdk::Paintable::intrinsic_width),
                _ => paintable
                    .as_ref()
                    .map_or(0, gdk::Paintable::intrinsic_height),
            }
            .max(0);

            (0, natural, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let width = obj.width() as f32;
            let height = obj.height() as f32;

            if width <= 0.0 || height <= 0.0 {
                return;
            }

            let bounds = graphene::Rect::new(0.0, 0.0, width, height);
            let imp = obj.imp();

            let backdrop = imp.backdrop.borrow().clone();
            if let Some(backdrop) = backdrop.as_ref() {
                draw_paintable(
                    snapshot,
                    backdrop,
                    &bounds,
                    gtk::ContentFit::Cover,
                    Some(BACKDROP_BLUR_RADIUS),
                    true,
                    None,
                );
            }

            let paintable = imp.paintable.borrow().clone();
            if let Some(paintable) = paintable.as_ref() {
                let blur_radius = imp.blurred.get().then_some(BLUR_RADIUS);
                let target_aspect_ratio = imp.target_aspect_ratio.get();
                draw_paintable(
                    snapshot,
                    paintable,
                    &bounds,
                    imp.content_fit.get(),
                    blur_radius,
                    imp.blur_overscan.get(),
                    (target_aspect_ratio > 0.0).then_some(target_aspect_ratio),
                );
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct BlurredPicture(ObjectSubclass<imp::BlurredPicture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for BlurredPicture {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl BlurredPicture {
    pub(crate) fn paintable(&self) -> Option<gdk::Paintable> {
        self.imp().paintable.borrow().clone()
    }

    pub(crate) fn set_paintable(&self, paintable: Option<&impl IsA<gdk::Paintable>>) {
        let paintable = paintable.map(|p| p.upcast_ref::<gdk::Paintable>().clone());
        let imp = self.imp();

        if *imp.paintable.borrow() == paintable {
            return;
        }

        *imp.paintable.borrow_mut() = paintable;
        self.queue_draw();
        self.notify("paintable");
    }

    pub(crate) fn backdrop(&self) -> Option<gdk::Paintable> {
        self.imp().backdrop.borrow().clone()
    }

    pub(crate) fn set_backdrop(&self, backdrop: Option<&impl IsA<gdk::Paintable>>) {
        let backdrop = backdrop.map(|p| p.upcast_ref::<gdk::Paintable>().clone());
        let imp = self.imp();

        if *imp.backdrop.borrow() == backdrop {
            return;
        }

        *imp.backdrop.borrow_mut() = backdrop;
        self.queue_draw();
        self.notify("backdrop");
    }

    pub(crate) fn content_fit(&self) -> gtk::ContentFit {
        self.imp().content_fit.get()
    }

    pub(crate) fn set_content_fit(&self, content_fit: gtk::ContentFit) {
        let imp = self.imp();

        if imp.content_fit.get() == content_fit {
            return;
        }

        imp.content_fit.set(content_fit);
        self.queue_draw();
        self.notify("content-fit");
    }

    pub(crate) fn blurred(&self) -> bool {
        self.imp().blurred.get()
    }

    pub(crate) fn set_blurred(&self, blurred: bool) {
        let imp = self.imp();

        if imp.blurred.get() == blurred {
            return;
        }

        imp.blurred.set(blurred);
        self.queue_draw();
        self.notify("blurred");
    }

    /// Sets the aspect ratio the picture should be drawn with, or `0.0` to
    /// use the intrinsic ratio of the paintable.
    pub(crate) fn set_target_aspect_ratio(&self, aspect_ratio: f64) {
        let imp = self.imp();

        if imp.target_aspect_ratio.get() == aspect_ratio {
            return;
        }

        imp.target_aspect_ratio.set(aspect_ratio);
        self.queue_draw();
    }

    pub(crate) fn blur_overscan(&self) -> bool {
        self.imp().blur_overscan.get()
    }

    /// Sets whether the blurred image is enlarged beyond its content bounds
    /// to avoid transparent edges at the cost of changing its visible size.
    pub(crate) fn set_blur_overscan(&self, blur_overscan: bool) {
        let imp = self.imp();

        if imp.blur_overscan.get() == blur_overscan {
            return;
        }

        imp.blur_overscan.set(blur_overscan);
        self.queue_draw();
        self.notify("blur-overscan");
    }

    /// Loads the picture from the given file, showing it sharp.
    pub(crate) fn set_filename(&self, filename: Option<&str>) {
        let texture = filename.and_then(|path| match gdk::Texture::from_filename(path) {
            Ok(texture) => Some(texture),
            Err(err) => {
                log::warn!("Error loading a picture: {err:?}");
                None
            }
        });

        self.set_paintable(texture.as_ref());
        self.set_blurred(false);
    }
}

/// Draws the paintable with the given content fit, optionally blurred.
fn draw_paintable(
    snapshot: &gtk::Snapshot,
    paintable: &gdk::Paintable,
    bounds: &graphene::Rect,
    content_fit: gtk::ContentFit,
    blur_radius: Option<f64>,
    blur_overscan: bool,
    target_aspect_ratio: Option<f64>,
) {
    let width = bounds.width();
    let height = bounds.height();
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    let intrinsic_ratio = target_aspect_ratio
        .map(|ratio| ratio as f32)
        .unwrap_or_else(|| paintable.intrinsic_aspect_ratio() as f32);
    let ratio = if intrinsic_ratio.is_finite() && intrinsic_ratio > 0.0 {
        intrinsic_ratio
    } else {
        width / height
    };
    let widget_ratio = width / height;

    let (mut draw_width, mut draw_height) = match content_fit {
        gtk::ContentFit::Contain => {
            if widget_ratio > ratio {
                (height * ratio, height)
            } else {
                (width, width / ratio)
            }
        }
        _ => {
            if widget_ratio > ratio {
                (width, width / ratio)
            } else {
                (height * ratio, height)
            }
        }
    };

    if blur_radius.is_some() && blur_overscan {
        draw_width *= BLUR_OVERSCAN;
        draw_height *= BLUR_OVERSCAN;
    }

    let x = (width - draw_width) / 2.0;
    let y = (height - draw_height) / 2.0;

    // `BlurredPicture` clips its snapshot to its own bounds via `overflow:
    // hidden`, so no explicit clip is needed here.
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x, y));

    if let Some(radius) = blur_radius {
        snapshot.push_blur(radius);
    }

    paintable.snapshot(snapshot, draw_width as f64, draw_height as f64);

    if blur_radius.is_some() {
        snapshot.pop();
    }
    snapshot.restore();
}
