use std::cell::Cell;
use std::cell::RefCell;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/reply.ui")]
    pub(crate) struct MessageReply {
        pub(super) sender_color_class: RefCell<Option<String>>,
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) reply_to_message_id: Cell<i64>,
        pub(super) reply_to_chat_id: Cell<i64>,
        /// Whether the replied message is being fetched.
        pub(super) is_loading: Cell<bool>,
        /// Whether the replied message has been fetched (or is known to not
        /// exist anymore).
        pub(super) is_resolved: Cell<bool>,
        /// Incremented every time the displayed message is reset, so that
        /// results of out-of-date fetches can be discarded.
        pub(super) generation: Cell<u64>,

        #[template_child]
        pub(super) separator: TemplateChild<gtk::Separator>,
        #[template_child]
        pub(super) labels_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) sender_label: TemplateChild<gtk::Label>,
        pub(super) message_label: RefCell<Option<ui::RichTextLabel>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageReply {
        const NAME: &'static str = "PaplMessageReply";
        type Type = super::MessageReply;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);
            klass.set_css_name("messagereply");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageReply {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            let message_label = ui::RichTextLabel::new();
            let inner = message_label.inner();
            inner.set_ellipsize(pango::EllipsizeMode::End);
            inner.set_xalign(0.0);
            inner.set_single_line_mode(true);
            message_label.add_label_class("message");
            message_label.add_label_class("small-body");
            self.labels_box.append(&message_label);
            message_label.set_plain_text(Some(&gettext("Loading…")));
            self.message_label.replace(Some(message_label));

            let gesture = gtk::GestureClick::new();
            gesture.connect_released(clone!(
                #[weak]
                obj,
                move |_, n_press, _, _| {
                    if n_press == 1 {
                        obj.jump_to_replied_message();
                    }
                }
            ));
            obj.add_controller(gesture);
        }

        fn dispose(&self) {
            self.generation.set(self.generation.get() + 1);

            let mut bindings = self.bindings.borrow_mut();
            while let Some(binding) = bindings.pop() {
                binding.unwatch();
            }

            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageReply {
        fn map(&self) {
            self.parent_map();
            self.obj().maybe_load_replied_message();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageReply(ObjectSubclass<imp::MessageReply>)
        @extends gtk::Widget;
}

impl MessageReply {
    pub(crate) fn new(message: &model::Message) -> Self {
        let obj: Self = glib::Object::builder().build();
        obj.set_message(message);
        obj
    }

    pub(crate) fn message(&self) -> Option<model::Message> {
        self.imp().message.upgrade()
    }

    /// Resets the widget so that it no longer displays a message.
    ///
    /// The widget is kept alive so that it can be reused when the row is
    /// recycled.
    pub(crate) fn clear(&self) {
        self.reset();
        self.imp().message.set(None);
    }

    pub(crate) fn set_message(&self, message: &model::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        self.reset();
        imp.message.set(Some(message));

        if self.is_mapped() {
            self.maybe_load_replied_message();
        }
    }

    /// Resets the state associated with the previously displayed message and
    /// shows the loading placeholder.
    fn reset(&self) {
        let imp = self.imp();

        imp.generation.set(imp.generation.get() + 1);
        imp.reply_to_message_id.set(0);
        imp.reply_to_chat_id.set(0);
        imp.is_loading.set(false);
        imp.is_resolved.set(false);

        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        let mut sender_color_class = imp.sender_color_class.borrow_mut();
        if let Some(class) = sender_color_class.take() {
            self.remove_css_class(&class);
        }

        imp.sender_label.set_label("");
        imp.sender_label.set_visible(false);

        if let Some(label) = imp.message_label.borrow().as_ref() {
            label.set_plain_text(Some(&gettext("Loading…")));
        }
    }

    fn maybe_load_replied_message(&self) {
        let imp = self.imp();

        if !self.is_mapped() || imp.is_loading.get() || imp.is_resolved.get() {
            return;
        }

        let Some(message) = self.message() else {
            return;
        };

        let generation = imp.generation.get();
        imp.is_loading.set(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.load_replied_message(message, generation).await;

                let imp = obj.imp();
                if imp.generation.get() == generation {
                    imp.is_loading.set(false);
                }
            }
        ));
    }

    async fn load_replied_message(&self, message: model::Message, generation: u64) {
        let imp = self.imp();
        let is_outgoing = message.is_outgoing();

        match message.reply_to().unwrap().0 {
            tdlib::enums::MessageReplyTo::Message(reply_to) => {
                if imp.generation.get() != generation {
                    return;
                }

                imp.reply_to_message_id.set(reply_to.message_id);
                imp.reply_to_chat_id.set(reply_to.chat_id);

                match message
                    .chat_()
                    .fetch_reply_target(reply_to.chat_id, reply_to.message_id)
                    .await
                {
                    Ok(Some(replied_message)) => {
                        if imp.generation.get() != generation {
                            return;
                        }
                        self.update_from_message(&replied_message, is_outgoing);
                        imp.is_resolved.set(true);
                    }
                    Ok(None) => {
                        if imp.generation.get() != generation {
                            return;
                        }
                        if let Some(label) = imp.message_label.borrow().as_ref() {
                            label.set_plain_text(Some(&gettext("Deleted message")));
                        }
                        imp.is_resolved.set(true);
                    }
                    // A transient error (e.g. no network connection). The fetch
                    // is retried when the widget is mapped again.
                    Err(e) => log::warn!("Error fetching replied message: {e:?}"),
                }
            }
            tdlib::enums::MessageReplyTo::Story(_) => {
                // TODO: Implement story replies
                unimplemented!()
            }
        };
    }

    pub(crate) fn set_max_char_width(&self, n_chars: i32) {
        if let Some(label) = self.imp().message_label.borrow().as_ref() {
            label.inner().set_max_width_chars(n_chars);
        }
        self.imp().sender_label.set_max_width_chars(n_chars);
    }

    /// Asks the chat history to show the replied message.
    fn jump_to_replied_message(&self) {
        let imp = self.imp();

        let message_id = imp.reply_to_message_id.get();
        if message_id == 0 {
            return;
        }

        let Some(message) = self.message() else {
            return;
        };

        let chat = message.chat_();
        let reply_to_chat_id = imp.reply_to_chat_id.get();

        // The replied message can belong to another chat, e.g. for replies to
        // messages in a forwarded message or in channels' comment sections.
        if reply_to_chat_id != 0 && reply_to_chat_id != chat.id() {
            let history = utils::ancestor::<_, ui::ChatHistory>(self);
            history.jump_to_message_in_chat(reply_to_chat_id, message_id);
            return;
        }

        self.activate_action(
            "chat-history.jump-to-message",
            Some(&message_id.to_variant()),
        )
        .unwrap();
    }

    fn update_from_message(&self, replied_message: &model::Message, is_outgoing: bool) {
        let imp = self.imp();
        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        // Remove the previous color css class
        let mut sender_color_class = imp.sender_color_class.borrow_mut();
        if let Some(class) = sender_color_class.take() {
            self.remove_css_class(&class);
        }
        // Show sender label, if needed
        let show_sender = !matches!(
            replied_message.chat_().chat_type(),
            model::ChatType::Supergroup(data) if data.is_channel()
        );
        if show_sender {
            let sender_name_expression = replied_message.sender_name_expression();
            let sender_binding =
                sender_name_expression.bind(&*imp.sender_label, "label", glib::Object::NONE);

            bindings.push(sender_binding);

            if !is_outgoing {
                // Color sender label
                if let model::MessageSender::User(user) = replied_message.sender() {
                    let classes = &[
                        "sender-text-red",
                        "sender-text-orange",
                        "sender-text-violet",
                        "sender-text-green",
                        "sender-text-cyan",
                        "sender-text-blue",
                        "sender-text-pink",
                    ];

                    let color_class = classes[user.id() as usize % classes.len()];
                    self.add_css_class(color_class);

                    *sender_color_class = Some(color_class.into());
                }
            }
            imp.sender_label.set_visible(true);
        } else {
            imp.sender_label.set_label("");
            imp.sender_label.set_visible(false);
        }

        // Set content label expression

        let caption = strings::message_content_preview(replied_message);
        if let Some(label) = imp.message_label.borrow().as_ref() {
            label.set_preview(&caption);
        }
    }
}
