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
    #[properties(wrapper_type = super::ForumTopic)]
    pub(crate) struct ForumTopic {
        #[property(get, set, construct_only)]
        pub(super) chat: glib::WeakRef<model::Chat>,
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<i32>,
        #[property(get)]
        pub(super) name: RefCell<String>,
        #[property(get)]
        pub(super) icon_color: Cell<i32>,
        #[property(get)]
        pub(super) icon_custom_emoji_id: Cell<i64>,
        #[property(get)]
        pub(super) is_general: Cell<bool>,
        #[property(get)]
        pub(super) is_created_by_me: Cell<bool>,
        #[property(get)]
        pub(super) is_closed: Cell<bool>,
        #[property(get)]
        pub(super) is_hidden: Cell<bool>,
        #[property(get)]
        pub(super) is_name_implicit: Cell<bool>,
        #[property(get)]
        pub(super) creation_date: Cell<i32>,
        #[property(get)]
        pub(super) last_message: RefCell<Option<model::Message>>,
        #[property(get)]
        pub(super) order: Cell<i64>,
        #[property(get)]
        pub(super) is_pinned: Cell<bool>,
        #[property(get)]
        pub(super) unread_count: Cell<i32>,
        #[property(get)]
        pub(super) last_read_inbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) last_read_outbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) unread_mention_count: Cell<i32>,
        #[property(get)]
        pub(super) unread_reaction_count: Cell<i32>,
        #[property(get)]
        pub(super) notification_settings: RefCell<model::BoxedChatNotificationSettings>,
        #[property(get)]
        pub(super) draft_message: RefCell<Option<model::BoxedDraftMessage>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopic {
        const NAME: &'static str = "ForumTopic";
        type Type = super::ForumTopic;
    }

    impl ObjectImpl for ForumTopic {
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
    pub(crate) struct ForumTopic(ObjectSubclass<imp::ForumTopic>);
}

impl ForumTopic {
    pub(crate) fn new(chat: &model::Chat, td_topic: tdlib::types::ForumTopic) -> Self {
        let obj: Self = glib::Object::builder()
            .property("chat", chat)
            .property("id", td_topic.info.forum_topic_id)
            .build();

        obj.update_info(td_topic.info);
        obj.set_last_message(
            td_topic
                .last_message
                .map(|message| chat.insert_message(message)),
        );
        obj.set_order(td_topic.order);
        obj.set_pinned(td_topic.is_pinned);
        obj.set_unread_count(td_topic.unread_count);
        obj.set_last_read_inbox_message_id(td_topic.last_read_inbox_message_id);
        obj.set_last_read_outbox_message_id(td_topic.last_read_outbox_message_id);
        obj.set_unread_mention_count(td_topic.unread_mention_count);
        obj.set_unread_reaction_count(td_topic.unread_reaction_count);
        obj.set_notification_settings(model::BoxedChatNotificationSettings(
            td_topic.notification_settings,
        ));
        obj.set_draft_message(td_topic.draft_message.map(model::BoxedDraftMessage));

        obj
    }

    pub(crate) fn chat_(&self) -> model::Chat {
        self.chat().unwrap()
    }

    pub(crate) fn message_topic(&self) -> tdlib::enums::MessageTopic {
        tdlib::enums::MessageTopic::Forum(tdlib::types::MessageTopicForum {
            forum_topic_id: self.id(),
        })
    }

    pub(crate) fn is_visible_in_list(&self) -> bool {
        !(self.is_general() && self.is_hidden())
    }

    /// Returns whether the current user can edit this topic or change whether
    /// it is closed.
    pub(crate) fn can_manage(&self) -> bool {
        self.is_created_by_me() || self.chat_().can_manage_topics()
    }

    /// Returns whether the current user can pin or unpin this topic.
    pub(crate) fn can_pin(&self) -> bool {
        self.chat_().can_manage_topics()
    }

    /// Returns whether the current user can delete this topic.
    pub(crate) fn can_delete(&self) -> bool {
        if self.is_general() {
            return false;
        }

        // TDLib also allows the creator to delete a topic if it has no messages
        // from other users and at most 11 messages. That can't be checked from
        // the topic list, so let the server validate this case.
        self.is_created_by_me() || self.chat_().can_delete_messages()
    }

