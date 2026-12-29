use std::cell::Cell;
use std::cell::RefCell;

use gtk::cairo;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

const WIDGET_SIZE: i32 = 20;
const TAU: f64 = 2.0 * std::f64::consts::PI;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct StorageCategoryDot {
        pub(super) active: Cell<bool>,
        pub(super) color: RefCell<Option<gdk::RGBA>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StorageCategoryDot {
        const NAME: &'static str = "PaplStorageCategoryDot";
        type Type = super::StorageCategoryDot;
        type ParentType = gtk::DrawingArea;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("storagecategorydot");
        }
    }

    impl ObjectImpl for StorageCategoryDot {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();
            obj.set_content_width(WIDGET_SIZE);
            obj.set_content_height(WIDGET_SIZE);
            obj.set_halign(gtk::Align::Center);
            obj.set_valign(gtk::Align::Center);
            obj.set_can_target(false);
            obj.set_draw_func(draw);
        }
    }

    impl WidgetImpl for StorageCategoryDot {}
    impl gtk::subclass::drawing_area::DrawingAreaImpl for StorageCategoryDot {}
}

glib::wrapper! {
    pub(crate) struct StorageCategoryDot(ObjectSubclass<imp::StorageCategoryDot>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl StorageCategoryDot {
    pub(crate) fn new(active: bool, color: gdk::RGBA) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().active.set(active);
        obj.set_color(color);
        obj
    }

    pub(crate) fn set_active(&self, active: bool) {
        if self.imp().active.replace(active) != active {
            self.queue_draw();
        }
    }

    pub(crate) fn set_color(&self, color: gdk::RGBA) {
        self.imp().color.replace(Some(color));
        self.queue_draw();
    }
}

fn draw(area: &gtk::DrawingArea, cr: &cairo::Context, width: i32, height: i32) {
    let dot = area.downcast_ref::<StorageCategoryDot>().unwrap();
    let width = f64::from(width);
    let height = f64::from(height);
    let side = width.min(height);

    if side <= 0.0 {
        return;
    }

    let active = dot.imp().active.get();
    let sensitive = area.is_sensitive();
    let color = dot
        .imp()
        .color
        .borrow()
        .unwrap_or_else(|| gdk::RGBA::new(0.5, 0.5, 0.5, 1.0));
    let alpha = (if active { 1.0 } else { 0.42 }) * if sensitive { 1.0 } else { 0.45 };

    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        alpha,
    );
    cr.arc(width / 2.0, height / 2.0, side / 2.0 - 1.0, 0.0, TAU);
    let _ = cr.fill();
}
