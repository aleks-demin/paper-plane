use std::cell::Cell;
use std::sync::OnceLock;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::album_layout::{self, AlbumLayout, PhysicalSize, Rect};

/// The maximum width an album is laid out at.
const MAX_WIDTH: f64 = 480.0;
/// The maximum height an album is laid out at, matching single media.
const MAX_HEIGHT: f64 = 350.0;
/// The minimum width of a tile, used by the layout to avoid tiny slivers.
const MIN_TILE_WIDTH: f64 = 80.0;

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

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MediaAlbumLayout {
        /// The space between two tiles of the album, in pixels.
        pub(super) spacing: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaAlbumLayout {
        const NAME: &'static str = "PaplMediaAlbumLayout";
        type Type = super::MediaAlbumLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for MediaAlbumLayout {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecDouble::builder("spacing")
                    .minimum(0.0)
                    .default_value(2.0)
                    .construct()
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "spacing" => {
                    self.spacing.set(value.get().unwrap());
                    self.obj().layout_changed();
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "spacing" => self.spacing.get().to_value(),
                _ => unimplemented!(),
            }
        }
    }

    impl LayoutManagerImpl for MediaAlbumLayout {
        fn request_mode(&self, _widget: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            widget: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let children = super::layout_children(widget);
            if children.is_empty() {
                return (MIN_WIDTH, MIN_WIDTH, -1, -1);
            }

            let spacing = self.spacing.get();
            let layout = super::calculate_layout(&children, spacing);
            let natural_width = layout.width.round().max(MIN_WIDTH as f64) as i32;
            let natural_height = layout.height.round().max(MIN_HEIGHT as f64) as i32;

            match orientation {
                gtk::Orientation::Horizontal => {
                    (MIN_WIDTH.min(natural_width), natural_width, -1, -1)
                }
                // `Orientation` is non-exhaustive, but only has two
                // variants.
                _ => {
                    if for_size > 0 {
                        let height = super::scaled_height(&layout, for_size as f64)
                            .max(MIN_HEIGHT as f64)
                            .round() as i32;
                        (height, height, -1, -1)
                    } else {
                        let min_height = super::scaled_height(&layout, MIN_WIDTH as f64)
                            .max(MIN_HEIGHT as f64)
                            .round() as i32;
                        (min_height, natural_height, -1, -1)
                    }
                }
            }
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, _height: i32, _baseline: i32) {
            let children = super::layout_children(widget);
            if children.is_empty() {
                return;
            }

            let spacing = self.spacing.get();
            let layout = super::calculate_layout(&children, spacing);
            let scale = if width > 0 && layout.width > 0.0 {
                width as f64 / layout.width
            } else {
                1.0
            };
            let rects = if (scale - 1.0).abs() > f64::EPSILON {
                scale_rects(&layout.rects, scale)
            } else {
                layout.rects
            };
            let (content_width, total_height) = bounds(&rects);

            let rtl = is_rtl(widget);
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

            // The tiles touching the edges of the grid get rounded corners
            // only on their outer corners.
            for ((child, _), rect) in children.iter().zip(rects.iter()) {
                let x = mirror_x(rect);
                let at_left = x <= offset + EPSILON;
                let at_right = x + rect.width >= offset + content_width - EPSILON;
                let at_top = rect.y <= EPSILON;
                let at_bottom = rect.y + rect.height >= total_height - EPSILON;

                update_class(child, "edge-left", at_left);
                update_class(child, "edge-right", at_right);
                update_class(child, "edge-top", at_top);
                update_class(child, "edge-bottom", at_bottom);
            }

            for ((child, _), rect) in children.iter().zip(rects.iter()) {
                let allocation = gtk::Allocation::new(
                    mirror_x(rect).round() as i32,
                    rect.y.round() as i32,
                    rect.width.round() as i32,
                    rect.height.round() as i32,
                );

                // GTK requires a child to be measured before it is
                // allocated. The measured sizes are discarded, as the album
                // grid assigns computed cell sizes instead.
                child.measure(gtk::Orientation::Horizontal, -1);
                child.measure(gtk::Orientation::Vertical, allocation.height());

                child.size_allocate(&allocation, -1);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MediaAlbumLayout(ObjectSubclass<imp::MediaAlbumLayout>)
        @extends gtk::LayoutManager;
}

impl Default for MediaAlbumLayout {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// Collects the children of the widget that take part in the layout,
/// together with their media size.
///
/// The size of a child is its `aspect-ratio` property with a unit height, so
/// that its ratio is preserved. Children without that property, such as the
/// placeholder for unsupported content, are treated as squares.
fn layout_children(widget: &gtk::Widget) -> Vec<(gtk::Widget, PhysicalSize)> {
    let mut children = Vec::new();

    let mut child = widget.first_child();
    while let Some(c) = child {
        child = c.next_sibling();

        if c.should_layout() {
            let ratio = if c.has_property("aspect-ratio", Some(f64::static_type())) {
                c.property_value("aspect-ratio").get::<f64>().unwrap_or(1.0)
            } else {
                1.0
            };

            children.push((
                c,
                PhysicalSize {
                    width: ratio,
                    height: 1.0,
                },
            ));
        }
    }

    children
}

/// Computes the natural layout of the album inside its bounding box.
fn calculate_layout(children: &[(gtk::Widget, PhysicalSize)], spacing: f64) -> AlbumLayout {
    let sizes: Vec<PhysicalSize> = children.iter().map(|(_, size)| *size).collect();
    album_layout::calculate_album_grid(
        &sizes,
        MAX_WIDTH,
        MAX_HEIGHT,
        MIN_TILE_WIDTH,
        spacing,
    )
}

/// The height of the album when it is allocated the given width.
///
/// The album keeps its aspect ratio when it shrinks or grows to fill the
/// bubble width.
fn scaled_height(layout: &AlbumLayout, width: f64) -> f64 {
    let scale = (width / layout.width.max(1.0)).max(0.0);
    layout.height * scale
}

/// Scales the rects of the layout uniformly down by the given factor.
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
fn is_rtl(widget: &gtk::Widget) -> bool {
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
