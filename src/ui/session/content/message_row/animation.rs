use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::BinExt;
use glib::clone;
use glib::closure;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text;
use crate::ui;
use crate::ui::MessageBodyExt;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/animation.ui")]
    pub(crate) struct MessageAnimation {
        pub(super) binding: RefCell<Option<gtk::ExpressionWatch>>,
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) animation_tile: RefCell<Option<ui::AnimationTile>>,
        #[template_child]
        pub(super) media_bin: TemplateChild<adw::Bin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageAnimation {
        const NAME: &'static str = "PaplMessageAnimation";
        type Type = super::MessageAnimation;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageAnimation {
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

    impl WidgetImpl for MessageAnimation {}
}

glib::wrapper! {
    pub(crate) struct MessageAnimation(ObjectSubclass<imp::MessageAnimation>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageAnimation {
    fn message_bubble(&self) -> ui::MessageBubble {
        utils::ancestor::<_, ui::MessageBubble>(self)
    }
}

impl ui::MessageBodyExt for MessageAnimation {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }


        if let Some(binding) = imp.binding.take() {
            binding.unwatch();
        }

        if let Some(old_message) = old_message {
            if let Some(handler_id) = imp.handler_id.take() {
                old_message.disconnect(handler_id);
            }
        }

        imp.message.set(Some(message));

        let bubble = self.message_bubble();
        let caption_binding = model::Message::this_expression("content")
            .chain_closure::<model::BoxedRichText>(closure!(
                |_: model::Message, content: model::BoxedMessageContent| {
                    match content.0 {
                        tdlib::enums::MessageContent::MessageAnimation(data) => {
                            model::BoxedRichText(rich_text::parse(&data.caption))
                        }
                        _ => unreachable!(),
                    }
                }
            ))
            .bind(&bubble, "rich-text", Some(message));
        imp.binding.replace(Some(caption_binding));

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_animation(message, &message.content().0);
            }
        ));
        imp.handler_id.replace(Some(handler_id));

        self.update_animation(message, &message.content().0);

        self.notify("message");
    }

    fn clear(&self) {
        let imp = self.imp();

        if let Some(binding) = imp.binding.take() {
            binding.unwatch();
        }
        if let Some(old_message) = imp.message.upgrade() {
            if let Some(handler_id) = imp.handler_id.take() {
                old_message.disconnect(handler_id);
            }
        }
        imp.message.set(None);
    }
}

impl MessageAnimation {
    fn update_animation(&self, message: &model::Message, content: &tdlib::enums::MessageContent) {
        let imp = self.imp();

        let tdlib::enums::MessageContent::MessageAnimation(data) = content else {
            return;
        };

        let existing_tile = imp.animation_tile.borrow().clone();
        let tile = match existing_tile {
            Some(tile) => tile,
            None => {
                let tile = ui::AnimationTile::default();
                imp.media_bin.set_child(Some(&tile));
                imp.animation_tile.replace(Some(tile.clone()));
                tile
            }
        };

        tile.set_fit_mode(true);
        tile.set_animation(&message.chat_().session_(), &data.animation);
        tile.set_has_spoiler(data.has_spoiler);
    }
}
