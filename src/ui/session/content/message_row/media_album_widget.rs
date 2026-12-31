use std::cell::Cell;
use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::album_layout::AlbumLayout;
use super::album_layout::PhysicalSize;
use super::album_layout::Rect;
use super::album_layout::{self};
use super::bubble::MAX_WIDTH as MESSAGE_MAX_WIDTH;
use super::MediaTile;
use crate::model;

/// The maximum width an album is laid out at.
const MAX_WIDTH: f64 = 480.0;
/// The maximum height an album is laid out at, matching single media.
const MAX_HEIGHT: f64 = 350.0;
/// The minimum width of a tile, used by the layout to avoid tiny slivers.
const MIN_TILE_WIDTH: f64 = 80.0;
/// The space between two tiles of the album, in pixels.
const SPACING: f64 = 2.0;
/// The maximum number of items an album can display.
const MAX_TILES: usize = 10;

/// The minimum width the album may be allocated with.
///
/// GTK adds the CSS margins of the album to the measured sizes. The album is
/// styled with negative horizontal margins inside the message bubble, so the
/// minimum requested here must at least compensate them to avoid a negative
/// size request.
const MIN_WIDTH: i32 = 16;
/// The minimum height requested by the vertical measurement, compensating
/// the negative vertical margins of the album.
const MIN_HEIGHT: i32 = 10;

/// Tolerance used when deciding whether a tile touches an edge of the grid,
/// to absorb the rounding of the rects.
const EPSILON: f64 = 0.5;

struct Slot {
    tile: MediaTile,
    message: glib::WeakRef<model::Message>,
}

impl Slot {
    fn unbind(&mut self) {
        self.tile.set_visible(false);
        self.tile.unbind();
        clear_edge_classes(&self.tile);
        self.message.set(None);
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct MediaAlbum {
        /// The tile slots, with the active tiles first, followed by hidden
        /// spare tiles. Slots are created lazily, up to [`MAX_TILES`].
        pub(super) slots: RefCell<Vec<Slot>>,
        pub(super) active_count: Cell<usize>,
        /// The canonical layout, computed from media aspect ratios. Actual
        /// allocations scale this layout.
        pub(super) layout: RefCell<Option<AlbumLayout>>,
        /// Whether a single media item with a caption should reserve the full
        /// message width, with its blurred backdrop filling the extra space.
        pub(super) reserve_full_width: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaAlbum {
        const NAME: &'static str = "PaplMediaAlbum";
        type Type = super::MediaAlbum;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("mediaalbum");
        }
    }

    impl ObjectImpl for MediaAlbum {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            let tile = MediaTile::default();
            tile.set_visible(false);
            tile.set_parent(&*obj);
            self.slots.borrow_mut().push(Slot {
                tile,
                message: glib::WeakRef::new(),
            });
        }

        fn dispose(&self) {
            for slot in self.slots.borrow_mut().drain(..) {
                slot.tile.unbind();
                slot.tile.unparent();
            }
        }
    }

    impl WidgetImpl for MediaAlbum {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let layout = self.layout.borrow();
            let Some(layout) = layout.as_ref() else {
                return (MIN_WIDTH, MIN_WIDTH, -1, -1);
            };

            let natural_width = layout.width.round().max(MIN_WIDTH as f64) as i32;
            let natural_height = layout.height.round().max(MIN_HEIGHT as f64) as i32;

