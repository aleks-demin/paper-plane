use std::cell::Cell;
use std::cell::RefCell;
use std::time::Duration;
use std::time::Instant;

use gtk::gdk;
use gtk::glib;
use gtk::glib::clone;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

const BLUR_RADIUS: f64 = 12.0;
const REVEAL_DURATION: f32 = 0.35;
const REVEAL_TICK_MS: u64 = 16;

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct SpoilerOverlay {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) progress: Cell<f32>,
        pub(super) point: Cell<(f32, f32)>,
        pub(super) animating: Cell<bool>,
        pub(super) generation: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SpoilerOverlay {
        const NAME: &'static str = "PaplSpoilerOverlay";
        type Type = super::SpoilerOverlay;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for SpoilerOverlay {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            // Start revealed so that widgets without a spoiler render normally.
            self.progress.set(1.0);

            let gesture = gtk::GestureClick::builder()
                .button(1)
                .propagation_phase(gtk::PropagationPhase::Capture)
                .build();
            gesture.connect_pressed(clone!(
                #[weak]
                obj,
                move |gesture, _n_press, x, y| {
                    if obj.start_reveal(x, y) {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            ));
            obj.add_controller(gesture);
        }

        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SpoilerOverlay {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let progress = obj.imp().progress.get();

            if progress >= 1.0 {
                self.parent_snapshot(snapshot);
                return;
            }

            if progress <= 0.0 {
                snapshot.push_blur(BLUR_RADIUS);
                self.parent_snapshot(snapshot);
                snapshot.pop();
                return;
            }

            let bounds = graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32);

            // Crisp child inside the expanding reveal circle.
            snapshot.push_mask(gsk::MaskMode::Alpha);
            append_reveal_gradient(snapshot, &bounds, obj.imp().point.get(), progress);
            snapshot.pop();
            self.parent_snapshot(snapshot);
            snapshot.pop();

            // Blurred child outside the reveal circle.
            snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
            append_reveal_gradient(snapshot, &bounds, obj.imp().point.get(), progress);
            snapshot.pop();
            snapshot.push_blur(BLUR_RADIUS);
            self.parent_snapshot(snapshot);
            snapshot.pop();
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub(crate) struct SpoilerOverlay(ObjectSubclass<imp::SpoilerOverlay>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SpoilerOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl SpoilerOverlay {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn set_child(&self, child: &impl IsA<gtk::Widget>) {
        self.clear_child();
        let child = child.clone().upcast::<gtk::Widget>();
        child.set_parent(self);
        self.imp().child.replace(Some(child));
    }

    pub(crate) fn clear_child(&self) {
        if let Some(child) = self.imp().child.borrow_mut().take() {
            child.unparent();
        }
    }

    /// Sets whether the child is hidden behind the blur overlay.
    pub(crate) fn set_hidden(&self, hidden: bool) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get() + 1);
        imp.animating.set(false);
        imp.progress.set(if hidden { 0.0 } else { 1.0 });
        self.queue_draw();
    }

    fn start_reveal(&self, x: f64, y: f64) -> bool {
        let imp = self.imp();
        if imp.progress.get() >= 1.0 {
            return false;
        }
        if imp.animating.get() {
            return true;
        }

        imp.animating.set(true);
        imp.generation.set(imp.generation.get() + 1);
        imp.progress.set(0.0);
        imp.point.set((x as f32, y as f32));
        self.queue_draw();

        let generation = imp.generation.get();
        let weak = self.downgrade();
        let start = Instant::now();

        glib::timeout_add_local(Duration::from_millis(REVEAL_TICK_MS), move || {
            let Some(obj) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let imp = obj.imp();
            if imp.generation.get() != generation {
                return glib::ControlFlow::Break;
            }

            let progress = (start.elapsed().as_secs_f32() / REVEAL_DURATION).min(1.0);
            imp.progress.set(progress);
            if progress >= 1.0 {
                imp.animating.set(false);
                obj.queue_draw();
                glib::ControlFlow::Break
            } else {
                obj.queue_draw();
                glib::ControlFlow::Continue
            }
        });

        true
    }
}

fn append_reveal_gradient(
    snapshot: &gtk::Snapshot,
    bounds: &graphene::Rect,
    point: (f32, f32),
    progress: f32,
) {
    let max_distance = [
        (bounds.x(), bounds.y()),
        (bounds.x() + bounds.width(), bounds.y()),
        (bounds.x(), bounds.y() + bounds.height()),
        (bounds.x() + bounds.width(), bounds.y() + bounds.height()),
    ]
    .into_iter()
    .map(|(x, y)| (x - point.0).hypot(y - point.1))
    .fold(1.0f32, f32::max);

    let opaque = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
    let transparent = gdk::RGBA::new(1.0, 1.0, 1.0, 0.0);
    let fade_end = (progress + 0.2).min(1.0);

    snapshot.append_radial_gradient(
        bounds,
        &graphene::Point::new(point.0, point.1),
        max_distance,
        max_distance,
        0.0,
        1.0,
        &[
            gsk::ColorStop::new(0.0, opaque),
            gsk::ColorStop::new(progress, opaque),
            gsk::ColorStop::new(fade_end, transparent),
            gsk::ColorStop::new(1.0, transparent),
        ],
    );
}
