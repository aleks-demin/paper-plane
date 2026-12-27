use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use glib::closure;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text;
use crate::ui;
use crate::ui::MediaViewer;
use crate::ui::MessageBodyExt;
use crate::ui::ViewerEntry;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/photo.ui")]
    pub(crate) struct MessagePhoto {
        pub(super) binding: RefCell<Option<gtk::ExpressionWatch>>,
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        #[template_child]
        pub(super) media_tile: TemplateChild<ui::MediaTile>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessagePhoto {
        const NAME: &'static str = "PaplMessagePhoto";
        type Type = super::MessagePhoto;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessagePhoto {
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

    impl WidgetImpl for MessagePhoto {}
}

glib::wrapper! {
    pub(crate) struct MessagePhoto(ObjectSubclass<imp::MessagePhoto>)
        @extends gtk::Widget;
}

impl MessagePhoto {
    fn message_bubble(&self) -> ui::MessageBubble {
        utils::ancestor::<_, ui::MessageBubble>(self)
    }
}

impl ui::MessageBodyExt for MessagePhoto {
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

        // Setup caption expression
        let caption_binding = model::Message::this_expression("content")
            .chain_closure::<model::BoxedRichText>(closure!(
                |_: model::Message, content: model::BoxedMessageContent| {
                    if let tdlib::enums::MessageContent::MessagePhoto(data) = content.0 {
                        model::BoxedRichText(rich_text::parse(&data.caption))
                    } else {
                        unreachable!();
                    }
                }
            ))
            .bind(&bubble, "rich-text", Some(message));
        imp.binding.replace(Some(caption_binding));

        // Load photo
        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_photo(message);
            }
        ));
        imp.handler_id.replace(Some(handler_id));
        self.update_photo(message);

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

impl MessagePhoto {
    fn update_photo(&self, message: &model::Message) {
        if let tdlib::enums::MessageContent::MessagePhoto(data) = message.content().0 {
            let session = message.chat_().session_();
            let media_tile = &*self.imp().media_tile;
            let chat = message.chat_();
            let message_id = message.id();
            let tile_weak = media_tile.downgrade();
            media_tile.set_on_open_callback(move || {
                let Some(tile) = tile_weak.upgrade() else {
                    return;
                };
                let Some(item) = tile.viewer_item() else {
                    return;
                };
                MediaViewer::present(&tile, &chat, vec![ViewerEntry { item, message_id }], 0);
            });
            media_tile.set_fit_mode(true);
            media_tile.set_photo(&session, &data.photo);
            media_tile.set_has_spoiler(data.has_spoiler);
        }
    }
}