    pub(crate) fn can_send_messages(&self) -> bool {
        let chat = self.chat_();
        if !chat.can_send_messages() {
            return false;
        }
        if !self.is_closed() {
            return true;
        }

        let Some(supergroup) = chat.chat_type().supergroup().cloned() else {
            return true;
        };

        match supergroup.status().0 {
            tdlib::enums::ChatMemberStatus::Creator(_) => true,
            tdlib::enums::ChatMemberStatus::Administrator(data) => data.rights.can_manage_topics,
            _ => self.is_created_by_me(),
        }
    }

    pub(crate) fn update(&self, td_topic: tdlib::types::ForumTopic) {
        self.update_info(td_topic.info);
        self.set_last_message(
            td_topic
                .last_message
                .map(|message| self.chat_().insert_message(message)),
        );
        self.set_order(td_topic.order);
        self.set_pinned(td_topic.is_pinned);
        self.set_unread_count(td_topic.unread_count);
        self.set_last_read_inbox_message_id(td_topic.last_read_inbox_message_id);
        self.set_last_read_outbox_message_id(td_topic.last_read_outbox_message_id);
        self.set_unread_mention_count(td_topic.unread_mention_count);
        self.set_unread_reaction_count(td_topic.unread_reaction_count);
        self.set_notification_settings(model::BoxedChatNotificationSettings(
            td_topic.notification_settings,
        ));
        self.set_draft_message(td_topic.draft_message.map(model::BoxedDraftMessage));
    }

    pub(crate) fn update_info(&self, info: tdlib::types::ForumTopicInfo) {
        self.set_name(info.name);
        self.set_icon_color(info.icon.color);
        self.set_icon_custom_emoji_id(info.icon.custom_emoji_id);
        self.set_is_general(info.is_general);
        self.set_is_created_by_me(info.is_outgoing);
        self.set_is_closed(info.is_closed);
        self.set_is_hidden(info.is_hidden);
        self.set_is_name_implicit(info.is_name_implicit);
        self.set_creation_date(info.creation_date);
    }

    pub(crate) fn handle_topic_update(&self, update: tdlib::types::UpdateForumTopic) {
        let read_id_advanced =
            update.last_read_inbox_message_id > self.last_read_inbox_message_id();

        self.set_pinned(update.is_pinned);
        self.set_last_read_inbox_message_id(update.last_read_inbox_message_id);
        self.set_last_read_outbox_message_id(update.last_read_outbox_message_id);
        self.set_unread_mention_count(update.unread_mention_count);
        self.set_unread_reaction_count(update.unread_reaction_count);
        self.set_notification_settings(model::BoxedChatNotificationSettings(
            update.notification_settings,
        ));
        self.set_draft_message(update.draft_message.map(model::BoxedDraftMessage));

        // `updateForumTopic` doesn't contain the unread count, so it has to be
        // recomputed when messages were read.
        if read_id_advanced {
            self.recompute_unread_count();
        }
    }

    /// Recomputes the unread count from the messages that are currently cached
    /// for this topic.
    ///
    /// TDLib doesn't include the unread count in `updateForumTopic`, so this is
    /// the only way to clear the count when messages are read, short of
    /// refetching the topic. Messages that were never loaded are not counted;
    /// the count converges with the next full update of the topic.
    fn recompute_unread_count(&self) {
        let chat = self.chat_();
        let read_id = self.last_read_inbox_message_id();
        let topic_id = self.id();
        let is_general = self.is_general();

        let count = chat
            .cached_messages()
            .iter()
            .filter(|m| !m.is_outgoing())
            .filter(|m| m.id() > read_id)
            // Messages of the General topic have no topic id.
            .filter(|m| m.topic_id() == topic_id || (is_general && m.topic_id() == 0))
            .count() as i32;
        self.set_unread_count(count);
    }

