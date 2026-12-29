use std::cell::RefCell;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

const TAU: f64 = 2.0 * std::f64::consts::PI;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct StorageDonut {
        pub(crate) slices: RefCell<Vec<(f64, gdk::RGBA)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StorageDonut {
        const NAME: &'static str = "PaplStorageDonut";
        type Type = super::StorageDonut;
        type ParentType = gtk::DrawingArea;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("storagedonut");
        }
    }

    impl ObjectImpl for StorageDonut {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();
            obj.set_content_width(208);
            obj.set_content_height(208);
            obj.set_halign(gtk::Align::Center);
            obj.set_valign(gtk::Align::Center);
            obj.set_draw_func(draw);
        }
    }

    impl WidgetImpl for StorageDonut {}
    impl gtk::subclass::drawing_area::DrawingAreaImpl for StorageDonut {}
}

glib::wrapper! {
    pub(crate) struct StorageDonut(ObjectSubclass<imp::StorageDonut>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for StorageDonut {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl StorageDonut {
    /// Sets the visible slices. Fractions are normalized by the caller and are
    /// expected to sum to `1.0`.
    pub(crate) fn set_slices(&self, slices: impl IntoIterator<Item = (f64, gdk::RGBA)>) {
        self.imp()
            .slices
            .replace(slices.into_iter().collect::<Vec<_>>());
        self.queue_draw();
    }
}

fn draw(area: &gtk::DrawingArea, cr: &gtk::cairo::Context, width: i32, height: i32) {
    let width = f64::from(width);
    let height = f64::from(height);
    let side = width.min(height);

    if side <= 0.0 {
        return;
    }

    let center_x = width / 2.0;
    let center_y = height / 2.0;
    let thickness = (side * 0.145).clamp(18.0, 30.0);
    let radius = (side - thickness) / 2.0 - 4.0;

    cr.set_line_width(thickness);
    cr.set_line_cap(gtk::cairo::LineCap::Butt);

    // Empty track shown behind the slices.
    let foreground = area.color();
    cr.set_source_rgba(
        f64::from(foreground.red()),
        f64::from(foreground.green()),
        f64::from(foreground.blue()),
        0.12,
    );
    cr.arc(center_x, center_y, radius, 0.0, TAU);
    let _ = cr.stroke();

    let donut = area.downcast_ref::<StorageDonut>().unwrap();
    let slices = donut.imp().slices.borrow();
    let total_fraction: f64 = slices.iter().map(|(fraction, _)| fraction.max(0.0)).sum();

    if total_fraction <= 0.0 {
        return;
    }

    let mut start = -std::f64::consts::FRAC_PI_2;
    for (fraction, color) in slices.iter() {
        let fraction = fraction.max(0.0) / total_fraction;

        if fraction <= 0.0 {
            continue;
        }

        let natural_end = start + fraction * TAU;
        let mut end = natural_end;

        // A tiny overlap avoids antialiasing seams between adjacent slices
        // without noticeably changing their sizes.
        if fraction < 1.0 {
            end += 0.002;
        }

        cr.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            f64::from(color.alpha()),
        );
        cr.arc(center_x, center_y, radius, start, end);
        let _ = cr.stroke();

        start = natural_end;
    }
}
