use std::cell::Cell;
use std::cell::RefCell;
use std::sync::LazyLock;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// The minimum and maximum zoom relative to the fit-to-window size.
const MIN_FIT_ZOOM: f64 = 1.0;
const MAX_ACTUAL_SCALE: f64 = 8.0;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ZoomablePicture {
        pub(super) texture: RefCell<Option<gdk::Texture>>,
        /// Zoom relative to the fit-to-window size, with 1.0 meaning fit.
        pub(super) zoom: Cell<f64>,
        /// Number of 90 degree clockwise rotations, modulo 4.
        pub(super) rotation: Cell<u32>,
        /// Pan offset from the center of the widget, in widget pixels.
        pub(super) offset_x: Cell<f64>,
        pub(super) offset_y: Cell<f64>,
        /// The pan offset when the current drag started.
        pub(super) drag_origin: Cell<(f64, f64)>,
        /// The zoom when the current pinch gesture started.
        pub(super) pinch_origin_zoom: Cell<f64>,
        /// The last pointer position seen over the widget, in widget pixels.
        pub(super) pointer: Cell<(f64, f64)>,
        pub(super) last_size: Cell<(i32, i32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ZoomablePicture {
        const NAME: &'static str = "PaplZoomablePicture";
        type Type = super::ZoomablePicture;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("zoomablepicture");
        }
    }

    impl ObjectImpl for ZoomablePicture {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: LazyLock<Vec<glib::subclass::Signal>> = LazyLock::new(|| {
                vec![glib::subclass::Signal::builder("zoom-changed")
                    .param_types([f64::static_type()])
                    .build()]
            });
            SIGNALS.as_ref()
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.set_overflow(gtk::Overflow::Hidden);

            let drag = gtk::GestureDrag::new();
            drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            drag.connect_drag_begin(clone!(
                #[weak]
                obj,
                move |gesture, _, _| {
                    let imp = obj.imp();
                    if imp.zoom.get() > MIN_FIT_ZOOM + 0.001 {
                        imp.drag_origin
                            .set((imp.offset_x.get(), imp.offset_y.get()));
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    } else {
                        gesture.set_state(gtk::EventSequenceState::Denied);
                    }
                }
            ));
            drag.connect_drag_update(clone!(
                #[weak]
                obj,
                move |_, dx, dy| {
                    let imp = obj.imp();
                    if imp.zoom.get() <= MIN_FIT_ZOOM + 0.001 {
                        return;
                    }
                    let (origin_x, origin_y) = imp.drag_origin.get();
                    imp.offset_x.set(origin_x + dx);
                    imp.offset_y.set(origin_y + dy);
                    imp.clamp_offsets();
                    obj.queue_draw();
                }
            ));
            obj.add_controller(drag);

            let zoom = gtk::GestureZoom::new();
            zoom.connect_begin(clone!(
                #[weak]
                obj,
                move |_, _| {
                    obj.imp().pinch_origin_zoom.set(obj.imp().zoom.get());
                }
            ));
            zoom.connect_scale_changed(clone!(
                #[weak]
                obj,
                move |gesture, scale| {
                    let center = gesture
                        .bounding_box_center()
                        .unwrap_or((obj.width() as f64 / 2.0, obj.height() as f64 / 2.0));
                    let target = (obj.imp().pinch_origin_zoom.get() * scale).max(MIN_FIT_ZOOM);
                    obj.set_zoom_at(target, center.0, center.1);
                }
            ));
            obj.add_controller(zoom);

            let motion = gtk::EventControllerMotion::new();
            motion.connect_motion(clone!(
                #[weak]
                obj,
                move |_, x, y| {
                    obj.imp().pointer.set((x, y));
                }
            ));
            obj.add_controller(motion);

            let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
            scroll.connect_scroll(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |controller, _, dy| {
                    if !controller
                        .current_event_state()
                        .contains(gdk::ModifierType::CONTROL_MASK)
                    {
                        return glib::Propagation::Proceed;
                    }

                    let (px, py) = obj.imp().pointer.get();
                    if dy < 0.0 {
                        obj.zoom_by_at(1.2, px, py);
                    } else if dy > 0.0 {
                        obj.zoom_by_at(1.0 / 1.2, px, py);
                    }

                    glib::Propagation::Stop
                }
            ));
            obj.add_controller(scroll);
        }
    }

    impl WidgetImpl for ZoomablePicture {
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            if self.last_size.replace((width, height)) != (width, height) {
                self.clamp_offsets();
                self.obj().emit_zoom_changed();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let width = obj.width() as f32;
            let height = obj.height() as f32;
            if width <= 0.0 || height <= 0.0 {
                return;
            }

            let texture = self.texture.borrow();
            let Some(texture) = texture.as_ref() else {
                return;
            };

            let tw = texture.intrinsic_width() as f32;
            let th = texture.intrinsic_height() as f32;
            if tw <= 0.0 || th <= 0.0 {
                return;
            }

            let bounds = graphene::Rect::new(0.0, 0.0, width, height);
            snapshot.push_clip(&bounds);

            let rotation = self.rotation.get() as f32 * 90.0;
            let rotated_w = if self.rotation.get() % 2 == 0 { tw } else { th };
            let rotated_h = if self.rotation.get() % 2 == 0 { th } else { tw };
            let fit_scale = (width / rotated_w).min(height / rotated_h);
            let total_scale = fit_scale * self.zoom.get() as f32;

            let center_x = width / 2.0 + self.offset_x.get() as f32;
            let center_y = height / 2.0 + self.offset_y.get() as f32;

            snapshot.translate(&graphene::Point::new(center_x, center_y));
            snapshot.rotate(rotation);
            snapshot.scale(total_scale, total_scale);
            snapshot.translate(&graphene::Point::new(-tw / 2.0, -th / 2.0));
            snapshot.append_texture(texture, &graphene::Rect::new(0.0, 0.0, tw, th));

            snapshot.pop();
        }
    }

    impl ZoomablePicture {
        /// The scale at which the image exactly fits the widget.
        pub(super) fn fit_scale(&self) -> f64 {
            let obj = self.obj();
            let width = obj.width() as f64;
            let height = obj.height() as f64;
            let Some(texture) = self.texture.borrow().clone() else {
                return 1.0;
            };
            let tw = texture.intrinsic_width() as f64;
            let th = texture.intrinsic_height() as f64;
            if tw <= 0.0 || th <= 0.0 || width <= 0.0 || height <= 0.0 {
                return 1.0;
            }
            let rotated_w = if self.rotation.get() % 2 == 0 { tw } else { th };
            let rotated_h = if self.rotation.get() % 2 == 0 { th } else { tw };
            (width / rotated_w).min(height / rotated_h)
        }

        /// The maximum zoom relative to fit, capped to a sane actual scale.
        pub(super) fn max_zoom(&self) -> f64 {
            let fit = self.fit_scale();
            if fit <= 0.0 {
                MIN_FIT_ZOOM
            } else {
                (MAX_ACTUAL_SCALE / fit).max(MIN_FIT_ZOOM)
            }
        }

        pub(super) fn clamp_offsets(&self) {
            let obj = self.obj();
            let width = obj.width() as f64;
            let height = obj.height() as f64;
            let Some(texture) = self.texture.borrow().clone() else {
                self.offset_x.set(0.0);
                self.offset_y.set(0.0);
                return;
            };
            let tw = texture.intrinsic_width() as f64;
            let th = texture.intrinsic_height() as f64;
            let rotated_w = if self.rotation.get() % 2 == 0 { tw } else { th };
            let rotated_h = if self.rotation.get() % 2 == 0 { th } else { tw };
            let fit = (width / rotated_w).min(height / rotated_h);
            let total = fit * self.zoom.get();
            let max_x = ((rotated_w * total - width) / 2.0).max(0.0);
            let max_y = ((rotated_h * total - height) / 2.0).max(0.0);
            self.offset_x.set(self.offset_x.get().clamp(-max_x, max_x));
            self.offset_y.set(self.offset_y.get().clamp(-max_y, max_y));
        }
    }
}

