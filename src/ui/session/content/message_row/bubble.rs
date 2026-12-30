use std::cell::OnceCell;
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

use crate::i18n::ngettext_f;
use crate::model;
use crate::rich_text::RichText;
use crate::ui;
use crate::utils;

pub(super) const MAX_WIDTH: i32 = 510;
const COMMENTS_AVATAR_SIZE: i32 = 20;
const MAX_COMMENTS_AVATARS: usize = 3;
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
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) thread: glib::WeakRef<model::MessageThread>,
        pub(super) message_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) interaction_info_signal_group: OnceCell<glib::SignalGroup>,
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
        #[template_child]
        pub(super) comments_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) comments_avatars: TemplateChild<gtk::Box>,
        pub(super) comments_avatars_pool: RefCell<Vec<ui::Avatar>>,
        #[template_child]
        pub(super) comments_fallback_icon: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) comments_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) comments_unread_dot: TemplateChild<gtk::Label>,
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
                vec![
                    glib::ParamSpecBoxed::builder::<model::BoxedRichText>("rich-text")
                        .write_only()
                        .build(),
                    glib::ParamSpecObject::builder::<model::MessageThread>("thread")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "rich-text" => {
                    obj.set_rich_text(value.get::<model::BoxedRichText>().unwrap().0.clone())
                }
                "thread" => {
                    let thread = value.get::<Option<model::MessageThread>>().unwrap();
                    obj.set_thread(thread.as_ref());
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "thread" => obj.thread().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            self.message_caption
                .set_indicators(Some(self.indicators.clone()));

            let obj = self.obj();

            let message_signal_group = glib::SignalGroup::new::<model::Message>();
            message_signal_group.connect_notify_local(
                Some("can-get-message-thread"),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| {
                        obj.update_comments_button();
                    }
                ),
            );
            self.message_signal_group.set(message_signal_group).unwrap();

            let interaction_info_signal_group =
                glib::SignalGroup::new::<model::MessageInteractionInfo>();
            for property in ["reply-count", "reply-info"] {
                interaction_info_signal_group.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            obj.update_comments_button();
                        }
                    ),
                );
            }
            self.interaction_info_signal_group
                .set(interaction_info_signal_group)
                .unwrap();

            let mut comments_avatars = Vec::with_capacity(MAX_COMMENTS_AVATARS);
            for _ in 0..MAX_COMMENTS_AVATARS {
                let avatar = ui::Avatar::new();
                avatar.set_size(COMMENTS_AVATAR_SIZE);
                avatar.add_css_class("comments-avatar");
                avatar.set_visible(false);
                self.comments_avatars.append(&avatar);
                comments_avatars.push(avatar);
            }
            self.comments_avatars_pool.replace(comments_avatars);

            self.comments_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.activate_action("message-row.open-thread", None).ok();
                }
            ));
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
        for class in ["outgoing", "with-reply", "with-label", "live-location"] {
            self.remove_css_class(class);
        }

        imp.indicators.clear();
        imp.inline_keyboard.clear();
        imp.reactions.clear();
        imp.suffix_stack.set_visible(false);
        imp.message.set(None);
        imp.message_signal_group
            .get()
            .unwrap()
            .set_target(None::<&model::Message>);
        imp.interaction_info_signal_group
            .get()
            .unwrap()
            .set_target(None::<&model::MessageInteractionInfo>);
        imp.comments_button.set_visible(false);
        imp.comments_avatars.set_visible(false);
        imp.comments_fallback_icon.set_visible(true);
        imp.comments_label.set_label("");
        imp.comments_unread_dot.set_visible(false);
        for avatar in imp.comments_avatars_pool.borrow().iter() {
            avatar.set_item(None);
            avatar.set_visible(false);
            avatar.remove_css_class("overlapped");
        }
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

    pub(crate) fn thread(&self) -> Option<model::MessageThread> {
        self.imp().thread.upgrade()
    }

    pub(crate) fn set_thread(&self, thread: Option<&model::MessageThread>) {
        if self.thread().as_ref() == thread {
            return;
        }

        self.imp().thread.set(thread);
        if let Some(message) = self.imp().message.upgrade() {
            self.update_comments_button();
            self.update_reply_visibility(&message);
        }
        self.notify("thread");
    }

    fn is_thread_root_reply(&self, message: &model::Message) -> bool {
        let Some(thread) = self.thread() else {
            return false;
        };
        let Some(model::BoxedMessageReplyTo(tdlib::enums::MessageReplyTo::Message(reply_to))) =
            message.reply_to()
        else {
            return false;
        };

        if thread.root_chat().is_some_and(|root_chat| {
            (reply_to.chat_id == 0 || reply_to.chat_id == root_chat.id())
                && reply_to.message_id == thread.root_message_id()
        }) {
            return true;
        }

        if let Some(chat) = thread.chat_() {
            if (reply_to.chat_id == 0 || reply_to.chat_id == chat.id())
                && reply_to.message_id == thread.message_thread_id()
            {
                return true;
            }
        }

        false
    }

    fn update_reply_visibility(&self, message: &model::Message) {
        let imp = self.imp();
        let has_reply = matches!(
            message.reply_to(),
            Some(model::BoxedMessageReplyTo(
                tdlib::enums::MessageReplyTo::Message(_)
            ))
        );
        let show_reply = has_reply && !self.is_thread_root_reply(message);

        // Handle MessageReply, reusing the widget when the row is recycled or
        // its content is updated.
        if show_reply {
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

    fn update_comments_button(&self) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            imp.comments_button.set_visible(false);
            return;
        };
        let is_channel_post = matches!(
            message.chat_().chat_type(),
            model::ChatType::Supergroup(data) if data.is_channel()
        );
        let is_discussion = self.thread().is_some();
        let interaction_info = message.interaction_info();
        let count = interaction_info.reply_count();
        let visible =
            !is_discussion && count > 0 && (is_channel_post || message.can_get_message_thread());
        if !visible {
            imp.comments_button.set_visible(false);
            return;
        }

        let count_text = count.to_string();
        let label = ngettext_f(
            "{count} Comment",
            "{count} Comments",
            count,
            &[("count", &count_text)],
        );
        imp.comments_label.set_label(&label);

        let reply_info = interaction_info.reply_info_data();
        let session = message.chat_().session_();
        let mut recent_repliers: Vec<glib::Object> = Vec::new();
        if let Some(reply_info) = &reply_info {
            for sender in &reply_info.recent_replier_ids {
                let item: Option<glib::Object> = match sender {
                    tdlib::enums::MessageSender::User(data) => {
                        session.try_user(data.user_id).map(|user| user.upcast())
                    }
                    tdlib::enums::MessageSender::Chat(data) => {
                        session.try_chat(data.chat_id).map(|chat| chat.upcast())
                    }
                };
                if let Some(item) = item {
                    recent_repliers.push(item);
                    if recent_repliers.len() >= MAX_COMMENTS_AVATARS {
                        break;
                    }
                }
            }
        }

        for (index, avatar) in imp.comments_avatars_pool.borrow().iter().enumerate() {
            if let Some(item) = recent_repliers.get(index) {
                avatar.set_item(Some(item.clone()));
                avatar.set_visible(true);
                if index == 0 {
                    avatar.remove_css_class("overlapped");
                } else {
                    avatar.add_css_class("overlapped");
                }
            } else {
                avatar.set_item(None);
                avatar.set_visible(false);
                avatar.remove_css_class("overlapped");
            }
        }

        let has_avatars = !recent_repliers.is_empty();
        imp.comments_avatars.set_visible(has_avatars);
        imp.comments_fallback_icon.set_visible(!has_avatars);

        // A zero read cursor means the thread was never opened, so don't
        // show the dot until there is a real read position to compare against.
        let has_unread = reply_info.is_some_and(|reply_info| {
            reply_info.last_read_inbox_message_id != 0
                && reply_info.last_message_id != 0
                && reply_info.last_read_inbox_message_id < reply_info.last_message_id
        });
        imp.comments_unread_dot.set_visible(has_unread);
        imp.comments_button.set_visible(true);
    }

    pub(crate) fn update_from_message(&self, message: &model::Message, force_hide_sender: bool) {
        let imp = self.imp();

        {
            imp.message_caption
                .set_session(Some(message.chat_().session_()));
        }
        imp.message.set(Some(message));
        imp.message_signal_group
            .get()
            .unwrap()
            .set_target(Some(message));
        imp.interaction_info_signal_group
            .get()
            .unwrap()
            .set_target(Some(&message.interaction_info()));
        self.update_comments_button();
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

        self.update_reply_visibility(message);

        imp.sender_user
            .replace(show_sender.and_then(|_| sender_label_user(message)));
        imp.sender_label
            .set_cursor_from_name(imp.sender_user.borrow().is_some().then_some("pointer"));

        {
            // Show sender label, if needed
            if let Some(maybe_id) = show_sender {
                let sender_name_expression = message.sender_display_name_expression();
                let sender_binding =
                    sender_name_expression.bind(&*imp.sender_label, "label", glib::Object::NONE);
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
