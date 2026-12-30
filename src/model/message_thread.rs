use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::MessageId;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::MessageThread)]
    pub(crate) struct MessageThread {
        #[property(get, set, construct_only)]
        pub(super) root_chat: glib::WeakRef<model::Chat>,
        #[property(get, set, construct_only)]
        pub(super) root_message_id: OnceCell<MessageId>,
        #[property(get)]
        pub(super) chat: glib::WeakRef<model::Chat>,
        #[property(get)]
        pub(super) message_thread_id: Cell<i64>,
        #[property(get)]
        pub(super) unread_count: Cell<i32>,
        #[property(get)]
        pub(super) is_resolved: Cell<bool>,
        pub(super) draft_message: RefCell<Option<model::BoxedDraftMessage>>,
        pub(super) reply_info: RefCell<Option<tdlib::types::MessageReplyInfo>>,
        pub(super) starting_messages: RefCell<Vec<model::Message>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageThread {
        const NAME: &'static str = "MessageThread";
        type Type = super::MessageThread;
    }

    impl ObjectImpl for MessageThread {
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
    pub(crate) struct MessageThread(ObjectSubclass<imp::MessageThread>);
}

impl MessageThread {
    pub(crate) fn new(root_chat: &model::Chat, root_message_id: MessageId) -> Self {
        glib::Object::builder()
            .property("root-chat", root_chat)
            .property("root-message-id", root_message_id)
            .build()
    }

    pub(crate) fn chat_(&self) -> Option<model::Chat> {
        self.chat()
    }

    pub(crate) fn message_topic(&self) -> tdlib::enums::MessageTopic {
        tdlib::enums::MessageTopic::Thread(tdlib::types::MessageTopicThread {
            message_thread_id: self.message_thread_id(),
        })
    }

    pub(crate) fn draft_message(&self) -> Option<model::BoxedDraftMessage> {
        self.imp().draft_message.borrow().clone()
    }

    pub(crate) fn reply_info(&self) -> Option<tdlib::types::MessageReplyInfo> {
        self.imp().reply_info.borrow().clone()
    }

    pub(crate) fn starting_messages(&self) -> Vec<model::Message> {
        self.imp().starting_messages.borrow().clone()
    }

    /// Resolves this thread with TDLib and loads the information about its
    /// discussion chat and starting messages.
    pub(crate) async fn resolve(&self) -> Result<(), tdlib::types::Error> {
        let root_chat = self.root_chat().ok_or_else(|| tdlib::types::Error {
            code: 404,
            message: "The root chat is not available".to_string(),
        })?;
        let root_message_id = self.root_message_id();
        let session = root_chat.session_();
        let client_id = session.client_().id();

        let tdlib::enums::MessageThreadInfo::MessageThreadInfo(info) =
            tdlib::functions::get_message_thread(root_chat.id(), root_message_id, client_id)
                .await?;

        let chat = if info.chat_id == root_chat.id() {
            root_chat.clone()
        } else {
            if session.try_chat(info.chat_id).is_none() {
                tdlib::functions::get_chat(info.chat_id, client_id).await?;
            }
            session
                .wait_for_chat(info.chat_id)
                .await
                .ok_or_else(|| tdlib::types::Error {
                    code: 404,
                    message: "The discussion chat is not available".to_string(),
                })?
        };

        let mut starting_messages = Vec::new();
        for td_message in info.messages {
            let message_chat = if td_message.chat_id == root_chat.id() {
                root_chat.clone()
            } else if td_message.chat_id == chat.id() {
                chat.clone()
            } else {
                match session.try_chat(td_message.chat_id) {
                    Some(message_chat) => message_chat,
                    None => {
                        log::warn!(
                            "Starting message {} of thread {} belongs to unknown chat {}",
                            td_message.id,
                            root_message_id,
                            td_message.chat_id,
                        );
                        continue;
                    }
                }
            };
            starting_messages.push(message_chat.insert_message(td_message));
        }

        let imp = self.imp();
        imp.chat.set(Some(&chat));
        imp.message_thread_id.set(info.message_thread_id);
        imp.unread_count.set(info.unread_message_count);
        imp.draft_message
            .replace(info.draft_message.map(model::BoxedDraftMessage));
        imp.reply_info.replace(info.reply_info);
        imp.starting_messages.replace(starting_messages);
        imp.is_resolved.set(true);

        self.notify("chat");
        self.notify("message-thread-id");
        self.notify("unread-count");
        self.notify("is-resolved");

        Ok(())
    }
}
