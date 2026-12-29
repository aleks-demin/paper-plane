use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::closure;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text;
use crate::rich_text::RichText;
use crate::ui;
use crate::ui::MessageBodyExt;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/text.ui")]
    pub(crate) struct MessageText {
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        pub(super) message: glib::WeakRef<model::Message>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageText {
        const NAME: &'static str = "PaplMessageText";
        type Type = super::MessageText;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageText {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.set_message(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageText {}
}

glib::wrapper! {
    pub(crate) struct MessageText(ObjectSubclass<imp::MessageText>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageText {
    fn message_bubble(&self) -> ui::MessageBubble {
        utils::ancestor::<_, ui::MessageBubble>(self)
    }
}

impl ui::MessageBodyExt for MessageText {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        let mut bindings = imp.bindings.borrow_mut();

        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        let bubble = self.message_bubble();

        // Set content rich-text expression
        let text_binding = model::Message::this_expression("content")
            .chain_closure::<model::BoxedRichText>(closure!(
                |_: model::Message, content: model::BoxedMessageContent| {
                    model::BoxedRichText(format_message_content_rich_text(content.0))
                }
            ))
            .bind(&bubble, "rich-text", Some(message));
        bindings.push(text_binding);

        imp.message.set(Some(message));
        self.notify("message");
    }

    fn clear(&self) {
        let imp = self.imp();

        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }
        imp.message.set(None);
    }
}

fn format_message_content_rich_text(content: tdlib::enums::MessageContent) -> RichText {
    match content {
        tdlib::enums::MessageContent::MessageText(content) => rich_text::parse(&content.text),
        content => {
            let debug = format!("{content:?}");
            let content_type = debug.split('(').next().unwrap_or(&debug);
            log::warn!("Unsupported message content type: {content_type}");
            RichText::from_italic_text(gettext("This message is unsupported"))
        }
    }
}
