use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::time::Duration;
use std::time::Instant;

use gtk::gdk;
use gtk::glib;
use gtk::glib::clone;
use gtk::graphene;
use gtk::gsk;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::rich_text::PreviewText;
use crate::rich_text::SpoilerSpan;

const BLUR_RADIUS: f64 = 6.0;
const REVEAL_DURATION: f32 = 0.35;
const REVEAL_TICK_MS: u64 = 16;

#[derive(Clone, Debug)]
struct SpanState {
    span: SpoilerSpan,
    revealed: bool,
    reveal_progress: f32,
    reveal_point: (f32, f32),
}

#[derive(Clone, Copy, Debug)]
enum SegmentKind {
    Hidden,
    Animating { progress: f32, point: (f32, f32) },
}

struct Segment {
    rect: graphene::Rect,
    kind: SegmentKind,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct SpoilerLabel {
        pub(super) label: OnceCell<gtk::Label>,
        pub(super) spans: RefCell<Vec<SpanState>>,
        pub(super) interactive: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SpoilerLabel {
        const NAME: &'static str = "PaplSpoilerLabel";
        type Type = super::SpoilerLabel;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for SpoilerLabel {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            let label = gtk::Label::new(None);
            label.set_parent(&*obj);
            label.connect_notify_local(
                Some("label"),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| obj.queue_draw()
                ),
            );
            label.connect_notify_local(
                Some("attributes"),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| obj.queue_draw()
                ),
            );
            self.label.set(label).unwrap();

            let gesture = gtk::GestureClick::builder()
                .button(1)
                .propagation_phase(gtk::PropagationPhase::Capture)
                .build();
            gesture.connect_pressed(clone!(
                #[weak]
                obj,
                move |gesture, _n_press, x, y| {
                    if obj.reveal_at(x, y) {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            ));
            obj.add_controller(gesture);
        }

        fn dispose(&self) {
            if let Some(label) = self.label.get() {
                label.unparent();
            }
        }
    }

    impl WidgetImpl for SpoilerLabel {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().snapshot_spoilers(snapshot, |snapshot| {
                self.parent_snapshot(snapshot);
            });
        }
    }
}

glib::wrapper! {
    pub(crate) struct SpoilerLabel(ObjectSubclass<imp::SpoilerLabel>)
        @extends gtk::Widget;
}

impl SpoilerLabel {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn inner(&self) -> &gtk::Label {
        self.imp().label.get().unwrap()
    }

    pub(crate) fn set_interactive(&self, interactive: bool) {
        self.imp().interactive.set(interactive);
    }

    pub(crate) fn add_label_class(&self, class: &str) {
        self.inner().add_css_class(class);
    }

    pub(crate) fn remove_label_class(&self, class: &str) {
        self.inner().remove_css_class(class);
    }

    pub(crate) fn set_markup_with_spoilers(&self, markup: &str, spans: Vec<SpoilerSpan>) {
        let label = self.inner();
        label.set_use_markup(true);
        label.set_label(markup);
        self.set_spans(spans);
    }

    pub(crate) fn set_preview(&self, preview: &PreviewText) {
        let label = self.inner();
        label.set_use_markup(false);
        label.set_label(&preview.text);
        self.set_spans(preview.spoiler_spans.clone());
    }

    pub(crate) fn set_plain_text(&self, text: Option<&str>) {
        let label = self.inner();
        label.set_use_markup(false);
        label.set_label(text.unwrap_or_default());
        self.set_spans(Vec::new());
    }

    fn set_spans(&self, spans: Vec<SpoilerSpan>) {
        self.imp().spans.replace(
            spans
                .into_iter()
                .map(|span| SpanState {
                    span,
                    revealed: false,
                    reveal_progress: 0.0,
                    reveal_point: (0.0, 0.0),
                })
                .collect(),
        );
        self.queue_draw();
    }

    fn reveal_at(&self, x: f64, y: f64) -> bool {
        let imp = self.imp();
        if !imp.interactive.get() {
            return false;
        }

        let label = self.inner();
        let layout = label.layout();
        let (offset_x, offset_y) = label.layout_offsets();
        let scale = pango::SCALE as f64;
        let layout_x = ((x - offset_x as f64) * scale).round() as i32;
        let layout_y = ((y - offset_y as f64) * scale).round() as i32;
        let (inside, index, _) = layout.xy_to_index(layout_x, layout_y);
        if !inside {
            return false;
        }
        let index = index.max(0) as usize;

        let mut revealed_indices = Vec::new();
        for (span_index, state) in imp.spans.borrow_mut().iter_mut().enumerate() {
            if !state.revealed && index >= state.span.start && index < state.span.end {
                state.revealed = true;
                state.reveal_progress = 0.0;
                state.reveal_point = (x as f32, y as f32);
                revealed_indices.push(span_index);
            }
        }

        if revealed_indices.is_empty() {
            return false;
        }

        self.queue_draw();
        self.start_reveal_animation(revealed_indices);
        true
    }