    pub(crate) fn set_last_message(&self, last_message: Option<model::Message>) {
        if self.last_message() == last_message {
            return;
        }
        self.imp().last_message.replace(last_message);
        self.notify_last_message();
    }

    fn set_name(&self, name: String) {
        if *self.imp().name.borrow() == name {
            return;
        }
        self.imp().name.replace(name);
        self.notify_name();
    }

    fn set_icon_color(&self, color: i32) {
        if self.icon_color() == color {
            return;
        }
        self.imp().icon_color.set(color);
        self.notify_icon_color();
    }

    fn set_icon_custom_emoji_id(&self, id: i64) {
        if self.icon_custom_emoji_id() == id {
            return;
        }
        self.imp().icon_custom_emoji_id.set(id);
        self.notify_icon_custom_emoji_id();
    }

    fn set_is_general(&self, is_general: bool) {
        if self.is_general() == is_general {
            return;
        }
        self.imp().is_general.set(is_general);
        self.notify_is_general();
    }

    fn set_is_created_by_me(&self, is_created_by_me: bool) {
        if self.is_created_by_me() == is_created_by_me {
            return;
        }
        self.imp().is_created_by_me.set(is_created_by_me);
        self.notify_is_created_by_me();
    }

    fn set_is_closed(&self, is_closed: bool) {
        if self.is_closed() == is_closed {
            return;
        }
        self.imp().is_closed.set(is_closed);
        self.notify_is_closed();
    }

    fn set_is_hidden(&self, is_hidden: bool) {
        if self.is_hidden() == is_hidden {
            return;
        }
        self.imp().is_hidden.set(is_hidden);
        self.notify_is_hidden();
    }

    fn set_is_name_implicit(&self, is_name_implicit: bool) {
        if self.is_name_implicit() == is_name_implicit {
            return;
        }
        self.imp().is_name_implicit.set(is_name_implicit);
        self.notify_is_name_implicit();
    }

    fn set_creation_date(&self, date: i32) {
        if self.creation_date() == date {
            return;
        }
        self.imp().creation_date.set(date);
        self.notify_creation_date();
    }

    pub(crate) fn set_order(&self, order: i64) {
        if self.order() == order {
            return;
        }
        self.imp().order.set(order);
        self.notify_order();
    }

    fn set_pinned(&self, is_pinned: bool) {
        if self.is_pinned() == is_pinned {
            return;
        }
        self.imp().is_pinned.set(is_pinned);
        self.notify_is_pinned();
    }

    pub(crate) fn set_unread_count(&self, unread_count: i32) {
        if self.unread_count() == unread_count {
            return;
        }
        self.imp().unread_count.set(unread_count);
        self.notify_unread_count();
    }

    fn set_last_read_inbox_message_id(&self, id: MessageId) {
        if self.last_read_inbox_message_id() == id {
            return;
        }
        self.imp().last_read_inbox_message_id.set(id);
        self.notify_last_read_inbox_message_id();
    }

    fn set_last_read_outbox_message_id(&self, id: MessageId) {
        if self.last_read_outbox_message_id() == id {
            return;
        }
        self.imp().last_read_outbox_message_id.set(id);
        self.notify_last_read_outbox_message_id();
    }

    fn set_unread_mention_count(&self, count: i32) {
        if self.unread_mention_count() == count {
            return;
        }
        self.imp().unread_mention_count.set(count);
        self.notify_unread_mention_count();
    }

    fn set_unread_reaction_count(&self, count: i32) {
        if self.unread_reaction_count() == count {
            return;
        }
        self.imp().unread_reaction_count.set(count);
        self.notify_unread_reaction_count();
    }

    fn set_notification_settings(
        &self,
        notification_settings: model::BoxedChatNotificationSettings,
    ) {
        if self.notification_settings() == notification_settings {
            return;
        }
        self.imp()
            .notification_settings
            .replace(notification_settings);
        self.notify_notification_settings();
    }

    fn set_draft_message(&self, draft_message: Option<model::BoxedDraftMessage>) {
        if self.draft_message() == draft_message {
            return;
        }
        self.imp().draft_message.replace(draft_message);
        self.notify_draft_message();
    }
}
