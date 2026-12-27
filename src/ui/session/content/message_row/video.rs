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
use crate::ui::MediaViewer;
use crate::ui::MessageBodyExt;
use crate::ui::ViewerEntry;
use crate::utils;

/// The tile currently hosted by a `MessageVideo` row.
#[derive(Debug)]
enum VideoTile {
    Video(ui::MediaTile),
    Animation(ui::AnimationTile),
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/video.ui")]
    pub(crate) struct MessageVideo {
        pub(super) binding: RefCell<Option<gtk::ExpressionWatch>>,
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) media_tile: RefCell<Option<VideoTile>>,
        #[template_child]
        pub(super) media_bin: TemplateChild<adw::Bin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVideo {
        const NAME: &'static str = "PaplMessageVideo";
        type Type = super::MessageVideo;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageVideo {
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

    impl WidgetImpl for MessageVideo {}
}

glib::wrapper! {
    pub(crate) struct MessageVideo(ObjectSubclass<imp::MessageVideo>)
        @extends gtk::Widget;
}

impl MessageVideo {
    fn message_bubble(&self) -> ui::MessageBubble {
        utils::ancestor::<_, ui::MessageBubble>(self)
    }
}

impl ui::MessageBodyExt for MessageVideo {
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

        log::debug!(
            "Video::set_message: message id={:?} content={:?}",
            message.id(),
            message.content().0,
        );

        let bubble = self.message_bubble();

        // Setup caption expression
        let caption_binding = model::Message::this_expression("content")
            .chain_closure::<model::BoxedRichText>(closure!(
                |_: model::Message, content: model::BoxedMessageContent| {
                    log::debug!("Video caption closure evaluating content={:?}", content.0);
                    match content.0 {
                        tdlib::enums::MessageContent::MessageVideo(data) => {
                            model::BoxedRichText(rich_text::parse(&data.caption))
                        }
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
                obj.update_content(message, &message.content().0, &message.chat_().session_());
            }
        ));
        imp.handler_id.replace(Some(handler_id));

        self.update_content(message, &message.content().0, &message.chat_().session_());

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

impl MessageVideo {
    fn update_content(
        &self,
        message: &model::Message,
        content: &tdlib::enums::MessageContent,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();

        match content {
            tdlib::enums::MessageContent::MessageAnimation(data) => {
                let existing = match imp.media_tile.borrow().as_ref() {
                    Some(VideoTile::Animation(tile)) => Some(tile.clone()),
                    _ => None,
                };
                let tile = match existing {
                    Some(tile) => tile,
                    None => {
                        let tile = ui::AnimationTile::default();
                        imp.media_bin.set_child(Some(&tile));
                        imp.media_tile
                            .replace(Some(VideoTile::Animation(tile.clone())));
                        tile
                    }
                };

                tile.set_fit_mode(true);
                tile.set_animation(session, &data.animation);
                tile.set_has_spoiler(data.has_spoiler);
            }
            tdlib::enums::MessageContent::MessageVideo(data) => {
                let existing = match imp.media_tile.borrow().as_ref() {
                    Some(VideoTile::Video(tile)) => Some(tile.clone()),
                    _ => None,
                };
                let tile = match existing {
                    Some(tile) => tile,
                    None => {
                        let tile = ui::MediaTile::default();
                        imp.media_bin.set_child(Some(&tile));
                        imp.media_tile.replace(Some(VideoTile::Video(tile.clone())));
                        tile
                    }
                };

                let chat = message.chat_();
                let message_id = message.id();
                let tile_weak = tile.downgrade();
                tile.set_on_open_callback(move || {
                    let Some(tile) = tile_weak.upgrade() else {
                        return;
                    };
                    let Some(item) = tile.viewer_item() else {
                        return;
                    };
                    MediaViewer::present(&tile, &chat, vec![ViewerEntry { item, message_id }], 0);
                });
                tile.set_fit_mode(true);
                tile.set_video(session, &data.video);
                tile.set_has_spoiler(data.has_spoiler);
            }
            _ => unreachable!(),
        }
    }
}
