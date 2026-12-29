use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::OnceLock;

use adw::prelude::*;
use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text::RichText;
use crate::ui;
use crate::utils;

pub(super) const MAX_WIDTH: i32 = 510;
const SENDER_COLOR_CLASSES: &[&str] = &[
    "sender-text-red",
    "sender-text-orange",
    "sender-text-violet",
    "sender-text-green",
    "sender-text-cyan",
    "sender-text-blue",
    "sender-text-pink",
];

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/bubble.ui")]
    pub(crate) struct MessageBubble {
        pub(super) sender_color_class: RefCell<Option<String>>,
        pub(super) sender_binding: RefCell<Option<gtk::ExpressionWatch>>,
        pub(super) sender_user: RefCell<Option<model::User>>,
        pub(super) message_reply: RefCell<Option<ui::MessageReply>>,
        pub(super) type_class: RefCell<Option<String>>,
        pub(super) caption_classes: RefCell<Vec<String>>,
        pub(super) sponsored_accent_class: RefCell<Option<String>>,
        #[template_child]
        pub(super) box_: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) sender_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) message_reply_bin: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) body_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) suffix_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) message_caption: TemplateChild<ui::MessageCaption>,
        #[template_child]
        pub(super) indicators: TemplateChild<ui::MessageIndicators>,
        #[template_child]
        pub(super) inline_keyboard: TemplateChild<ui::MessageInlineKeyboard>,
        #[template_child]
        pub(super) reactions: TemplateChild<ui::MessageReactions>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageBubble {
        const NAME: &'static str = "PaplMessageBubble";
        type Type = super::MessageBubble;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagebubble");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageBubble {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecBoxed::builder::<model::BoxedRichText>("rich-text")
                    .write_only()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "rich-text" => {
                    obj.set_rich_text(value.get::<model::BoxedRichText>().unwrap().0.clone())
                }
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            self.message_caption
                .set_indicators(Some(self.indicators.clone()));

            let obj = self.obj();
            let gesture = gtk::GestureClick::builder()
                .button(1)
                .propagation_phase(gtk::PropagationPhase::Capture)
                .build();
            gesture.connect_pressed(clone!(
                #[weak]
                obj,
                move |gesture, _, _, _| {
                    if obj.imp().sender_user.borrow().is_some() {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            ));
            gesture.connect_released(clone!(
                #[weak]
                obj,
                move |_, n_press, _, _| {
                    if n_press == 1 {
                        let user = obj.imp().sender_user.borrow().clone();
                        if let Some(user) = user {
                            obj.open_user(&user);
                        }
                    }
                }
            ));
            self.sender_label.add_controller(gesture);
        }

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageBubble {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            // Limit the widget width
            if orientation == gtk::Orientation::Horizontal {
                let (minimum, natural, minimum_baseline, natural_baseline) =
                    self.box_.measure(orientation, for_size);

                (
                    minimum.min(MAX_WIDTH),
                    natural.min(MAX_WIDTH),
                    minimum_baseline,
                    natural_baseline,
                )
            } else {
                let adjusted_for_size = for_size.min(MAX_WIDTH);
                self.box_.measure(orientation, adjusted_for_size)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.box_.allocate(width, height, baseline, None);
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageBubble(ObjectSubclass<imp::MessageBubble>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBubble {
    pub(crate) fn body_stack(&self) -> gtk::Stack {
        (*self.imp().body_stack).clone()
    }

    pub(crate) fn suffix_stack(&self) -> gtk::Stack {
        (*self.imp().suffix_stack).clone()
    }

    pub(crate) fn set_type_class(&self, class: Option<&str>) {
        let imp = self.imp();

        if imp.type_class.borrow().as_deref() == class {
            return;
        }

        if let Some(old_class) = imp.type_class.take() {
            self.remove_css_class(&old_class);
        }

        if let Some(class) = class {
            self.add_css_class(class);
            imp.type_class.replace(Some(class.into()));
        }
        imp.indicators.invalidate_preferred_size();
    }

    pub(crate) fn set_sponsored_accent_class(&self, class: Option<&str>) {
        let imp = self.imp();

        if imp.sponsored_accent_class.borrow().as_deref() == class {
            return;
        }

        if let Some(old_class) = imp.sponsored_accent_class.take() {
            self.remove_css_class(&old_class);
        }

        if let Some(class) = class {
            self.add_css_class(class);
            imp.sponsored_accent_class.replace(Some(class.into()));
        }
    }

    /// Resets every message-dependent state while keeping the shell reusable.
    pub(crate) fn clear(&self) {
        let imp = self.imp();

        if let Some(binding) = imp.sender_binding.take() {
            binding.unwatch();
        }
        if let Some(class) = imp.sender_color_class.take() {
            imp.sender_label.remove_css_class(&class);
        }
        imp.sender_user.replace(None);
        imp.sender_label.set_cursor_from_name(None);
        imp.sender_label.set_label("");
        imp.sender_label.set_visible(false);

        if let Some(reply) = imp.message_reply.borrow().as_ref() {
            reply.clear();
            reply.set_visible(false);
        }
        if imp.message_reply_bin.child().is_some() {
            imp.message_reply_bin.set_child(gtk::Widget::NONE);
        }

        imp.message_caption.set_rich_text(RichText::default());
        imp.message_caption.set_session(None);
        imp.message_caption.set_visible(false);
        for class in imp.caption_classes.borrow_mut().drain(..) {
            imp.message_caption.remove_label_class(&class);
        }

        self.set_type_class(None);
        self.set_sponsored_accent_class(None);
        for class in [
            "outgoing",
            "with-reply",
            "with-label",
            "live-location",
        ] {
            self.remove_css_class(class);
        }

        imp.indicators.clear();
        imp.inline_keyboard.clear();
        imp.reactions.clear();
        imp.suffix_stack.set_visible(false);
    }

    /// Resets message-dependent state before binding a new message, while
    /// keeping the caption label, session, and cached emoji textures alive.
    pub(crate) fn begin_message_update(&self) {
        let imp = self.imp();

        imp.message_caption.set_visible(false);
        for class in imp.caption_classes.borrow_mut().drain(..) {
            imp.message_caption.remove_label_class(&class);
        }
        self.set_sponsored_accent_class(None);

        for class in ["with-label", "live-location"] {
            if self.has_css_class(class) {
                self.remove_css_class(class);
                if class == "with-label" {
                    imp.indicators.invalidate_preferred_size();
                }
            }
        }
    }

    pub(crate) fn update_from_message(&self, message: &model::Message, force_hide_sender: bool) {
        let imp = self.imp();

        {
            imp.message_caption
                .set_session(Some(message.chat_().session_()));
        }
        {
            imp.indicators.set_message(message.upcast_ref());
        }
        {
            imp.inline_keyboard.set_message(message.clone().upcast());
        }
        {
            imp.reactions.set_message(message.clone().upcast());
        }

        let is_channel = if let model::ChatType::Supergroup(data) = message.chat_().chat_type() {
            data.is_channel()
        } else {
            false
        };

        if message.is_outgoing() && !is_channel {
            self.add_css_class("outgoing");
        } else {
            self.remove_css_class("outgoing");
        }

        if let Some(binding) = imp.sender_binding.take() {
            binding.unwatch();
        }

        let show_sender = if force_hide_sender {
            None
        } else if message.chat_().is_own_chat() {
            if message.is_outgoing() {
                None
            } else {
                Some(message.forward_info().unwrap().origin().id())
            }
        } else if message.is_outgoing() {
            if matches!(message.sender(), model::MessageSender::Chat(_)) {
                Some(Some(message.sender().id()))
            } else {
                None
            }
        } else if matches!(
            message.chat_().chat_type(),
            model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_)
        ) {
            Some(Some(message.sender().id()))
        } else {
            None
        };

        {
            // Handle MessageReply, reusing the widget when the row is recycled or
            // its content is updated.
            if matches!(
                message.reply_to(),
                Some(model::BoxedMessageReplyTo(
                    tdlib::enums::MessageReplyTo::Message(_)
                ))
            ) {
                let reply = {
                    let mut message_reply = imp.message_reply.borrow_mut();
                    if let Some(reply) = message_reply.as_ref() {
                        reply.clone()
                    } else {
                        let reply = ui::MessageReply::new(message);
                        *message_reply = Some(reply.clone());
                        reply
                    }
                };
                reply.set_message(message);

                // FIXME: Do not show message reply when message is being deleted
                reply.set_visible(true);
                if imp.message_reply_bin.child().is_none() {
                    imp.message_reply_bin.set_child(Some(&reply));
                }

                self.add_css_class("with-reply");
            } else {
                if imp.message_reply_bin.child().is_some() {
                    if let Some(reply) = imp.message_reply.borrow().as_ref() {
                        reply.clear();
                        reply.set_visible(false);
                        imp.message_reply_bin.set_child(gtk::Widget::NONE);
                    }
                }

                self.remove_css_class("with-reply");
            }
        }

        imp.sender_user
            .replace(show_sender.and_then(|_| sender_label_user(message)));
        imp.sender_label
            .set_cursor_from_name(imp.sender_user.borrow().is_some().then_some("pointer"));

        {
            // Show sender label, if needed
            if let Some(maybe_id) = show_sender {
                let sender_name_expression = message.sender_display_name_expression();
                let sender_binding = sender_name_expression.bind(
                    &*imp.sender_label,
                    "label",
                    glib::Object::NONE,
                );
                imp.sender_binding.replace(Some(sender_binding));

                self.update_sender_color(maybe_id);

                imp.sender_label.set_visible(true);
            } else {
                if let Some(old_class) = imp.sender_color_class.take() {
                    imp.sender_label.remove_css_class(&old_class);
                }

                imp.sender_label.set_label("");
                imp.sender_label.set_visible(false);
            }
        }
    }

    pub(crate) fn set_rich_text(&self, rich_text: RichText) {
        let imp = self.imp();

        if rich_text.is_empty() {
            if self.has_css_class("with-label") {
                self.remove_css_class("with-label");
                imp.indicators.invalidate_preferred_size();
            }
            if imp.message_caption.is_visible() {
                imp.message_caption.set_visible(false);
            }
        } else {
            if !self.has_css_class("with-label") {
                self.add_css_class("with-label");
                imp.indicators.invalidate_preferred_size();
            }
            imp.message_caption.set_rich_text(rich_text);
            if !imp.message_caption.is_visible() {
                imp.message_caption.set_visible(true);
            }
        }
    }

    pub(crate) fn add_message_caption_class(&self, class: &str) {
        let mut classes = self.imp().caption_classes.borrow_mut();
        if !classes.iter().any(|c| c == class) {
            classes.push(class.into());
            self.imp().message_caption.add_label_class(class);
        }
    }

    fn open_user(&self, user: &model::User) {
        let Some(session) = self
            .ancestor(ui::Session::static_type())
            .and_downcast::<ui::Session>()
        else {
            return;
        };
        session.show_user_page(user);
    }

    fn update_sender_color(&self, sender_id: Option<i64>) {
        let imp = self.imp();

        if let Some(old_class) = imp.sender_color_class.take() {
            imp.sender_label.remove_css_class(&old_class);
        }

        let color_class = SENDER_COLOR_CLASSES[sender_id
            .map(|id| id as usize)
            .unwrap_or_else(|| hash_label(&imp.sender_label.label()) as usize)
            % SENDER_COLOR_CLASSES.len()];

        imp.sender_label.add_css_class(color_class);
        imp.sender_color_class.replace(Some(color_class.into()));
    }
}

fn sender_label_user(message: &model::Message) -> Option<model::User> {
    if message.chat_().is_own_chat() {
        match message.forward_info()?.origin() {
            model::MessageForwardOrigin::User(user) => Some(user),
            _ => None,
        }
    } else {
        match message.sender() {
            model::MessageSender::User(user) => Some(user),
            model::MessageSender::Chat(_) => None,
        }
    }
}

fn hash_label(label: &str) -> i64 {
    let mut hasher = DefaultHasher::new();
    label.hash(&mut hasher);
    hasher.finish() as i64
}