glib::wrapper! {
    pub(crate) struct ZoomablePicture(ObjectSubclass<imp::ZoomablePicture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ZoomablePicture {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ZoomablePicture {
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

    fn emit_zoom_changed(&self) {
        self.emit_by_name::<()>("zoom-changed", &[&self.percentage()]);
    }

    /// Sets the texture shown by this widget, or clears it.
    pub(crate) fn set_texture(&self, texture: Option<&gdk::Texture>) {
        let imp = self.imp();
        *imp.texture.borrow_mut() = texture.cloned();
        imp.zoom.set(MIN_FIT_ZOOM);
        imp.rotation.set(0);
        imp.offset_x.set(0.0);
        imp.offset_y.set(0.0);
        self.queue_draw();
        self.emit_zoom_changed();
    }

    pub(crate) fn clear(&self) {
        self.set_texture(None);
    }

    pub(crate) fn has_texture(&self) -> bool {
        self.imp().texture.borrow().is_some()
    }

    /// The current zoom as an actual pixel percentage, e.g. 100% is 1:1.
    pub(crate) fn percentage(&self) -> f64 {
        self.imp().fit_scale() * self.imp().zoom.get() * 100.0
    }

    fn zoom_by_at(&self, factor: f64, px: f64, py: f64) {
        let imp = self.imp();
        self.set_zoom_at(imp.zoom.get() * factor, px, py);
    }

    fn set_zoom_at(&self, target: f64, px: f64, py: f64) {
        let imp = self.imp();
        let old = imp.zoom.get();
        let new = target.clamp(MIN_FIT_ZOOM, imp.max_zoom());
        if (new - old).abs() < 0.0001 {
            return;
        }

        let ratio = new / old;
        let width = self.width() as f64;
        let height = self.height() as f64;
        let old_center_x = width / 2.0 + imp.offset_x.get();
        let old_center_y = height / 2.0 + imp.offset_y.get();
        let new_center_x = px - ratio * (px - old_center_x);
        let new_center_y = py - ratio * (py - old_center_y);

        imp.zoom.set(new);
        if new <= MIN_FIT_ZOOM + 0.001 {
            imp.offset_x.set(0.0);
            imp.offset_y.set(0.0);
        } else {
            imp.offset_x.set(new_center_x - width / 2.0);
            imp.offset_y.set(new_center_y - height / 2.0);
            imp.clamp_offsets();
        }

        self.queue_draw();
        self.emit_zoom_changed();
    }

    pub(crate) fn zoom_in(&self) {
        let cx = self.width() as f64 / 2.0;
        let cy = self.height() as f64 / 2.0;
        self.zoom_by_at(1.25, cx, cy);
    }

    pub(crate) fn zoom_out(&self) {
        let cx = self.width() as f64 / 2.0;
        let cy = self.height() as f64 / 2.0;
        self.zoom_by_at(1.0 / 1.25, cx, cy);
    }

    pub(crate) fn reset_zoom(&self) {
        let imp = self.imp();
        imp.zoom.set(MIN_FIT_ZOOM);
        imp.offset_x.set(0.0);
        imp.offset_y.set(0.0);
        self.queue_draw();
        self.emit_zoom_changed();
    }

    pub(crate) fn rotate_clockwise(&self) {
        let imp = self.imp();
        imp.rotation.set((imp.rotation.get() + 1) % 4);
        imp.offset_x.set(0.0);
        imp.offset_y.set(0.0);
        imp.clamp_offsets();
        self.queue_draw();
        self.emit_zoom_changed();
    }

    /// Cycles between fit, 100% and 200% when the image is double-clicked.
    pub(crate) fn double_click_zoom(&self) {
        let imp = self.imp();
        let fit = imp.fit_scale();
        if fit <= 0.0 {
            return;
        }

        let actual = imp.zoom.get() * fit;
        let target_zoom = if (imp.zoom.get() - MIN_FIT_ZOOM).abs() < 0.02 {
            let hundred = 1.0 / fit;
            if hundred > MIN_FIT_ZOOM + 0.02 {
                hundred
            } else {
                2.0 / fit
            }
        } else if (actual - 1.0).abs() < 0.05 {
            2.0 / fit
        } else {
            MIN_FIT_ZOOM
        };

        let cx = self.width() as f64 / 2.0;
        let cy = self.height() as f64 / 2.0;
        self.set_zoom_at(target_zoom, cx, cy);
    }
}
