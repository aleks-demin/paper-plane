use std::cell::OnceCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::MessageId;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::SponsoredMessage)]
    pub(crate) struct SponsoredMessage {
        #[property(get, set, construct_only)]
        pub(super) chat: OnceCell<model::Chat>,
        #[property(get, set, construct_only)]
        pub(super) message_id: OnceCell<MessageId>,
        #[property(get, set, construct_only)]
        pub(super) content: OnceCell<model::BoxedMessageContent>,
        #[property(get, set, construct_only)]
        pub(super) sponsor_label: OnceCell<String>,
        #[property(get, set, construct_only)]
        pub(super) title: OnceCell<String>,
        #[property(get, set, construct_only)]
        pub(super) sponsor_url: OnceCell<String>,
        #[property(get, set, construct_only)]
        pub(super) button_text: OnceCell<String>,
        #[property(get, set, construct_only)]
        pub(super) accent_color_id: OnceCell<i32>,
        #[property(get, set, construct_only)]
        pub(super) background_custom_emoji_id: OnceCell<i64>,
        #[property(get, set, construct_only)]
        pub(super) additional_info: OnceCell<String>,
        #[property(get, set, construct_only)]
        pub(super) is_recommended: OnceCell<bool>,
        #[property(get, set, construct_only)]
        pub(super) can_be_reported: OnceCell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SponsoredMessage {
        const NAME: &'static str = "SponsoredMessage";
        type Type = super::SponsoredMessage;
    }

    impl ObjectImpl for SponsoredMessage {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }
}

glib::wrapper! {
    pub(crate) struct SponsoredMessage(ObjectSubclass<imp::SponsoredMessage>);
}

impl SponsoredMessage {
    fn new(chat: &model::Chat, sponsored_message: tdlib::types::SponsoredMessage) -> Self {
        let sponsor_label = if sponsored_message.sponsor.info.is_empty() {
            sponsored_message.title.clone()
        } else {
            sponsored_message.sponsor.info.clone()
        };
        let sponsor_url = sponsored_message.sponsor.url.clone();

        let obj: Self = glib::Object::builder()
            .property("chat", chat)
            .property("message-id", sponsored_message.message_id)
            .property(
                "content",
                model::BoxedMessageContent(sponsored_message.content),
            )
            .property("sponsor-label", sponsor_label)
            .property("title", sponsored_message.title)
            .property("sponsor-url", sponsor_url)
            .property("button-text", sponsored_message.button_text)
            .property("accent-color-id", sponsored_message.accent_color_id)
            .property(
                "background-custom-emoji-id",
                sponsored_message.background_custom_emoji_id,
            )
            .property("additional-info", sponsored_message.additional_info)
            .property("is-recommended", sponsored_message.is_recommended)
            .property("can-be-reported", sponsored_message.can_be_reported)
            .build();

        obj
    }

    pub(crate) fn chat_(&self) -> model::Chat {
        self.imp().chat.get().unwrap().clone()
    }

    /// Informs TDLib that this sponsored message was clicked.
    pub(crate) fn click(&self, is_media_click: bool, from_fullscreen: bool) {
        let chat = self.chat_();
        let chat_id = chat.id();
        let message_id = self.message_id();
        let client_id = chat.session_().client_().id();

        crate::utils::spawn(async move {
            if let Err(e) = tdlib::functions::click_chat_sponsored_message(
                chat_id,
                message_id,
                is_media_click,
                from_fullscreen,
                client_id,
            )
            .await
            {
                log::warn!("Failed to report a sponsored message click: {e:?}");
            }
        });
    }

    /// Reports this sponsored message to Telegram moderators.
    pub(crate) async fn report(
        &self,
        option_id: String,
    ) -> Result<tdlib::enums::ReportSponsoredResult, tdlib::types::Error> {
        let chat = self.chat_();
        tdlib::functions::report_chat_sponsored_message(
            chat.id(),
            self.message_id(),
            option_id,
            chat.session_().client_().id(),
        )
        .await
    }

    pub(crate) async fn request(chat: &model::Chat) -> Result<Option<Self>, tdlib::types::Error> {
        tdlib::functions::get_chat_sponsored_messages(chat.id(), chat.session_().client_().id())
            .await
            .map(
                |tdlib::enums::SponsoredMessages::SponsoredMessages(mut sponsored_messages)| {
                    sponsored_messages
                        .messages
                        .pop()
                        .map(|sponsored_message| Self::new(chat, sponsored_message))
                },
            )
    }
}
