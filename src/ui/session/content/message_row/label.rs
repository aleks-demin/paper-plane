use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text;
use crate::rich_text::Block;
use crate::rich_text::RichText;
use crate::ui;
use crate::utils;

const OBJECT_REPLACEMENT_CHARACTER: char = '\u{FFFC}';
const INDICATORS_SPACING: i32 = 6;
const BLOCK_SPACING: i32 = 4;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/label.ui")]
    pub(crate) struct MessageLabel {
        pub(super) rich_text: RefCell<RichText>,
        pub(super) block_mode: Cell<bool>,
        pub(super) indicators: RefCell<Option<ui::MessageIndicators>>,
        pub(super) indicators_size: RefCell<Option<(i32, i32)>>,
        pub(super) content: RefCell<Option<gtk::Box>>,
        pub(super) last_label: RefCell<Option<ui::SpoilerLabel>>,
        pub(super) labels: RefCell<Vec<ui::SpoilerLabel>>,
        pub(super) label_classes: RefCell<Vec<String>>,
        #[template_child]
        pub(super) label: TemplateChild<ui::SpoilerLabel>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageLabel {
        const NAME: &'static str = "PaplMessageLabel";
        type Type = super::MessageLabel;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagelabel");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageLabel {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecBoxed::builder::<model::BoxedRichText>("rich-text")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<ui::MessageIndicators>("indicators")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "rich-text" => {
                    let rich_text = value.get::<model::BoxedRichText>().unwrap().0.clone();
                    obj.set_rich_text(rich_text);
                }
                "indicators" => obj.set_indicators(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "rich-text" => model::BoxedRichText(obj.rich_text()).to_value(),
                "indicators" => obj.indicators().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let label = self.label.inner();
            label.set_use_markup(true);
            label.set_selectable(true);
            label.set_wrap(true);
            label.set_wrap_mode(pango::WrapMode::WordChar);
            label.set_xalign(0.0);
            label.set_yalign(0.0);
            self.label.set_interactive(true);
        }

        fn dispose(&self) {
            self.labels.borrow_mut().clear();
            self.last_label.borrow_mut().take();

            if let Some(content) = self.content.borrow_mut().take() {
                utils::unparent_children(&content);
                content.unparent();
            }

            self.label.unparent();
            if let Some(indicators) = self.indicators.take() {
                indicators.unparent();
            }
        }
    }

    impl WidgetImpl for MessageLabel {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let obj = self.obj();
            let active = obj.active_widget();

            if let Some(indicators) = self.indicators.borrow().as_ref() {
                let (_, indicators_size) = indicators.preferred_size();
                let old = self
                    .indicators_size
                    .replace(Some((indicators_size.width(), indicators_size.height())));

                let changed = match old {
                    Some(old) => {
                        indicators_size.width() != old.0 || indicators_size.height() != old.1
                    }
                    None => true,
                };
                if changed {
                    if let Some(label) = obj.active_label() {
                        obj.update_label_attributes(&label, &indicators_size);
                    }
                }

                let (mut minimum, mut natural, minimum_baseline, natural_baseline) =
                    active.measure(orientation, for_size);
                let (indicators_min, indicators_nat, _, _) =
                    indicators.measure(orientation, for_size);

                minimum = minimum.max(indicators_min);
                natural = natural.max(indicators_nat);

                if orientation == gtk::Orientation::Vertical && obj.is_opposite_text_direction() {
                    minimum += indicators_min;
                    natural += indicators_nat;
                }

                (minimum, natural, minimum_baseline, natural_baseline)
            } else {
                active.measure(orientation, for_size)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let obj = self.obj();
            let active = obj.active_widget();
            active.allocate(width, height, baseline, None);
            if let Some(indicators) = self.indicators.borrow().as_ref() {
                indicators.allocate(width, height, baseline, None);
            }
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.obj().active_widget().request_mode()
        }

        fn direction_changed(&self, _previous_direction: gtk::TextDirection) {
            self.obj().update_label();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageLabel(ObjectSubclass<imp::MessageLabel>)
        @extends gtk::Widget;
}

impl MessageLabel {
    fn active_widget(&self) -> gtk::Widget {
        let imp = self.imp();

        if imp.block_mode.get() {
            if let Some(content) = imp.content.borrow().as_ref() {
                return content.clone().upcast::<gtk::Widget>();
            }
        }

        imp.label.clone().upcast::<gtk::Widget>()
    }

    fn active_label(&self) -> Option<gtk::Label> {
        let imp = self.imp();

        if imp.block_mode.get() {
            if let Some(label) = imp.last_label.borrow().as_ref() {
                return Some(label.inner().clone());
            }
        }

        Some(imp.label.inner().clone())
    }

    fn update_label_attributes(&self, label: &gtk::Label, indicators_size: &gtk::Requisition) {
        if let Some(start_index) = label.text().find(OBJECT_REPLACEMENT_CHARACTER) {
            let attrs = pango::AttrList::new();
            let width = indicators_size.width() + INDICATORS_SPACING;
            let height = indicators_size.height();
            let logical_rect = pango::Rectangle::new(
                0,
                -(height - (height / 4)) * pango::SCALE,
                width * pango::SCALE,
                height * pango::SCALE,
            );
            let mut shape = pango::AttrShape::new(&logical_rect, &logical_rect);

            shape.set_start_index(start_index as u32);
            shape.set_end_index((start_index + OBJECT_REPLACEMENT_CHARACTER.len_utf8()) as u32);
            attrs.insert(shape);

            label.set_attributes(Some(&attrs));
        } else {
            label.set_attributes(None);
        }
    }

    fn is_opposite_text_direction(&self) -> bool {
        let text_direction = {
            let rich_text = self.imp().rich_text.borrow();
            pango::find_base_dir(&rich_text.plain_text)
        };
        let widget_direction = self.direction();

        (text_direction == pango::Direction::Rtl && widget_direction == gtk::TextDirection::Ltr)
            || text_direction == pango::Direction::Ltr
                && widget_direction == gtk::TextDirection::Rtl
    }

    fn update_label(&self) {
        let imp = self.imp();
        let Some(label) = self.active_label() else {
            return;
        };

        let base_markup = label.label().replace(OBJECT_REPLACEMENT_CHARACTER, "");
        let indicators = imp.indicators.borrow().clone();

        if let Some(indicators) = indicators {
            if !self.is_opposite_text_direction() {
                label.set_label(&format!("{base_markup}{OBJECT_REPLACEMENT_CHARACTER}"));
            } else {
                label.set_label(&base_markup);
            }

            let (_, indicators_size) = indicators.preferred_size();
            self.update_label_attributes(&label, &indicators_size);
        } else {
            label.set_label(&base_markup);
            label.set_attributes(None);
        }
    }

    fn ensure_content_box(&self) -> gtk::Box {
        let imp = self.imp();

        if let Some(content) = imp.content.borrow().as_ref() {
            return content.clone();
        }

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(BLOCK_SPACING)
            .build();
        content.set_visible(false);
        content.insert_before(self, gtk::Widget::NONE);

        imp.content.replace(Some(content.clone()));
        content
    }

    fn clear_blocks(&self) {
        let imp = self.imp();

        imp.labels.borrow_mut().clear();
        imp.last_label.borrow_mut().take();

        if let Some(content) = imp.content.borrow().as_ref() {
            while let Some(child) = content.first_child() {
                content.remove(&child);
            }
            content.set_visible(false);
        }
    }

    /// Sets the rich text displayed by this label.
    pub(crate) fn set_rich_text(&self, rich_text: RichText) {
        let imp = self.imp();

        if *imp.rich_text.borrow() == rich_text {
            return;
        }

        if matches!(rich_text.blocks.as_slice(), [Block::Paragraph(_)])
            || rich_text.blocks.is_empty()
        {
            let (markup, spans) = match rich_text.blocks.first() {
                Some(Block::Paragraph(inlines)) => {
                    rich_text::inline_to_markup_with_spoilers(inlines)
                }
                _ => (String::new(), Vec::new()),
            };

            self.clear_blocks();
            imp.block_mode.set(false);
            imp.label.set_visible(true);
            imp.rich_text.replace(rich_text);
            imp.label.set_markup_with_spoilers(&markup, spans);
            self.update_label();
        } else {
            imp.rich_text.replace(rich_text);
            imp.label.set_visible(false);

            let content = self.ensure_content_box();
            while let Some(child) = content.first_child() {
                content.remove(&child);
            }

            imp.labels.borrow_mut().clear();
            let classes = imp.label_classes.borrow().clone();
            let rich_text = imp.rich_text.borrow();
            let mut labels = imp.labels.borrow_mut();
            let last_label = render_blocks(&content, &rich_text.blocks, &classes, &mut labels);
            drop(labels);
            drop(rich_text);

            imp.last_label.replace(last_label);
            imp.block_mode.set(true);
            content.set_visible(true);
            self.update_label();
        }

        self.notify("rich-text");
    }

    pub(crate) fn rich_text(&self) -> RichText {
        self.imp().rich_text.borrow().clone()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.imp().rich_text.borrow().is_empty()
    }

    /// Returns the plain text of the label, without markup and without the
    /// object replacement character used for the indicators.
    pub(crate) fn plain_text(&self) -> String {
        self.imp().rich_text.borrow().plain_text.clone()
    }

    /// Returns the currently selected plain text, if any.
    pub(crate) fn selected_text(&self) -> Option<String> {
        let imp = self.imp();

        if imp.block_mode.get() {
            for label in imp.labels.borrow().iter() {
                if let Some(text) = selected_text_from_label(label.inner()) {
                    return Some(text);
                }
            }
            None
        } else {
            selected_text_from_label(imp.label.inner())
        }
    }

    pub(crate) fn add_label_class(&self, class: &str) {
        let imp = self.imp();

        {
            let mut classes = imp.label_classes.borrow_mut();
            if !classes.iter().any(|existing| existing == class) {
                classes.push(class.to_string());
            }
        }

        imp.label.add_label_class(class);
        for label in imp.labels.borrow().iter() {
            label.add_label_class(class);
        }
    }

    pub(crate) fn indicators(&self) -> Option<ui::MessageIndicators> {
        self.imp().indicators.borrow().clone()
    }

    pub(crate) fn set_indicators(&self, indicators: Option<ui::MessageIndicators>) {
        let imp = self.imp();
        let old = imp.indicators.replace(indicators);
        if old != *imp.indicators.borrow() {
            if let Some(old) = old {
                old.unparent();
            }

            if let Some(indicators) = imp.indicators.borrow().as_ref() {
                indicators.set_parent(self);
            }

            self.update_label();
            self.notify("indicators");
        }
    }
}

fn make_text_label(
    markup: &str,
    spans: Vec<rich_text::SpoilerSpan>,
    classes: &[String],
) -> ui::SpoilerLabel {
    let label = ui::SpoilerLabel::new();
    let inner = label.inner();
    inner.set_use_markup(true);
    inner.set_selectable(true);
    inner.set_wrap(true);
    inner.set_wrap_mode(pango::WrapMode::WordChar);
    inner.set_xalign(0.0);
    inner.set_yalign(0.0);
    label.set_interactive(true);

    for class in classes {
        label.add_label_class(class);
    }

    label.set_markup_with_spoilers(markup, spans);
    label
}

fn selected_text_from_label(label: &gtk::Label) -> Option<String> {
    let (start, end) = label.selection_bounds()?;

    let text: String = label
        .text()
        .chars()
        .skip(start as usize)
        .take((end - start) as usize)
        .collect();
    let text = text.replace(OBJECT_REPLACEMENT_CHARACTER, "");

    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn render_blocks(
    container: &gtk::Box,
    blocks: &[Block],
    classes: &[String],
    labels: &mut Vec<ui::SpoilerLabel>,
) -> Option<ui::SpoilerLabel> {
    let mut last_label = None;

    for block in blocks {
        match block {
            Block::Paragraph(inlines) => {
                let (markup, spans) = rich_text::inline_to_markup_with_spoilers(inlines);
                if markup.is_empty() {
                    continue;
                }

                let label = make_text_label(&markup, spans, classes);
                container.append(&label);
                labels.push(label.clone());
                last_label = Some(label);
            }
            Block::Quote {
                expandable,
                content,
            } => {
                let quote = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(BLOCK_SPACING)
                    .build();
                quote.add_css_class("messagequote");
                if *expandable {
                    quote.add_css_class("expandable");
                }

                let inner_last_label = render_blocks(&quote, content, classes, labels);
                if quote.first_child().is_some() {
                    container.append(&quote);
                    if inner_last_label.is_some() {
                        last_label = inner_last_label;
                    }
                }
            }
            Block::Code { language, text } => {
                let code = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(0)
                    .build();
                code.add_css_class("messagecode");
                if language.is_some() {
                    code.add_css_class("with-language");
                }

                let markup = format!("<tt>{}</tt>", utils::escape(text));
                let label = make_text_label(&markup, Vec::new(), classes);
                code.append(&label);
                labels.push(label.clone());
                container.append(&code);
                last_label = Some(label);
            }
        }
    }

    last_label
}
