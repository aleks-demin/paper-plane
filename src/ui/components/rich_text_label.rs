use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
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

use crate::model;
use crate::rich_text;
use crate::rich_text::BlockKind;
use crate::rich_text::BlockSpan;
use crate::rich_text::EmojiSpan;
use crate::rich_text::PreviewText;
use crate::rich_text::RichText;
use crate::rich_text::SpoilerSpan;
use crate::utils;

const BLUR_RADIUS: f64 = 6.0;
const REVEAL_DURATION: f32 = 0.35;
const REVEAL_TICK_MS: u64 = 16;

const OBJECT_REPLACEMENT_CHARACTER: &str = "\u{FFFC}";
const BLOCK_GUTTER: i32 = 9;
const BLOCK_NESTED_GUTTER: i32 = 4;
const BLOCK_VERTICAL_MARGIN: i32 = 1;
const BLOCK_PADDING_Y: f32 = 2.0;
const BLOCK_RADIUS: f32 = 6.0;
const QUOTE_BAR_WIDTH: f32 = 3.0;
const QUOTE_BAR_STEP: f32 = 4.0;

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

#[derive(Clone, Debug)]
struct BlockGeometry {
    kind: BlockKind,
    rect: graphene::Rect,
}

#[derive(Clone, Debug)]
struct EmojiGeometry {
    id: i64,
    rect: graphene::Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GeometryKey {
    generation: u64,
    layout_serial: u32,
    direction: gtk::TextDirection,
    width: i32,
    height: i32,
    origin_x: i32,
    origin_y: i32,
}

#[derive(Debug, Default)]
struct GeometryCache {
    key: Option<GeometryKey>,
    blocks: Vec<BlockGeometry>,
    emojis: Vec<EmojiGeometry>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct RichTextLabel {
        pub(super) label: OnceCell<gtk::Label>,
        pub(super) spans: RefCell<Vec<SpanState>>,
        pub(super) interactive: Cell<bool>,
        pub(super) base_text: RefCell<String>,
        pub(super) use_markup: Cell<bool>,
        pub(super) indicator: RefCell<Option<(i32, i32)>>,
        pub(super) has_attributes: Cell<bool>,
        pub(super) blocks: RefCell<Vec<BlockSpan>>,
        pub(super) emojis: RefCell<Vec<EmojiSpan>>,
        pub(super) textures: RefCell<HashMap<i64, gdk::Texture>>,
        pub(super) session: RefCell<Option<model::ClientStateSession>>,
        pub(super) session_generation: Cell<u64>,
        pub(super) generation: Cell<u64>,
        pub(super) geometry: RefCell<GeometryCache>,
        /// The maximum number of visible lines, or 0 for no limit.
        pub(super) max_lines: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RichTextLabel {
        const NAME: &'static str = "PaplRichTextLabel";
        type Type = super::RichTextLabel;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for RichTextLabel {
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

    impl WidgetImpl for RichTextLabel {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let label = self.label.get().unwrap();
            let max_lines = self.max_lines.get();

            let (mut minimum, mut natural, min_baseline, nat_baseline) =
                label.measure(orientation, for_size);

            if orientation == gtk::Orientation::Vertical && max_lines > 0 {
                let layout = label.layout();
                if layout.height() <= 0 {
                    let lines = layout.lines_readonly();
                    if lines.len() > max_lines as usize {
                        let full_height = layout.pixel_extents().1.height();
                        let clamped_units: i32 = lines
                            .iter()
                            .take(max_lines as usize)
                            .map(|line| line.extents().1.height())
                            .sum();
                        layout.set_height(clamped_units.max(1));
                        let clamped_height = layout.pixel_extents().1.height();
                        let delta = (full_height - clamped_height).max(0);
                        minimum = (minimum - delta).max(0);
                        natural = (natural - delta).max(0);
                        // Keep GtkLabel and its ancestors in sync with the
                        // clamped height so allocations match the new size.
                        label.queue_resize();
                        self.obj().queue_resize();
                        self.obj().invalidate_geometry();
                    }
                }
            }

            (minimum, natural, min_baseline, nat_baseline)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let label = self.label.get().unwrap();
            label.allocate(width, height, baseline, None);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            if obj.width() <= 0 || obj.height() <= 0 {
                return;
            }
            obj.draw_block_backgrounds(snapshot);
            obj.snapshot_spoilers(snapshot, |snapshot| {
                self.parent_snapshot(snapshot);
                obj.draw_emojis(snapshot);
            });
        }

        fn direction_changed(&self, previous_direction: gtk::TextDirection) {
            self.parent_direction_changed(previous_direction);
            let obj = self.obj();
            obj.invalidate_geometry();
            obj.queue_draw();
        }
    }
}

glib::wrapper! {
    pub(crate) struct RichTextLabel(ObjectSubclass<imp::RichTextLabel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl RichTextLabel {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn inner(&self) -> &gtk::Label {
        self.imp().label.get().unwrap()
    }

    pub(crate) fn set_interactive(&self, interactive: bool) {
        self.imp().interactive.set(interactive);
    }

    /// Sets the maximum number of visible lines, or 0 for no limit.
    pub(crate) fn set_max_lines(&self, max_lines: i32) {
        let imp = self.imp();
        if imp.max_lines.get() == max_lines {
            return;
        }

        let label = self.inner();
        let layout = label.layout();
        if layout.height() > 0 {
            layout.set_height(-1);
        }

        imp.max_lines.set(max_lines);
        label.queue_resize();
        self.invalidate_geometry();
        self.queue_resize();
        self.queue_draw();
    }

    pub(crate) fn add_label_class(&self, class: &str) {
        self.inner().add_css_class(class);
        self.refresh_attributes_after_style_change();
    }

    pub(crate) fn remove_label_class(&self, class: &str) {
        self.inner().remove_css_class(class);
        self.refresh_attributes_after_style_change();
    }

    pub(crate) fn set_session(&self, session: Option<model::ClientStateSession>) {
        let imp = self.imp();
        if imp.session.borrow().as_ref() == session.as_ref() {
            return;
        }
        imp.session.replace(session);
        imp.session_generation
            .set(imp.session_generation.get().wrapping_add(1));
        imp.textures.borrow_mut().clear();
        let missing = self.resolve_cached_emojis();
        self.rebuild_attributes();
        self.queue_resize();
        self.queue_draw();
        self.request_emojis(missing);
    }

    /// Sets the trailing indicator placeholder and shape reservation.
    ///
    /// The width is the total reserved width, including any spacing before the
    /// indicator.
    pub(crate) fn set_indicator(&self, indicator: Option<(i32, i32)>) {
        let imp = self.imp();
        if *imp.indicator.borrow() == indicator {
            return;
        }
        imp.indicator.replace(indicator);
        self.apply_text();
    }

    pub(crate) fn set_rich_text(&self, rich_text: &RichText, indicator: Option<(i32, i32)>) {
        self.imp().indicator.replace(indicator);
        let flattened = rich_text::flatten(rich_text);
        let emoji_ids: HashSet<i64> = flattened.emoji_spans.iter().map(|span| span.id).collect();
        self.imp()
            .textures
            .borrow_mut()
            .retain(|id, _| emoji_ids.contains(id));
        self.set_content(
            flattened.markup,
            true,
            flattened.spoiler_spans,
            flattened.blocks,
            flattened.emoji_spans,
        );
    }

    pub(crate) fn set_preview(&self, preview: &PreviewText) {
        self.imp().indicator.replace(None);
        self.set_content(
            preview.text.clone(),
            false,
            preview.spoiler_spans.clone(),
            Vec::new(),
            Vec::new(),
        );
    }

    pub(crate) fn set_plain_text(&self, text: Option<&str>) {
        self.imp().indicator.replace(None);
        self.set_content(
            text.unwrap_or_default().to_string(),
            false,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
    }

    fn set_content(
        &self,
        base_text: String,
        use_markup: bool,
        spans: Vec<SpoilerSpan>,
        blocks: Vec<BlockSpan>,
        emojis: Vec<EmojiSpan>,
    ) {
        let imp = self.imp();
        let label = self.inner();
        let has_blocks;
        let max_quote_depth;

        {
            imp.base_text.replace(base_text);
            imp.use_markup.set(use_markup);
            imp.spans.replace(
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
            has_blocks = !blocks.is_empty();
            max_quote_depth = blocks
                .iter()
                .filter_map(|span| match span.kind {
                    BlockKind::Quote { depth, .. } => Some(depth),
                    BlockKind::Code => None,
                })
                .max()
                .unwrap_or(0);

            imp.blocks.replace(blocks);
            imp.emojis.replace(emojis);
        }

        {
            let (start, end, top, bottom) = if has_blocks {
                let gutter = BLOCK_GUTTER + max_quote_depth as i32 * BLOCK_NESTED_GUTTER;
                (gutter, gutter, BLOCK_VERTICAL_MARGIN, BLOCK_VERTICAL_MARGIN)
            } else {
                (0, 0, 0, 0)
            };
            label.set_margin_start(start);
            label.set_margin_end(end);
            label.set_margin_top(top);
            label.set_margin_bottom(bottom);
        }

        let missing_emojis = self.resolve_cached_emojis();
        self.apply_text();
        self.request_emojis(missing_emojis);
    }

    fn apply_text(&self) {
        let imp = self.imp();
        let text = {
            let mut text = imp.base_text.borrow().clone();
            if imp.indicator.borrow().is_some() {
                text.push_str(OBJECT_REPLACEMENT_CHARACTER);
            }
            text
        };

        {
            let label = self.inner();
            let use_markup = imp.use_markup.get();
            if use_markup != label.uses_markup() {
                label.set_use_markup(use_markup);
            }
            label.set_label(&text);
        }
        if imp.max_lines.get() > 0 {
            self.queue_resize();
        }

        imp.generation.set(imp.generation.get().wrapping_add(1));
        self.rebuild_attributes();
    }

    fn rebuild_attributes(&self) {
        let imp = self.imp();
        let label = self.inner();
        let text = label.text();
        let text = text.as_str();
        let attrs = pango::AttrList::new();
        let mut has_attrs = false;

        {
            let emojis = imp.emojis.borrow();
            let textures = imp.textures.borrow();
            if emojis.iter().any(|span| textures.contains_key(&span.id)) {
                // Avoid calling `label.layout()` here: it would force a full
                // synchronous Pango layout of the label just to get the line
                // height, which GtkLabel will compute again during measuring.
                let metrics = label.pango_context().metrics(None, None);
                let metrics_height = metrics.height().max(1);
                let em_size = metrics_height;
                let ascent = ((em_size as f64 * metrics.ascent() as f64) / metrics_height as f64)
                    .round() as i32;

                for span in emojis.iter() {
                    if !textures.contains_key(&span.id) {
                        continue;
                    }
                    let start = span.start.min(text.len());
                    let end = span.end.min(text.len());
                    if start >= end {
                        continue;
                    }
                    let logical_rect = pango::Rectangle::new(0, -ascent, em_size, em_size);
                    let mut shape = pango::AttrShape::new(&logical_rect, &logical_rect);
                    shape.set_start_index(start as u32);
                    shape.set_end_index(end as u32);
                    attrs.insert(shape);
                    has_attrs = true;
                }
            }
        }

        {
            if let Some((width, height)) = *imp.indicator.borrow() {
                if text.ends_with(OBJECT_REPLACEMENT_CHARACTER) {
                    let start = text.len() - OBJECT_REPLACEMENT_CHARACTER.len();
                    let logical_rect = pango::Rectangle::new(
                        0,
                        -(height - (height / 4)) * pango::SCALE,
                        width * pango::SCALE,
                        height * pango::SCALE,
                    );
                    let mut shape = pango::AttrShape::new(&logical_rect, &logical_rect);
                    shape.set_start_index(start as u32);
                    shape.set_end_index(text.len() as u32);
                    attrs.insert(shape);
                    has_attrs = true;
                }
            }
        }

        {
            if has_attrs {
                label.set_attributes(Some(&attrs));
                imp.has_attributes.set(true);
            } else if imp.has_attributes.get() {
                label.set_attributes(None);
                imp.has_attributes.set(false);
            }
        }
        self.invalidate_geometry();
    }

    fn resolve_cached_emojis(&self) -> Vec<i64> {
        let imp = self.imp();
        let Some(session) = imp.session.borrow().clone() else {
            return Vec::new();
        };

        let emojis = imp.emojis.borrow();
        let mut textures = imp.textures.borrow_mut();
        let mut missing = Vec::new();

        for span in emojis.iter() {
            if textures.contains_key(&span.id) || missing.contains(&span.id) {
                continue;
            }

            if let Some(texture) = session.custom_emoji_texture(span.id) {
                textures.insert(span.id, texture);
            } else {
                missing.push(span.id);
            }
        }

        missing
    }

    fn request_emojis(&self, ids: Vec<i64>) {
        let imp = self.imp();
        let Some(session) = imp.session.borrow().clone() else {
            return;
        };
        let session_generation = imp.session_generation.get();

        for id in ids {
            let receiver = session.request_custom_emoji(id);
            let weak = self.downgrade();
            utils::spawn(async move {
                let texture = receiver.recv().await.ok().flatten();
                let Some(obj) = weak.upgrade() else {
                    return;
                };
                let imp = obj.imp();
                if imp.session_generation.get() != session_generation
                    || !imp.emojis.borrow().iter().any(|span| span.id == id)
                {
                    return;
                }

                let Some(texture) = texture else {
                    return;
                };

                imp.textures.borrow_mut().insert(id, texture);
                obj.rebuild_attributes();
                obj.queue_resize();
                obj.queue_draw();
            });
        }
    }

    fn refresh_attributes_after_style_change(&self) {
        let weak = self.downgrade();
        glib::idle_add_local_once(move || {
            let Some(obj) = weak.upgrade() else {
                return;
            };
            if obj.imp().emojis.borrow().is_empty() {
                return;
            }
            obj.rebuild_attributes();
            obj.queue_resize();
            obj.queue_draw();
        });
    }

    fn invalidate_geometry(&self) {
        self.imp().geometry.borrow_mut().key = None;
    }

    fn geometry(&self) -> (Vec<BlockGeometry>, Vec<EmojiGeometry>) {
        let imp = self.imp();
        let label = self.inner();
        let layout = label.layout();
        let (origin_x, origin_y) = layout_origin(label, self.upcast_ref());
        let key = GeometryKey {
            generation: imp.generation.get(),
            layout_serial: layout.serial(),
            direction: self.direction(),
            width: self.width(),
            height: self.height(),
            origin_x: origin_x.round() as i32,
            origin_y: origin_y.round() as i32,
        };

        {
            let cache = imp.geometry.borrow();
            if cache.key == Some(key) {
                return (cache.blocks.clone(), cache.emojis.clone());
            }
        }

        let text = label.text();
        let text = text.as_str();
        let scale = pango::SCALE as f64;
        let width = self.width() as f32;
        let blocks_meta = imp.blocks.borrow().clone();
        let emojis_meta = imp.emojis.borrow().clone();
        let textures = imp.textures.borrow();

        let mut blocks = Vec::new();
        for span in &blocks_meta {
            let start = span.start.min(text.len());
            let end = span.end.min(text.len());
            if start >= end {
                continue;
            }

            let mut top = f64::INFINITY;
            let mut bottom = f64::NEG_INFINITY;
            for (rel, _) in text[start..end].char_indices() {
                let byte_index = start + rel;
                let pos = layout.index_to_pos(byte_index as i32);
                if pos.height() <= 0 {
                    continue;
                }
                let y0 = pos.y() as f64 / scale + origin_y;
                let y1 = (pos.y() + pos.height()) as f64 / scale + origin_y;
                top = top.min(y0);
                bottom = bottom.max(y1);
            }

            if !top.is_finite() || bottom <= top {
                continue;
            }

            blocks.push(BlockGeometry {
                kind: span.kind,
                rect: graphene::Rect::new(
                    0.0,
                    (top - BLOCK_PADDING_Y as f64) as f32,
                    width,
                    (bottom - top + (BLOCK_PADDING_Y * 2.0) as f64) as f32,
                ),
            });
        }

        let mut emojis = Vec::new();
        for span in &emojis_meta {
            if !textures.contains_key(&span.id) {
                continue;
            }
            let start = span.start.min(text.len());
            let pos = layout.index_to_pos(start as i32);
            let x = pos.x() as f64 / scale + origin_x;
            let y = pos.y() as f64 / scale + origin_y;
            let width = pos.width() as f64 / scale;
            let height = pos.height() as f64 / scale;
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            let side = width.min(height);
            emojis.push(EmojiGeometry {
                id: span.id,
                rect: graphene::Rect::new(
                    x as f32,
                    (y + (height - side) / 2.0) as f32,
                    side as f32,
                    side as f32,
                ),
            });
        }

        drop(textures);

        {
            let mut cache = imp.geometry.borrow_mut();
            cache.key = Some(key);
            cache.blocks = blocks.clone();
            cache.emojis = emojis.clone();
        }

        (blocks, emojis)
    }

    #[allow(deprecated)]
    fn draw_block_backgrounds(&self, snapshot: &gtk::Snapshot) {
        let (blocks, _) = self.geometry();
        if blocks.is_empty() {
            return;
        }

        let style_context = self.style_context();
        let accent = style_context
            .lookup_color("accent_bg_color")
            .unwrap_or_else(|| gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
        let foreground = self.color();

        let mut quote_background = accent;
        quote_background.set_alpha(0.12);
        let mut code_background = foreground;
        code_background.set_alpha(0.08);

        for block in &blocks {
            let color = match block.kind {
                BlockKind::Quote { .. } => &quote_background,
                BlockKind::Code => &code_background,
            };
            fill_rounded_rect(snapshot, &block.rect, BLOCK_RADIUS, color);
        }

        let is_rtl = self.direction() == gtk::TextDirection::Rtl;
        for block in &blocks {
            let BlockKind::Quote { depth, .. } = block.kind else {
                continue;
            };
            let offset = depth as f32 * QUOTE_BAR_STEP;
            let x = if is_rtl {
                block.rect.width() - offset - QUOTE_BAR_WIDTH
            } else {
                offset
            };
            let bar = graphene::Rect::new(
                x,
                block.rect.y() + 1.0,
                QUOTE_BAR_WIDTH,
                (block.rect.height() - 2.0).max(0.0),
            );
            fill_rounded_rect(snapshot, &bar, QUOTE_BAR_WIDTH / 2.0, &accent);
        }
    }

    fn draw_emojis(&self, snapshot: &gtk::Snapshot) {
        let (_, emojis) = self.geometry();
        if emojis.is_empty() {
            return;
        }
        let textures = self.imp().textures.borrow();
        for emoji in emojis {
            if let Some(texture) = textures.get(&emoji.id) {
                snapshot.append_texture(texture, &emoji.rect);
            }
        }
    }

    fn reveal_at(&self, x: f64, y: f64) -> bool {
        let imp = self.imp();
        if !imp.interactive.get() {
            return false;
        }

        let label = self.inner();
        let layout = label.layout();
        let (origin_x, origin_y) = layout_origin(label, self.upcast_ref());
        let scale = pango::SCALE as f64;
        let layout_x = ((x - origin_x) * scale).round() as i32;
        let layout_y = ((y - origin_y) * scale).round() as i32;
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

    fn snapshot_spoilers(&self, snapshot: &gtk::Snapshot, draw_content: impl Fn(&gtk::Snapshot)) {
        let imp = self.imp();
        let spans = imp.spans.borrow();
        if spans
            .iter()
            .all(|state| state.revealed && state.reveal_progress >= 1.0)
        {
            draw_content(snapshot);
            return;
        }

        let label = self.inner();
        let layout = label.layout();
        let text = label.text();
        let text = text.as_str();
        let (origin_x, origin_y) = layout_origin(label, self.upcast_ref());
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

                let x = pos.x() as f64 / scale + origin_x;
                let y = pos.y() as f64 / scale + origin_y;
                let width = pos.width() as f64 / scale;
                let height = pos.height() as f64 / scale;

                // Skip characters that are clipped away, for instance by
                // ellipsizing in single-line previews.
                if x + width <= 0.0 || x >= widget_width || y + height <= 0.0 || y >= widget_height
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

                let y = y_pango as f64 / scale + origin_y;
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
            draw_content(snapshot);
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
        draw_content(snapshot);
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

            draw_content(snapshot);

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
            draw_content(snapshot);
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
            draw_content(snapshot);
            snapshot.pop();

            if has_reveal_circle {
                snapshot.pop();
            }
            snapshot.pop();
        }
    }
}

fn layout_origin(label: &gtk::Label, outer: &gtk::Widget) -> (f64, f64) {
    let (offset_x, offset_y) = label.layout_offsets();
    if let Some(bounds) = label.compute_bounds(outer) {
        (
            bounds.x() as f64 + offset_x as f64,
            bounds.y() as f64 + offset_y as f64,
        )
    } else {
        (offset_x as f64, offset_y as f64)
    }
}

fn fill_rounded_rect(
    snapshot: &gtk::Snapshot,
    rect: &graphene::Rect,
    radius: f32,
    color: &gdk::RGBA,
) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let rounded = gsk::RoundedRect::from_rect(*rect, radius);
    let builder = gsk::PathBuilder::new();
    builder.add_rounded_rect(&rounded);
    let path = builder.to_path();
    snapshot.append_fill(&path, gsk::FillRule::Winding, color);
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

impl Default for RichTextLabel {
    fn default() -> Self {
        Self::new()
    }
}
