use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text;
use crate::rich_text::RichText;
use crate::ui;

const OBJECT_REPLACEMENT_CHARACTER: char = '\u{FFFC}';
const INDICATORS_SPACING: i32 = 6;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/caption.ui")]
    pub(crate) struct MessageCaption {
        pub(super) rich_text: RefCell<RichText>,
        pub(super) indicators: RefCell<Option<ui::MessageIndicators>>,
        pub(super) indicators_size: RefCell<Option<(i32, i32)>>,
        #[template_child]
        pub(super) label: TemplateChild<ui::RichTextLabel>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageCaption {
        const NAME: &'static str = "PaplMessageCaption";
        type Type = super::MessageCaption;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagelabel");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageCaption {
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

            let obj = self.obj();
            label.connect_activate_link(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, uri| obj.activate_link(uri)
            ));
        }

        fn dispose(&self) {
            self.label.unparent();
        }
    }

    impl WidgetImpl for MessageCaption {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let obj = self.obj();
            let active = self.label.clone().upcast::<gtk::Widget>();

            if let Some(indicators) = obj.indicators() {
                let indicators_size = indicators.cached_preferred_size();
                let old = self
                    .indicators_size
                    .replace(Some(indicators_size));

                let changed = old != Some(indicators_size);
                if changed {
                    obj.update_label();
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
            let active = self.label.clone().upcast::<gtk::Widget>();
            active.allocate(width, height, baseline, None);
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.label.request_mode()
        }

        fn direction_changed(&self, _previous_direction: gtk::TextDirection) {
            self.obj().update_label();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageCaption(ObjectSubclass<imp::MessageCaption>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageCaption {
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

    fn indicator_for_text(&self, rich_text: &RichText) -> Option<(i32, i32)> {
        if rich_text.is_empty() {
            return None;
        }
        let text_direction = pango::find_base_dir(&rich_text.plain_text);
        let widget_direction = self.direction();
        let is_opposite = (text_direction == pango::Direction::Rtl
            && widget_direction == gtk::TextDirection::Ltr)
            || (text_direction == pango::Direction::Ltr
                && widget_direction == gtk::TextDirection::Rtl);
        if is_opposite {
            return None;
        }

        self.imp().indicators.borrow().as_ref().map(|indicators| {
            let indicators_size = indicators.cached_preferred_size();
            (
                indicators_size.0 + INDICATORS_SPACING,
                indicators_size.1,
            )
        })
    }

    fn update_label(&self) {
        let imp = self.imp();
        let indicator = self.indicator_for_text(&imp.rich_text.borrow());
        imp.label.set_indicator(indicator);
    }

    /// Sets the rich text displayed by this label.
    pub(crate) fn set_rich_text(&self, rich_text: RichText) {
        let imp = self.imp();

        if *imp.rich_text.borrow() == rich_text {
            return;
        }

        let indicator = self.indicator_for_text(&rich_text);
        imp.rich_text.replace(rich_text);
        imp.label
            .set_rich_text(&imp.rich_text.borrow(), indicator);

        self.notify("rich-text");
    }

    pub(crate) fn set_session(&self, session: Option<model::ClientStateSession>) {
        self.imp().label.set_session(session);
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
        selected_text_from_label(self.imp().label.inner())
    }

    pub(crate) fn add_label_class(&self, class: &str) {
        self.imp().label.add_label_class(class);
    }

    pub(crate) fn remove_label_class(&self, class: &str) {
        self.imp().label.remove_label_class(class);
    }

    pub(crate) fn indicators(&self) -> Option<ui::MessageIndicators> {
        self.imp().indicators.borrow().clone()
    }

    pub(crate) fn set_indicators(&self, indicators: Option<ui::MessageIndicators>) {
        let imp = self.imp();
        let old = imp.indicators.replace(indicators);
        if old != *imp.indicators.borrow() {
            self.update_label();
            self.notify("indicators");
        }
    }

    fn activate_link(&self, uri: &str) -> glib::Propagation {
        if let Some(link) = rich_text::parse_internal_link(uri) {
            match link {
                rich_text::InternalLink::Mention(username) => {
                    if let Some(session) = self
                        .ancestor(ui::Session::static_type())
                        .and_downcast::<ui::Session>()
                    {
                        session.show_user_by_username(&username);
                    }
                }
                rich_text::InternalLink::User(user_id) => {
                    if let Some(session) = self
                        .ancestor(ui::Session::static_type())
                        .and_downcast::<ui::Session>()
                    {
                        session.show_user_by_id(user_id);
                    }
                }
                rich_text::InternalLink::Hashtag(hashtag) => {
                    if let Some(chat_history) = self
                        .ancestor(ui::ChatHistory::static_type())
                        .and_downcast::<ui::ChatHistory>()
                    {
                        chat_history.search_for(&hashtag);
                    }
                }
            }
            return glib::Propagation::Stop;
        }

        if let Some(chat_history) = self
            .ancestor(ui::ChatHistory::static_type())
            .and_downcast::<ui::ChatHistory>()
        {
            chat_history.open_telegram_link(uri);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    }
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