            match _orientation {
                gtk::Orientation::Horizontal => {
                    // Single media with a caption uses the full message width,
                    // with the extra space around the media filled by its
                    // blurred backdrop.
                    let natural_width = if self.reserve_full_width.get() {
                        natural_width.max(MESSAGE_MAX_WIDTH)
                    } else {
                        natural_width
                    };
                    (MIN_WIDTH.min(natural_width), natural_width, -1, -1)
                }
                // `Orientation` is non-exhaustive, but only has two variants.
                _ => {
                    if _for_size > 0 {
                        let height = measured_height(layout, _for_size as f64) as i32;
                        (height, height, -1, -1)
                    } else {
                        let min_height = scaled_height(layout, MIN_WIDTH as f64)
                            .max(MIN_HEIGHT as f64)
                            .round() as i32;
                        (min_height, natural_height, -1, -1)
                    }
                }
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let rects = {
                let layout = self.layout.borrow();
                let Some(layout) = layout.as_ref() else {
                    return;
                };
                if layout.rects.is_empty() {
                    return;
                }

                allocated_rects(layout, width as f64)
            };

            let (content_width, total_height) = bounds(&rects);
            let rtl = is_rtl(&*self.obj());
            let offset = if rtl {
                (width as f64 - content_width).max(0.0)
            } else {
                0.0
            };
            let mirror_x = |rect: &Rect| -> f64 {
                if rtl {
                    offset + content_width - rect.x - rect.width
                } else {
                    rect.x
                }
            };

            let tiles: Vec<MediaTile> = self
                .slots
                .borrow()
                .iter()
                .take(self.active_count.get())
                .map(|slot| slot.tile.clone())
                .collect();

            // The tiles touching the edges of the grid get rounded corners
            // only on their outer corners.
            for (tile, rect) in tiles.iter().zip(rects.iter()) {
                let x = mirror_x(rect);
                let at_left = x <= offset + EPSILON;
                let at_right = x + rect.width >= offset + content_width - EPSILON;
                let at_top = rect.y <= EPSILON;
                let at_bottom = rect.y + rect.height >= total_height - EPSILON;

                let widget = tile.upcast_ref::<gtk::Widget>();
                update_class(widget, "edge-left", at_left);
                update_class(widget, "edge-right", at_right);
                update_class(widget, "edge-top", at_top);
                update_class(widget, "edge-bottom", at_bottom);
            }

            for (tile, rect) in tiles.iter().zip(rects.iter()) {
                let allocation = gtk::Allocation::new(
                    mirror_x(rect).round() as i32,
                    rect.y.round() as i32,
                    rect.width.round() as i32,
                    rect.height.round() as i32,
                );

                // GTK requires a child to be measured before it is allocated.
                // The measured sizes are discarded, as this widget assigns the
                // pre-computed cell sizes instead.
                tile.measure(gtk::Orientation::Horizontal, -1);
                tile.measure(gtk::Orientation::Vertical, allocation.height());

                tile.size_allocate(&allocation, -1);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MediaAlbum(ObjectSubclass<imp::MediaAlbum>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MediaAlbum {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// A widget displaying one to ten media items as a single mosaic.
///
/// A single item is laid out as a 1 × 1 grid. The layout is computed only
/// when the bound items or their aspect ratios change, and is cached so that
/// measuring the widget does not inspect any children.
impl MediaAlbum {
    /// Binds the given messages to this album, returning the active tiles in
    /// the same order.
    ///
    /// Tiles already bound to messages that remain in the list are reused, so
    /// that downloads and decoded images survive album updates. Tiles for
    /// removed messages are unbound and hidden, and new tiles are created
    /// lazily.
    pub(crate) fn bind(&self, messages: &[model::Message]) -> Vec<MediaTile> {
        let messages = &messages[..messages.len().min(MAX_TILES)];
        let imp = self.imp();

        let mut old_slots = std::mem::take(&mut *imp.slots.borrow_mut());
        let mut matched: Vec<Option<Slot>> = Vec::with_capacity(messages.len());

        for message in messages {
            let position = old_slots
                .iter()
                .position(|slot| slot.message.upgrade().as_ref() == Some(message));
            matched.push(position.map(|position| old_slots.remove(position)));
        }

        let mut spares = old_slots;
        let mut new_slots = Vec::with_capacity(MAX_TILES);
        let fit_mode = messages.len() == 1;

        for (message, slot) in messages.iter().zip(matched) {
            let slot = match slot {
                Some(slot) => slot,
                None => {
                    let slot = match spares.pop() {
                        Some(slot) => slot,
                        None => self.create_slot(),
                    };
                    let mut slot = slot;
                    slot.unbind();
                    bind_tile(&slot.tile, message, fit_mode);
                    slot.message.set(Some(message));
                    slot
                }
            };

            if slot.message.upgrade().as_ref() == Some(message) {
                slot.tile.set_fit_mode(fit_mode);
            }
            slot.tile.set_visible(true);
            new_slots.push(slot);
        }

        for mut spare in spares {
            spare.unbind();
            new_slots.push(spare);
        }

        *imp.slots.borrow_mut() = new_slots;
        imp.active_count.set(messages.len());

        self.recompute_layout();
        self.invalidate_layout();

        self.active_tiles()
    }

    /// Refreshes the tile bound to the given message after its content
    /// changed.
    pub(crate) fn refresh_item(&self, message: &model::Message) {
        let imp = self.imp();
        let fit_mode = imp.active_count.get() == 1;

        {
            let slots = imp.slots.borrow();
            let Some(slot) = slots
                .iter()
                .take(imp.active_count.get())
                .find(|slot| slot.message.upgrade().as_ref() == Some(message))
            else {
                return;
            };

            bind_tile(&slot.tile, message, fit_mode);
        }

        self.recompute_layout();
        self.invalidate_layout();
    }

    /// Unbinds all items, keeping the created tiles for reuse.
    pub(crate) fn clear(&self) {
        let imp = self.imp();

        for slot in imp.slots.borrow_mut().iter_mut() {
            slot.unbind();
        }
        imp.active_count.set(0);
        imp.reserve_full_width.set(false);
        imp.layout.borrow_mut().take();

        self.invalidate_layout();
    }

    /// The active tiles, in item order.
    pub(crate) fn active_tiles(&self) -> Vec<MediaTile> {
        let imp = self.imp();
        imp.slots
            .borrow()
            .iter()
            .take(imp.active_count.get())
            .map(|slot| slot.tile.clone())
            .collect()
    }

    fn create_slot(&self) -> Slot {
        let tile = MediaTile::default();
        tile.set_visible(false);
        tile.set_parent(self);
        Slot {
            tile,
            message: glib::WeakRef::new(),
        }
    }

    fn recompute_layout(&self) {
        let imp = self.imp();
        let messages: Vec<model::Message> = imp
            .slots
            .borrow()
            .iter()
            .take(imp.active_count.get())
            .filter_map(|slot| slot.message.upgrade())
            .collect();
        let sizes: Vec<PhysicalSize> = messages
            .iter()
            .map(|message| PhysicalSize {
                width: media_aspect_ratio(message),
                height: 1.0,
            })
            .collect();

        let reserve_full_width = messages.len() == 1 && has_caption(&messages[0]);
        imp.reserve_full_width.set(reserve_full_width);

        let layout = album_layout::calculate_album_grid(
            &sizes,
            MAX_WIDTH,
            MAX_HEIGHT,
            MIN_TILE_WIDTH,
            SPACING,
        );
        imp.layout.replace(Some(layout));
    }

    fn invalidate_layout(&self) {
        // The total measured size can stay the same while the individual
        // rects change, so allocation must be invalidated explicitly.
        self.queue_resize();
        self.queue_allocate();
    }
}

fn bind_tile(tile: &MediaTile, message: &model::Message, fit_mode: bool) {
    let session = message.chat_().session_();
    let content = message.content();

    tile.set_fit_mode(fit_mode);

    match &content.0 {
        tdlib::enums::MessageContent::MessagePhoto(data) => {
            tile.set_photo(&session, &data.photo);
            tile.set_has_spoiler(data.has_spoiler);
        }
        tdlib::enums::MessageContent::MessageVideo(data) => {
            tile.set_video(&session, &data.video);
            tile.set_has_spoiler(data.has_spoiler);
        }
        _ => {
            tile.unbind();
        }
    }
}

fn has_caption(message: &model::Message) -> bool {
    let content = message.content();

    let caption = match &content.0 {
        tdlib::enums::MessageContent::MessagePhoto(data) => Some(&data.caption),
        tdlib::enums::MessageContent::MessageVideo(data) => Some(&data.caption),
        _ => None,
    };

    caption.is_some_and(|caption| !caption.text.trim().is_empty())
}

fn media_aspect_ratio(message: &model::Message) -> f64 {
    let content = message.content();

    let ratio = match &content.0 {
        tdlib::enums::MessageContent::MessagePhoto(data) => data
            .photo
            .sizes
            .iter()
            .filter(|size| size.width > 0 && size.height > 0)
            .max_by_key(|size| size.width as i64 * size.height as i64)
            .map(|size| size.width as f64 / size.height as f64),
        tdlib::enums::MessageContent::MessageVideo(data) if data.video.height > 0 => {
            Some(data.video.width as f64 / data.video.height as f64)
        }
        _ => None,
    };

    ratio.unwrap_or(1.0).clamp(1e-3, 1e3)
}

/// The height of the album when it is allocated the given width.
fn scaled_height(layout: &AlbumLayout, width: f64) -> f64 {
    let scale = (width / layout.width.max(1.0)).max(0.0);
    layout.height * scale
}

/// The height the album reserves when measured for the given width.
///
/// The height is capped at the canonical layout height. When the album is
/// allocated wider, its tiles stretch horizontally instead of growing taller:
/// single media show a blurred backdrop in the extra space, while album tiles
/// crop their content.
///
/// This must follow the same width policy as [`allocated_rects`], otherwise
/// the allocated content can grow taller than the space reserved for it.
fn measured_height(layout: &AlbumLayout, width: f64) -> i32 {
    let width = width.min(layout.width.max(0.0));
    scaled_height(layout, width).max(MIN_HEIGHT as f64).round() as i32
}

/// The tile rects for an allocation of the given width.
fn allocated_rects(layout: &AlbumLayout, width: f64) -> Vec<Rect> {
    let scale = if width > 0.0 && layout.width > 0.0 {
        width / layout.width
    } else {
        1.0
    };

    if scale > 1.0 + f64::EPSILON {
        // When wider than the canonical layout, keep the height and stretch
        // the grid horizontally. Single media fill the extra space with their
        // blurred backdrop, while album tiles crop their content.
        stretch_rects_horizontally(&layout.rects, scale)
    } else if (scale - 1.0).abs() > f64::EPSILON {
        scale_rects(&layout.rects, scale)
    } else {
        layout.rects.clone()
    }
}

/// Stretches the rects of the layout horizontally by the given factor,
/// keeping their vertical positions and heights unchanged.
fn stretch_rects_horizontally(rects: &[Rect], factor: f64) -> Vec<Rect> {
    rects
        .iter()
        .map(|rect| {
            let left = (rect.x * factor).round();
            let right = ((rect.x + rect.width) * factor).round();

            Rect {
                x: left,
                y: rect.y,
                width: (right - left).max(1.0),
                height: rect.height,
            }
        })
        .collect()
}

/// Scales the rects of the layout uniformly by the given factor.
fn scale_rects(rects: &[Rect], factor: f64) -> Vec<Rect> {
    rects
        .iter()
        .map(|rect| {
            let left = (rect.x * factor).round();
            let right = ((rect.x + rect.width) * factor).round();
            let top = (rect.y * factor).round();
            let bottom = ((rect.y + rect.height) * factor).round();

            Rect {
                x: left,
                y: top,
                width: (right - left).max(1.0),
                height: (bottom - top).max(1.0),
            }
        })
        .collect()
}

fn bounds(rects: &[Rect]) -> (f64, f64) {
    let mut width = 0.0_f64;
    let mut height = 0.0_f64;
    for rect in rects {
        width = width.max(rect.x + rect.width);
        height = height.max(rect.y + rect.height);
    }
    (width, height)
}

/// Whether the widget is laid out from right to left.
fn is_rtl(widget: &impl IsA<gtk::Widget>) -> bool {
    let widget = widget.upcast_ref::<gtk::Widget>();
    match widget.direction() {
        gtk::TextDirection::Rtl => true,
        gtk::TextDirection::None => gtk::Widget::default_direction() == gtk::TextDirection::Rtl,
        _ => false,
    }
}

/// Adds or removes a CSS class, leaving the widget untouched if it already
/// has the desired state.
fn update_class(widget: &gtk::Widget, class: &str, enabled: bool) {
    if enabled {
        if !widget.has_css_class(class) {
            widget.add_css_class(class);
        }
    } else if widget.has_css_class(class) {
        widget.remove_css_class(class);
    }
}

fn clear_edge_classes(tile: &MediaTile) {
    for class in ["edge-left", "edge-right", "edge-top", "edge-bottom"] {
        tile.remove_css_class(class);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single_layout(ratio: f64) -> AlbumLayout {
        album_layout::calculate_album_grid(
            &[PhysicalSize {
                width: ratio,
                height: 1.0,
            }],
            MAX_WIDTH,
            MAX_HEIGHT,
            MIN_TILE_WIDTH,
            SPACING,
        )
    }

    #[test]
    fn measured_height_matches_allocation() {
        for ratio in [9.0 / 16.0, 1.6] {
            let layout = single_layout(ratio);

            for width in [layout.width * 0.5, layout.width, layout.width + 30.0] {
                let measured = measured_height(&layout, width);
                let rects = allocated_rects(&layout, width);
                let (_, allocated_height) = bounds(&rects);

                assert_eq!(measured, allocated_height.round() as i32);
            }
        }
    }

    #[test]
    fn single_media_stretches_without_growing_when_allocated_wider() {
        for ratio in [9.0 / 16.0, 1.6] {
            let layout = single_layout(ratio);
            let width = layout.width + 30.0;

            let measured = measured_height(&layout, width);
            let rects = allocated_rects(&layout, width);
            let (allocated_width, allocated_height) = bounds(&rects);

            assert_eq!(measured, layout.height.round() as i32);
            assert_eq!(allocated_height, layout.height);
            assert!((allocated_width - width).abs() <= 1.0);
        }
    }

    #[test]
    fn multi_item_album_stretches_without_growing() {
        let layout = album_layout::calculate_album_grid(
            &[
                PhysicalSize {
                    width: 1.6,
                    height: 1.0,
                },
                PhysicalSize {
                    width: 1.6,
                    height: 1.0,
                },
            ],
            MAX_WIDTH,
            MAX_HEIGHT,
            MIN_TILE_WIDTH,
            SPACING,
        );
        let width = layout.width + 30.0;

        let measured = measured_height(&layout, width);
        let rects = allocated_rects(&layout, width);
        let (allocated_width, allocated_height) = bounds(&rects);

        assert_eq!(measured, layout.height.round() as i32);
        assert_eq!(allocated_height, layout.height);
        assert!((allocated_width - width).abs() <= 1.0);
    }
}
