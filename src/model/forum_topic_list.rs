use std::cell::Cell;
use std::cell::RefCell;

use glib::clone;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::MessageId;
use crate::utils;

const PAGE_SIZE: i32 = 50;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ForumTopicList)]
    pub(crate) struct ForumTopicList {
        #[property(get, set, construct_only)]
        pub(super) chat: glib::WeakRef<model::Chat>,
        #[property(get)]
        pub(super) has_more: Cell<bool>,
        #[property(get)]
        pub(super) loading: Cell<bool>,
        pub(super) topics: RefCell<Vec<model::ForumTopic>>,
        pub(super) next_offset_date: Cell<i32>,
        pub(super) next_offset_message_id: Cell<MessageId>,
        pub(super) next_offset_forum_topic_id: Cell<i32>,
        pub(super) new_message_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicList {
        const NAME: &'static str = "ForumTopicList";
        type Type = super::ForumTopicList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ForumTopicList {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            if let Some(chat) = obj.chat() {
                let handler = chat.connect_new_message(clone!(
                    #[weak]
                    obj,
                    move |_, message| {
                        obj.handle_new_message(message);
                    }
                ));
                self.new_message_handler.replace(Some(handler));
            }
        }

        fn dispose(&self) {
            if let Some(handler) = self.new_message_handler.borrow_mut().take() {
                if let Some(chat) = self.chat.upgrade() {
                    chat.disconnect(handler);
                }
            }
        }
    }

    impl ListModelImpl for ForumTopicList {
        fn item_type(&self) -> glib::Type {
            model::ForumTopic::static_type()
        }

        fn n_items(&self) -> u32 {
            self.topics.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.topics
                .borrow()
                .get(position as usize)
                .map(glib::object::Cast::upcast_ref::<glib::Object>)
                .cloned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ForumTopicList(ObjectSubclass<imp::ForumTopicList>)
        @implements gio::ListModel;
}

impl ForumTopicList {
    pub(crate) fn new(chat: &model::Chat) -> Self {
        glib::Object::builder().property("chat", chat).build()
    }

    fn chat_(&self) -> Option<model::Chat> {
        self.chat()
    }

    fn set_loading(&self, loading: bool) {
        if self.imp().loading.replace(loading) == loading {
            return;
        }
        self.notify_loading();
    }

    fn set_has_more(&self, has_more: bool) {
        if self.imp().has_more.replace(has_more) == has_more {
            return;
        }
        self.notify_has_more();
    }

    fn update_offsets(&self, data: &tdlib::types::ForumTopics) {
        let imp = self.imp();
        imp.next_offset_date.set(data.next_offset_date);
        imp.next_offset_message_id.set(data.next_offset_message_id);
        imp.next_offset_forum_topic_id
            .set(data.next_offset_forum_topic_id);
        self.set_has_more(
            data.next_offset_date != 0
                || data.next_offset_message_id != 0
                || data.next_offset_forum_topic_id != 0,
        );
    }

    fn replace_topics(&self, mut topics: Vec<model::ForumTopic>) {
        topics.retain(|topic| topic.is_visible_in_list());
        sort_topics(&mut topics);

        let old_len = self.imp().topics.borrow().len() as u32;
        let new_len = topics.len() as u32;
        self.imp().topics.replace(topics);

        self.upcast_ref::<gio::ListModel>()
            .items_changed(0, old_len, new_len);
    }

    fn reorder_topics(&self) {
        let mut topics = self.imp().topics.borrow().clone();
        topics.retain(|topic| topic.is_visible_in_list());
        sort_topics(&mut topics);
        let len = topics.len() as u32;
        self.imp().topics.replace(topics);
        self.upcast_ref::<gio::ListModel>()
            .items_changed(0, len, len);
    }

    /// Loads the first page of topics, replacing the current list.
    pub(crate) async fn refresh(&self) -> Result<(), tdlib::types::Error> {
        if self.loading() {
            return Ok(());
        }
        let Some(chat) = self.chat_() else {
            return Ok(());
        };

        self.set_loading(true);

        let result = chat
            .get_forum_topics(String::new(), 0, 0, 0, PAGE_SIZE)
            .await;

        self.set_loading(false);

        match result {
            Ok(data) => {
                self.update_offsets(&data);
                let old_topics = self.imp().topics.borrow().clone();
                let topics = data
                    .topics
                    .into_iter()
                    .map(|td_topic| {
                        let topic_id = td_topic.info.forum_topic_id;
                        if let Some(topic) =
                            old_topics.iter().find(|topic| topic.id() == topic_id)
                        {
                            topic.update(td_topic);
                            topic.clone()
                        } else {
                            model::ForumTopic::new(&chat, td_topic)
                        }
                    })
                    .collect();
                self.replace_topics(topics);
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    /// Loads the next page of topics.
    pub(crate) async fn load_more(&self) -> Result<(), tdlib::types::Error> {
        if self.loading() || !self.has_more() {
            return Ok(());
        }
        let Some(chat) = self.chat_() else {
            return Ok(());
        };

        self.set_loading(true);

        let imp = self.imp();
        let result = chat
            .get_forum_topics(
                String::new(),
                imp.next_offset_date.get(),
                imp.next_offset_message_id.get(),
                imp.next_offset_forum_topic_id.get(),
                PAGE_SIZE,
            )
            .await;

        self.set_loading(false);

        match result {
            Ok(data) => {
                self.update_offsets(&data);
                let existing_ids: Vec<i32> = self
                    .imp()
                    .topics
                    .borrow()
                    .iter()
                    .map(|topic| topic.id())
                    .collect();
                let new_topics: Vec<model::ForumTopic> = data
                    .topics
                    .into_iter()
                    .filter(|td_topic| {
                        !existing_ids.contains(&td_topic.info.forum_topic_id)
                            && !(td_topic.info.is_general && td_topic.info.is_hidden)
                    })
                    .map(|td_topic| model::ForumTopic::new(&chat, td_topic))
                    .collect();

                if !new_topics.is_empty() {
                    let mut topics = self.imp().topics.borrow().clone();
                    topics.extend(new_topics);
                    self.replace_topics(topics);
                }
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    /// Inserts a topic or updates it if it is already in the list.
    pub(crate) fn upsert_topic(&self, td_topic: tdlib::types::ForumTopic) -> model::ForumTopic {
        let chat = self.chat_().expect("ForumTopicList has no chat");
        let topic_id = td_topic.info.forum_topic_id;

        if let Some(topic) = self
            .imp()
            .topics
            .borrow()
            .iter()
            .find(|topic| topic.id() == topic_id)
            .cloned()
        {
            topic.update(td_topic);
            self.reorder_topics();
            return topic;
        }

        let topic = model::ForumTopic::new(&chat, td_topic);
        if topic.is_visible_in_list() {
            let mut topics = self.imp().topics.borrow().clone();
            topics.push(topic.clone());
            self.replace_topics(topics);
        }
        topic
    }

    pub(crate) fn remove_topic(&self, topic_id: i32) {
        let mut topics = self.imp().topics.borrow().clone();
        let Some(position) = topics.iter().position(|topic| topic.id() == topic_id) else {
            return;
        };
        topics.remove(position);
        self.imp().topics.replace(topics);
        self.upcast_ref::<gio::ListModel>()
            .items_changed(position as u32, 1, 0);
    }

    pub(crate) fn handle_topic_update(&self, update: tdlib::types::UpdateForumTopic) {
        let topic_id = update.forum_topic_id;
        let Some(topic) = self.topic_by_id(topic_id) else {
            return;
        };

        let was_pinned = topic.is_pinned();
        topic.handle_topic_update(update);
        if was_pinned != topic.is_pinned() {
            self.reorder_topics();
            // `updateForumTopic` doesn't contain the order of the topic, so it
            // has to be refetched to place the (un)pinned topic correctly.
            self.refresh_topic(topic_id);
        }
    }

    /// Refetches a topic from the server and updates its position in the list.
    fn refresh_topic(&self, topic_id: i32) {
        let Some(chat) = self.chat_() else {
            return;
        };
        utils::spawn(clone!(
            #[weak(rename_to = list)]
            self,
            async move {
                match chat.get_forum_topic(topic_id).await {
                    Ok(td_topic) => {
                        // The topic might have been removed from the list in
                        // the meantime.
                        if let Some(topic) = list.topic_by_id(topic_id) {
                            topic.set_order(td_topic.order);
                            list.reorder_topics();
                        }
                    }
                    Err(err) => {
                        log::warn!("Failed to refetch forum topic: {err:?}");
                    }
                }
            }
        ));
    }

    /// Returns the topic with the specified id, if it is in the list.
    fn topic_by_id(&self, topic_id: i32) -> Option<model::ForumTopic> {
        self.imp()
            .topics
            .borrow()
            .iter()
            .find(|topic| topic.id() == topic_id)
            .cloned()
    }

    pub(crate) fn handle_topic_info_update(&self, info: tdlib::types::ForumTopicInfo) {
        let topic_id = info.forum_topic_id;
        let topic = self
            .imp()
            .topics
            .borrow()
            .iter()
            .find(|topic| topic.id() == topic_id)
            .cloned();
        if let Some(topic) = topic {
            let was_visible = topic.is_visible_in_list();
            topic.update_info(info);
            if was_visible != topic.is_visible_in_list() {
                self.reorder_topics();
            }
        }
    }

    fn handle_new_message(&self, message: model::Message) {
        let topic_id = message.topic_id();
        let topic = self
            .imp()
            .topics
            .borrow()
            .iter()
            .find(|topic| {
                if topic_id == 0 {
                    topic.is_general()
                } else {
                    topic.id() == topic_id
                }
            })
            .cloned();
        if let Some(topic) = topic {
            if !message.is_outgoing() {
                topic.set_unread_count(topic.unread_count() + 1);
            }
            topic.set_last_message(Some(message));
        }
    }
}

fn sort_topics(topics: &mut [model::ForumTopic]) {
    topics.sort_by(|a, b| {
        b.is_pinned()
            .cmp(&a.is_pinned())
            .then_with(|| b.order().cmp(&a.order()))
            .then_with(|| a.id().cmp(&b.id()))
    });
}