    fn start_reveal_animation(&self, indices: Vec<usize>) {
        let weak = self.downgrade();
        let start = Instant::now();

        glib::timeout_add_local(Duration::from_millis(REVEAL_TICK_MS), move || {
            let Some(obj) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };

            let progress = (start.elapsed().as_secs_f32() / REVEAL_DURATION).min(1.0);
            let mut still_animating = false;
            {
                let mut spans = obj.imp().spans.borrow_mut();
                for index in &indices {
                    if let Some(state) = spans.get_mut(*index) {
                        if state.revealed && state.reveal_progress < 1.0 {
                            state.reveal_progress = progress;
                            if progress < 1.0 {
                                still_animating = true;
                            }
                        }
                    }
                }
            }

            obj.queue_draw();

            if still_animating {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    fn snapshot_spoilers(&self, snapshot: &gtk::Snapshot, draw_label: impl Fn(&gtk::Snapshot)) {
        let imp = self.imp();
        let spans = imp.spans.borrow();
        if spans
            .iter()
            .all(|state| state.revealed && state.reveal_progress >= 1.0)
        {
            draw_label(snapshot);
            return;
        }

        let label = self.inner();
        let layout = label.layout();
        let text = label.text();
        let text = text.as_str();
        let (offset_x, offset_y) = label.layout_offsets();
        let scale = pango::SCALE as f64;
        let widget_width = self.width() as f64;
        let widget_height = self.height() as f64;

        let mut segments = Vec::new();
        for state in spans.iter() {
            let kind = if !state.revealed {
                SegmentKind::Hidden
            } else if state.reveal_progress < 1.0 {
                SegmentKind::Animating {
                    progress: state.reveal_progress,
                    point: state.reveal_point,
                }
            } else {
                continue;
            };

            let start = state.span.start.min(text.len());
            let end = state.span.end.min(text.len());
            if start >= end {
                continue;
            }

            let mut line_segments: Vec<(f64, f64, f64, i32)> = Vec::new();
            for (rel, c) in text[start..end].char_indices() {
                if c == '\n' {
                    continue;
                }
                let byte_index = start + rel;
                let pos = layout.index_to_pos(byte_index as i32);
                if pos.width() <= 0 {
                    continue;
                }

                let x = pos.x() as f64 / scale + offset_x as f64;
                let y = pos.y() as f64 / scale + offset_y as f64;
                let width = pos.width() as f64 / scale;
                let height = pos.height() as f64 / scale;

                // Skip characters that are clipped away, for instance by
                // ellipsizing in single-line previews.
                if x + width <= 0.0
                    || x >= widget_width
                    || y + height <= 0.0
                    || y >= widget_height
                {
                    continue;
                }

                let right = x + width;

                if let Some(last) = line_segments.last_mut() {
                    if last.3 == pos.y() {
                        last.0 = last.0.min(x);
                        last.1 = last.1.max(right);
                        continue;
                    }
                }

                line_segments.push((x, right, height, pos.y()));
            }

            for (x0, x1, height, y_pango) in line_segments {
                if x1 <= x0 || height <= 0.0 {
                    continue;
                }

                let y = y_pango as f64 / scale + offset_y as f64;
                let pad_y = 1.0;
                segments.push(Segment {
                    rect: graphene::Rect::new(
                        x0 as f32,
                        (y - pad_y) as f32,
                        (x1 - x0) as f32,
                        (height + pad_y * 2.0) as f32,
                    ),
                    kind,
                });
            }
        }

        if segments.is_empty() {
            draw_label(snapshot);
            return;
        }

        let widget_bounds =
            graphene::Rect::new(0.0, 0.0, self.width() as f32, self.height() as f32);
        let opaque = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);

        // Draw crisp text everywhere except the spoiler segments.
        snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
        for segment in &segments {
            snapshot.append_color(&opaque, &segment.rect);
        }
        snapshot.pop();
        draw_label(snapshot);
        snapshot.pop();

        // During the reveal animation, show crisp text inside the expanding
        // circle around the click point.
        for segment in &segments {
            let SegmentKind::Animating { progress, point } = segment.kind else {
                continue;
            };
            if progress <= 0.0 {
                continue;
            }

            snapshot.push_mask(gsk::MaskMode::Alpha);
            snapshot.append_color(&opaque, &segment.rect);
            snapshot.pop();

            snapshot.push_mask(gsk::MaskMode::Alpha);
            append_reveal_gradient(snapshot, &widget_bounds, point, progress);
            snapshot.pop();

            draw_label(snapshot);

            snapshot.pop();
            snapshot.pop();
        }

        // Draw blurred text over fully hidden spoiler segments.
        if segments
            .iter()
            .any(|segment| matches!(segment.kind, SegmentKind::Hidden))
        {
            snapshot.push_mask(gsk::MaskMode::Alpha);
            for segment in &segments {
                if matches!(segment.kind, SegmentKind::Hidden) {
                    snapshot.append_color(&opaque, &segment.rect);
                }
            }
            snapshot.pop();

            snapshot.push_blur(BLUR_RADIUS);
            draw_label(snapshot);
            snapshot.pop();
            snapshot.pop();
        }

        // Draw blurred text over animating segments, but not inside the
        // expanding reveal circle.
        let animating_segments: Vec<&Segment> = segments
            .iter()
            .filter(|segment| matches!(segment.kind, SegmentKind::Animating { .. }))
            .collect();
        if !animating_segments.is_empty() {
            let has_reveal_circle = animating_segments.iter().any(|segment| {
                matches!(
                    segment.kind,
                    SegmentKind::Animating { progress, .. } if progress > 0.0
                )
            });

            snapshot.push_mask(gsk::MaskMode::Alpha);
            for segment in &animating_segments {
                snapshot.append_color(&opaque, &segment.rect);
            }
            snapshot.pop();

            if has_reveal_circle {
                snapshot.push_mask(gsk::MaskMode::InvertedAlpha);
                for segment in &animating_segments {
                    if let SegmentKind::Animating { progress, point } = segment.kind {
                        if progress > 0.0 {
                            append_reveal_gradient(snapshot, &widget_bounds, point, progress);
                        }
                    }
                }
                snapshot.pop();
            }

            snapshot.push_blur(BLUR_RADIUS);
            draw_label(snapshot);
            snapshot.pop();

            if has_reveal_circle {
                snapshot.pop();
            }
            snapshot.pop();
        }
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

impl Default for SpoilerLabel {
    fn default() -> Self {
        Self::new()
    }
}
