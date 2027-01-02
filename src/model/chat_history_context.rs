use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use glib::subclass::Signal;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::MessageId;

#[derive(Clone, Debug)]
enum ChatHistoryContextKind {
    Chat {
        chat: model::Chat,
    },
    Topic {
        chat: model::Chat,
        topic: model::ForumTopic,
    },
    Thread {
        thread: model::MessageThread,
        root_chat: model::Chat,
        chat: model::Chat,
    },
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct ChatHistoryContext {
        pub(super) kind: OnceCell<ChatHistoryContextKind>,
        pub(super) unread_count: Cell<i32>,
        pub(super) last_read_inbox_message_id: Cell<MessageId>,
        pub(super) last_message_id: Cell<Option<MessageId>>,
        pub(super) thread_reply_info: RefCell<Option<tdlib::types::MessageReplyInfo>>,
        pub(super) watched_messages: RefCell<Vec<model::Message>>,
        pub(super) signal_groups: RefCell<Vec<glib::SignalGroup>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistoryContext {
        const NAME: &'static str = "ChatHistoryContext";
        type Type = super::ChatHistoryContext;
    }

    impl ObjectImpl for ChatHistoryContext {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("state-changed").build()])
        }

        fn dispose(&self) {
            self.signal_groups.borrow_mut().clear();
            self.watched_messages.borrow_mut().clear();
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatHistoryContext(ObjectSubclass<imp::ChatHistoryContext>);
}

fn thread_reply_matches(
    message_chat_id: i64,
    message_topic: Option<tdlib::enums::MessageTopic>,
    thread_chat_id: i64,
    thread_id: i64,
) -> bool {
    message_chat_id == thread_chat_id
        && matches!(
            message_topic,
            Some(tdlib::enums::MessageTopic::Thread(data))
                if data.message_thread_id == thread_id
        )
}

#[allow(clippy::too_many_arguments)]
fn thread_reply_is_unread(
    message_chat_id: i64,
    message_id: MessageId,
    message_topic: Option<tdlib::enums::MessageTopic>,
    is_outgoing: bool,
    thread_chat_id: i64,
    thread_id: i64,
    last_read_message_id: MessageId,
    last_message_id: MessageId,
) -> bool {
    !is_outgoing
        && message_id > last_read_message_id
        && message_id != thread_id
        && (last_message_id == 0 || message_id <= last_message_id)
        && thread_reply_matches(message_chat_id, message_topic, thread_chat_id, thread_id)
}

fn thread_message_matches(
    message_chat_id: i64,
    message_id: MessageId,
    message_topic: Option<tdlib::enums::MessageTopic>,
    thread_chat_id: i64,
    thread_root_chat_id: i64,
    thread_id: i64,
    thread_root_message_id: MessageId,
) -> bool {
    if message_chat_id == thread_root_chat_id && message_id == thread_root_message_id {
        return true;
    }

    thread_reply_matches(message_chat_id, message_topic, thread_chat_id, thread_id)
}

/// The outcome of fetching a page of messages for a context.
pub(crate) enum FetchPageOutcome {
    /// A page of messages was loaded. `reached_end` is true when the page is
    /// the last one in the requested direction, even if it contains messages
    /// (e.g. the starting messages of a thread).
    Loaded {
        messages: Vec<model::Message>,
        reached_end: bool,
    },
    /// `LocalOnly` found nothing more locally; `LocalThenRemote` may find more.
    LocalExhausted,
    /// There are no more messages in the requested direction.
    End,
}

impl ChatHistoryContext {
    pub(crate) fn for_chat(chat: &model::Chat) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp()
            .kind
            .set(ChatHistoryContextKind::Chat { chat: chat.clone() })
            .unwrap();
        obj.setup_read_state();
        obj
    }

    pub(crate) fn for_topic(chat: &model::Chat, topic: &model::ForumTopic) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp()
            .kind
            .set(ChatHistoryContextKind::Topic {
                chat: chat.clone(),
                topic: topic.clone(),
            })
            .unwrap();
        obj.setup_read_state();
        obj
    }

    pub(crate) fn for_thread(thread: &model::MessageThread) -> Option<Self> {
        let root_chat = thread.root_chat()?;
        let chat = thread.chat_()?;
        let obj: Self = glib::Object::new();
        obj.imp()
            .kind
            .set(ChatHistoryContextKind::Thread {
                thread: thread.clone(),
                root_chat,
                chat,
            })
            .ok()?;
        obj.setup_read_state();
        Some(obj)
    }

    fn kind(&self) -> ChatHistoryContextKind {
        self.imp().kind.get().cloned().unwrap()
    }

    fn update_read_state(
        &self,
        unread_count: i32,
        last_read_inbox_message_id: MessageId,
        last_message_id: Option<MessageId>,
    ) {
        let imp = self.imp();
        let changed = imp.unread_count.get() != unread_count
            || imp.last_read_inbox_message_id.get() != last_read_inbox_message_id
            || imp.last_message_id.get() != last_message_id;
        if !changed {
            return;
        }

        imp.unread_count.set(unread_count);
        imp.last_read_inbox_message_id
            .set(last_read_inbox_message_id);
        imp.last_message_id.set(last_message_id);
        self.emit_by_name::<()>("state-changed", &[]);
    }

    fn setup_read_state(&self) {
        let imp = self.imp();
        match self.kind() {
            ChatHistoryContextKind::Chat { chat } => {
                imp.unread_count.set(chat.unread_count());
                imp.last_read_inbox_message_id
                    .set(chat.last_read_inbox_message_id());
                imp.last_message_id
                    .set(chat.last_message().map(|message| message.id()));

                let group = glib::SignalGroup::new::<model::Chat>();
                for property in ["unread-count", "last-read-inbox-message-id", "last-message"] {
                    group.connect_notify_local(
                        Some(property),
                        clone!(
                            #[weak(rename_to = obj)]
                            self,
                            move |_, _| {
                                obj.refresh_source_state();
                            }
                        ),
                    );
                }
                group.set_target(Some(&chat));
                imp.signal_groups.borrow_mut().push(group);
            }
            ChatHistoryContextKind::Topic { chat: _, topic } => {
                imp.unread_count.set(topic.unread_count());
                imp.last_read_inbox_message_id
                    .set(topic.last_read_inbox_message_id());
                imp.last_message_id
                    .set(topic.last_message().map(|message| message.id()));

                let group = glib::SignalGroup::new::<model::ForumTopic>();
                for property in ["unread-count", "last-read-inbox-message-id", "last-message"] {
                    group.connect_notify_local(
                        Some(property),
                        clone!(
                            #[weak(rename_to = obj)]
                            self,
                            move |_, _| {
                                obj.refresh_source_state();
                            }
                        ),
                    );
                }
                group.set_target(Some(&topic));
                imp.signal_groups.borrow_mut().push(group);
            }
            ChatHistoryContextKind::Thread {
                thread,
                root_chat,
                chat,
            } => {
                let reply_info = thread.reply_info();
                imp.unread_count.set(thread.unread_count());
                imp.last_read_inbox_message_id.set(
                    reply_info
                        .as_ref()
                        .map(|reply_info| reply_info.last_read_inbox_message_id)
                        .unwrap_or(0),
                );
                imp.last_message_id
                    .set(reply_info.as_ref().and_then(|reply_info| {
                        (reply_info.last_message_id != 0).then_some(reply_info.last_message_id)
                    }));
                imp.thread_reply_info.replace(reply_info);

                self.setup_thread_read_watchers(&thread, &root_chat, &chat);
            }
        }
    }

    fn setup_thread_read_watchers(
        &self,
        thread: &model::MessageThread,
        root_chat: &model::Chat,
        chat: &model::Chat,
    ) {
        let imp = self.imp();
        let starting_messages = thread.starting_messages();
        let thread_id = thread.message_thread_id();
        let root_message_id = thread.root_message_id();

        let mut messages = Vec::new();
        if let Some(message) = starting_messages
            .iter()
            .find(|message| message.chat_().id() == chat.id() && message.id() == thread_id)
            .cloned()
            .or_else(|| chat.message(thread_id))
        {
            messages.push(message);
        }
        if let Some(message) = starting_messages
            .iter()
            .find(|message| {
                message.chat_().id() == root_chat.id() && message.id() == root_message_id
            })
            .cloned()
            .or_else(|| root_chat.message(root_message_id))
        {
            if !messages.iter().any(|other| {
                other.chat_().id() == message.chat_().id() && other.id() == message.id()
            }) {
                messages.push(message.clone());
            }
        }

        for message in &messages {
            let group = glib::SignalGroup::new::<model::MessageInteractionInfo>();
            group.connect_notify_local(
                Some("reply-info"),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| {
                        obj.refresh_thread_reply_info();
                    }
                ),
            );
            group.set_target(Some(&message.interaction_info()));
            imp.signal_groups.borrow_mut().push(group);
        }
        imp.watched_messages.borrow_mut().extend(messages);

        let group = glib::SignalGroup::new::<model::Chat>();
        let weak_obj = self.downgrade();
        group.connect_local("new-message", false, move |values: &[glib::Value]| {
            if let Some(obj) = weak_obj.upgrade() {
                if let Some(message) = values
                    .get(1)
                    .and_then(|value| value.get::<model::Message>().ok())
                {
                    obj.handle_thread_new_message(&message);
                }
            }
            None
        });
        let weak_obj = self.downgrade();
        group.connect_local("deleted-message", false, move |values: &[glib::Value]| {
            if let Some(obj) = weak_obj.upgrade() {
                if let Some(message) = values
                    .get(1)
                    .and_then(|value| value.get::<model::Message>().ok())
                {
                    obj.handle_thread_deleted_message(&message);
                }
            }
            None
        });
        group.set_target(Some(chat));
        imp.signal_groups.borrow_mut().push(group);
    }

    fn refresh_source_state(&self) {
        match self.kind() {
            ChatHistoryContextKind::Chat { chat } => {
                self.update_read_state(
                    chat.unread_count(),
                    chat.last_read_inbox_message_id(),
                    chat.last_message().map(|message| message.id()),
                );
            }
            ChatHistoryContextKind::Topic { topic, .. } => {
                self.update_read_state(
                    topic.unread_count(),
                    topic.last_read_inbox_message_id(),
                    topic.last_message().map(|message| message.id()),
                );
            }
            ChatHistoryContextKind::Thread { .. } => {
                self.refresh_thread_reply_info();
            }
        }
    }

    fn refresh_thread_reply_info(&self) {
        let imp = self.imp();
        let best = imp
            .watched_messages
            .borrow()
            .iter()
            .filter_map(|message| message.interaction_info().reply_info_data())
            .max_by_key(|reply_info| {
                (
                    reply_info.last_message_id,
                    reply_info.last_read_inbox_message_id,
                    reply_info.reply_count,
                )
            });
        let Some(reply_info) = best else {
            return;
        };
        self.apply_thread_reply_info(reply_info);
    }

    fn apply_thread_reply_info(&self, reply_info: tdlib::types::MessageReplyInfo) {
        let imp = self.imp();
        let old_reply_info = imp.thread_reply_info.borrow().clone();
        if old_reply_info.as_ref() == Some(&reply_info) {
            return;
        }

        let old_last_read = old_reply_info
            .as_ref()
            .map(|reply_info| reply_info.last_read_inbox_message_id)
            .unwrap_or(0);
        let new_last_read = reply_info.last_read_inbox_message_id;
        let last_message_id = reply_info.last_message_id;

        let unread_count = if new_last_read > old_last_read {
            if last_message_id != 0 && new_last_read >= last_message_id {
                0
            } else {
                self.count_cached_thread_unread(new_last_read, last_message_id)
            }
        } else {
            imp.unread_count.get()
        };

        imp.thread_reply_info.replace(Some(reply_info));
        self.update_read_state(
            unread_count,
            new_last_read,
            (last_message_id != 0).then_some(last_message_id),
        );
    }

    fn handle_thread_new_message(&self, message: &model::Message) {
        if message.is_outgoing() || !self.is_thread_reply(message) {
            return;
        }

        let imp = self.imp();
        if message.id() <= imp.last_read_inbox_message_id.get() {
            return;
        }

        self.update_read_state(
            imp.unread_count.get() + 1,
            imp.last_read_inbox_message_id.get(),
            imp.last_message_id.get(),
        );
    }

    fn handle_thread_deleted_message(&self, message: &model::Message) {
        if message.is_outgoing() || !self.is_thread_reply(message) {
            return;
        }

        let imp = self.imp();
        if message.id() <= imp.last_read_inbox_message_id.get() {
            return;
        }

        self.update_read_state(
            imp.unread_count.get().saturating_sub(1),
            imp.last_read_inbox_message_id.get(),
            imp.last_message_id.get(),
        );
    }

    pub(crate) fn is_thread_reply(&self, message: &model::Message) -> bool {
        let ChatHistoryContextKind::Thread { thread, chat, .. } = self.kind() else {
            return false;
        };
        let thread_id = thread.message_thread_id();

        message.id() != thread_id
            && thread_reply_matches(
                message.chat_().id(),
                message.message_topic(),
                chat.id(),
                thread_id,
            )
    }

    /// Whether the message can be used as a pagination cursor in this
    /// context.
    ///
    /// In a thread only actual replies belong to the thread history message-id
    /// sequence. Starting/root messages are displayed too, but using their id
    /// as `from_message_id` can make TDLib return an empty or mismatched page.
    pub(crate) fn is_pagination_cursor(&self, message: &model::Message) -> bool {
        match self.kind() {
            ChatHistoryContextKind::Thread { .. } => self.is_thread_reply(message),
            _ => self.matches_message(message),
        }
    }

    fn count_cached_thread_unread(&self, last_read: MessageId, last_message_id: MessageId) -> i32 {
        let ChatHistoryContextKind::Thread { thread, chat, .. } = self.kind() else {
            return 0;
        };
        let thread_id = thread.message_thread_id();

        chat.cached_messages()
            .into_iter()
            .filter(|message| {
                thread_reply_is_unread(
                    message.chat_().id(),
                    message.id(),
                    message.message_topic(),
                    message.is_outgoing(),
                    chat.id(),
                    thread_id,
                    last_read,
                    last_message_id,
                )
            })
            .count() as i32
    }

    /// Whether both contexts refer to the same chat, topic or thread.
    pub(crate) fn same_target(&self, other: &Self) -> bool {
        match (self.kind(), other.kind()) {
            (
                ChatHistoryContextKind::Chat { chat: chat_a },
                ChatHistoryContextKind::Chat { chat: chat_b },
            ) => chat_a.id() == chat_b.id(),
            (
                ChatHistoryContextKind::Topic {
                    chat: chat_a,
                    topic: topic_a,
                },
                ChatHistoryContextKind::Topic {
                    chat: chat_b,
                    topic: topic_b,
                },
            ) => chat_a.id() == chat_b.id() && topic_a.id() == topic_b.id(),
            (
                ChatHistoryContextKind::Thread {
                    thread: thread_a,
                    root_chat: root_chat_a,
                    ..
                },
                ChatHistoryContextKind::Thread {
                    thread: thread_b,
                    root_chat: root_chat_b,
                    ..
                },
            ) => {
                root_chat_a.id() == root_chat_b.id()
                    && thread_a.root_message_id() == thread_b.root_message_id()
            }
            _ => false,
        }
    }

    /// The chat whose messages are displayed and where messages are sent.
    pub(crate) fn chat(&self) -> model::Chat {
        match self.kind() {
            ChatHistoryContextKind::Chat { chat } | ChatHistoryContextKind::Topic { chat, .. } => {
                chat
            }
            ChatHistoryContextKind::Thread { chat, .. } => chat,
        }
    }

    /// The chat whose title and photo identify this context in the header.
    pub(crate) fn header_chat(&self) -> model::Chat {
        match self.kind() {
            ChatHistoryContextKind::Thread { root_chat, .. } => root_chat,
            _ => self.chat(),
        }
    }

    pub(crate) fn forum_topic(&self) -> Option<model::ForumTopic> {
        match self.kind() {
            ChatHistoryContextKind::Topic { topic, .. } => Some(topic),
            _ => None,
        }
    }

    pub(crate) fn thread(&self) -> Option<model::MessageThread> {
        match self.kind() {
            ChatHistoryContextKind::Thread { thread, .. } => Some(thread),
            _ => None,
        }
    }

    pub(crate) fn is_chat(&self) -> bool {
        matches!(self.kind(), ChatHistoryContextKind::Chat { .. })
    }

    pub(crate) fn is_thread(&self) -> bool {
        matches!(self.kind(), ChatHistoryContextKind::Thread { .. })
    }

    /// The TDLib topic in which messages are sent and loaded.
    pub(crate) fn message_topic(&self) -> Option<tdlib::enums::MessageTopic> {
        match self.kind() {
            ChatHistoryContextKind::Chat { .. } => None,
            ChatHistoryContextKind::Topic { topic, .. } => Some(topic.message_topic()),
            ChatHistoryContextKind::Thread { thread, .. } => Some(thread.message_topic()),
        }
    }

    /// The chats that must be kept open in TDLib while this context is shown.
    pub(crate) fn chats(&self) -> Vec<model::Chat> {
        match self.kind() {
            ChatHistoryContextKind::Thread {
                root_chat, chat, ..
            } => {
                if root_chat.id() == chat.id() {
                    vec![root_chat]
                } else {
                    vec![root_chat, chat]
                }
            }
            _ => vec![self.chat()],
        }
    }

    /// Whether the message belongs to this context.
    pub(crate) fn matches_message(&self, message: &model::Message) -> bool {
        match self.kind() {
            ChatHistoryContextKind::Chat { .. } => true,
            ChatHistoryContextKind::Topic { topic, .. } => {
                let matches_forum_topic = match message.message_topic() {
                    Some(tdlib::enums::MessageTopic::Forum(data)) => {
                        data.forum_topic_id == topic.id()
                    }
                    _ => false,
                };
                matches_forum_topic || (topic.is_general() && message.topic_id() == 0)
            }
            ChatHistoryContextKind::Thread {
                thread,
                root_chat,
                chat,
            } => thread_message_matches(
                message.chat_().id(),
                message.id(),
                message.message_topic(),
                chat.id(),
                root_chat.id(),
                thread.message_thread_id(),
                thread.root_message_id(),
            ),
        }
    }

    /// The messages from which the thread starts, if any.
    ///
    /// They are older than the thread replies and are returned as the last
    /// page when loading the thread history, the same way a chat history
    /// reaches its oldest messages.
    pub(crate) fn initial_messages(&self) -> Vec<model::Message> {
        match self.kind() {
            ChatHistoryContextKind::Thread { thread, .. } => thread.starting_messages(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn last_message_id(&self) -> Option<MessageId> {
        self.imp().last_message_id.get()
    }

    /// Whether gaps at the newest end can be detected from the chat's last
    /// message.
    pub(crate) fn has_gap_detection(&self) -> bool {
        self.is_chat()
    }

    pub(crate) fn unread_count(&self) -> i32 {
        self.imp().unread_count.get()
    }

    pub(crate) fn last_read_inbox_message_id(&self) -> MessageId {
        self.imp().last_read_inbox_message_id.get()
    }

    pub(crate) fn draft_message(&self) -> Option<model::BoxedDraftMessage> {
        match self.kind() {
            ChatHistoryContextKind::Chat { chat } => chat.draft_message(),
            ChatHistoryContextKind::Topic { topic, .. } => topic.draft_message(),
            ChatHistoryContextKind::Thread { thread, .. } => thread.draft_message(),
        }
    }

    pub(crate) async fn set_draft_message(
        &self,
        draft_message: Option<tdlib::types::DraftMessage>,
    ) -> Result<(), tdlib::types::Error> {
        let chat = self.chat();
        let client_id = chat.session_().client_().id();
        tdlib::functions::set_chat_draft_message(
            chat.id(),
            self.message_topic(),
            draft_message,
            client_id,
        )
        .await
    }

    pub(crate) fn can_send_messages(&self) -> bool {
        match self.kind() {
            ChatHistoryContextKind::Chat { chat } => chat.can_send_messages(),
            ChatHistoryContextKind::Topic { chat, topic } => {
                chat.can_send_messages() && topic.can_send_messages()
            }
            ChatHistoryContextKind::Thread { chat, .. } => chat.can_send_messages(),
        }
    }

    pub(crate) fn supports_sponsored_messages(&self) -> bool {
        match self.kind() {
            ChatHistoryContextKind::Chat { chat } => matches!(
                chat.chat_type(),
                model::ChatType::Supergroup(data) if data.is_channel()
            ),
            _ => false,
        }
    }

    pub(crate) fn view_messages_source(&self) -> Option<tdlib::enums::MessageSource> {
        match self.kind() {
            ChatHistoryContextKind::Chat { .. } => None,
            ChatHistoryContextKind::Topic { .. } => {
                Some(tdlib::enums::MessageSource::ForumTopicHistory)
            }
            ChatHistoryContextKind::Thread { .. } => {
                Some(tdlib::enums::MessageSource::MessageThreadHistory)
            }
        }
    }

    pub(crate) async fn search_messages(
        &self,
        query: &str,
        from_cursor: Option<&str>,
        limit: i32,
    ) -> Result<model::MessageSearchPage, tdlib::types::Error> {
        self.chat()
            .search_messages(query, self.message_topic(), from_cursor, limit)
            .await
    }

    /// Loads a page of messages belonging to this context.
    pub(crate) async fn fetch_page(
        &self,
        from: MessageId,
        offset: i32,
        limit: i32,
        mode: model::FetchMode,
        keep: impl Fn(&model::Message) -> bool,
    ) -> Result<model::FetchPageOutcome, model::ChatHistoryError> {
        match self.kind() {
            ChatHistoryContextKind::Chat { chat } => {
                let local: Vec<model::Message> = chat
                    .get_chat_history(from, offset, limit, true)
                    .await
                    .map_err(model::ChatHistoryError::Tdlib)?
                    .into_iter()
                    .filter(|message| self.matches_message(message) && keep(message))
                    .collect();
                if !local.is_empty() {
                    return Ok(model::FetchPageOutcome::Loaded {
                        messages: local,
                        reached_end: false,
                    });
                }
                if mode == model::FetchMode::LocalOnly {
                    return Ok(model::FetchPageOutcome::LocalExhausted);
                }

                let remote: Vec<model::Message> = chat
                    .get_chat_history(from, offset, limit, false)
                    .await
                    .map_err(model::ChatHistoryError::Tdlib)?
                    .into_iter()
                    .filter(|message| self.matches_message(message) && keep(message))
                    .collect();
                Ok(if remote.is_empty() {
                    model::FetchPageOutcome::End
                } else {
                    model::FetchPageOutcome::Loaded {
                        messages: remote,
                        reached_end: false,
                    }
                })
            }
            ChatHistoryContextKind::Topic { chat, topic } => {
                let messages: Vec<model::Message> = chat
                    .get_forum_topic_history(topic.id(), from, offset, limit)
                    .await
                    .map_err(model::ChatHistoryError::Tdlib)?
                    .into_iter()
                    .filter(|message| self.matches_message(message) && keep(message))
                    .collect();
                Ok(if messages.is_empty() {
                    model::FetchPageOutcome::End
                } else {
                    model::FetchPageOutcome::Loaded {
                        messages,
                        reached_end: false,
                    }
                })
            }
            ChatHistoryContextKind::Thread {
                thread,
                root_chat,
                chat,
            } => {
                let root_message_id = thread.root_message_id();
                let thread_id = thread.message_thread_id();
                log::debug!(
                    "getMessageThreadHistory: root_chat={}, thread_chat={}, root_message_id={root_message_id}, message_thread_id={thread_id}, from={from}, offset={offset}, limit={limit}",
                    root_chat.id(),
                    chat.id(),
                );

                let history_result = root_chat
                    .get_message_thread_history(root_message_id, from, offset, limit)
                    .await;

                let td_messages = match history_result {
                    Ok(messages) => messages,
                    Err(error)
                        if chat.id() != root_chat.id()
                            && error.code == 500
                            && error.message == "Receive messages in an unexpected chat" =>
                    {
                        // TDLib returns this error instead of an empty list when
                        // loading past the oldest reply of a channel post's
                        // comments thread in its linked discussion chat.
                        log::debug!(
                            "Treating TDLib unexpected-chat error as an empty thread history page (root_chat={}, thread_chat={}, root_message_id={root_message_id}, from={from}, offset={offset})",
                            root_chat.id(),
                            chat.id(),
                        );
                        Vec::new()
                    }
                    Err(error) => return Err(model::ChatHistoryError::Tdlib(error)),
                };

                let messages: Vec<model::Message> = td_messages
                    .into_iter()
                    .filter(|message| self.is_thread_reply(message) && keep(message))
                    .collect();
                log::debug!(
                    "getMessageThreadHistory returned {} messages for thread {thread_id}",
                    messages.len(),
                );
                if !messages.is_empty() {
                    return Ok(model::FetchPageOutcome::Loaded {
                        messages,
                        reached_end: false,
                    });
                }

                // `getMessageThreadHistory` returns the replies, while the
                // messages from which the thread starts are older than all of
                // them and are only available from `getMessageThread`.
                if offset >= 0 {
                    let starting_messages = self.initial_messages();
                    if !starting_messages.is_empty() {
                        return Ok(model::FetchPageOutcome::Loaded {
                            messages: starting_messages,
                            reached_end: true,
                        });
                    }
                }

                Ok(model::FetchPageOutcome::End)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tdlib::enums::MessageTopic;
    use tdlib::types::MessageTopicThread;

    use super::*;

    fn thread_topic(message_thread_id: i64) -> MessageTopic {
        MessageTopic::Thread(MessageTopicThread { message_thread_id })
    }

    #[test]
    fn thread_root_message_matches_in_root_chat() {
        assert!(thread_message_matches(100, 10, None, 200, 100, 20, 10,));
    }

    #[test]
    fn thread_root_message_does_not_match_in_another_chat() {
        assert!(!thread_message_matches(200, 11, None, 200, 100, 20, 10,));
    }

    #[test]
    fn thread_reply_matches_in_thread_chat_and_topic() {
        assert!(thread_message_matches(
            200,
            42,
            Some(thread_topic(20)),
            200,
            100,
            20,
            10,
        ));
    }

    #[test]
    fn thread_reply_does_not_match_wrong_topic() {
        assert!(!thread_message_matches(
            200,
            42,
            Some(thread_topic(21)),
            200,
            100,
            20,
            10,
        ));
    }

    #[test]
    fn thread_reply_does_not_match_wrong_chat() {
        assert!(!thread_message_matches(
            300,
            42,
            Some(thread_topic(20)),
            200,
            100,
            20,
            10,
        ));
    }

    #[test]
    fn thread_unread_reply_respects_read_boundary() {
        assert!(!thread_reply_is_unread(
            200,
            42,
            Some(thread_topic(20)),
            false,
            200,
            20,
            42,
            50,
        ));
        assert!(thread_reply_is_unread(
            200,
            43,
            Some(thread_topic(20)),
            false,
            200,
            20,
            42,
            50,
        ));
    }

    #[test]
    fn thread_unread_reply_excludes_outgoing_and_root() {
        assert!(!thread_reply_is_unread(
            200,
            42,
            Some(thread_topic(20)),
            true,
            200,
            20,
            0,
            50,
        ));
        assert!(!thread_reply_is_unread(
            200,
            20,
            Some(thread_topic(20)),
            false,
            200,
            20,
            0,
            50,
        ));
    }

    #[test]
    fn thread_unread_reply_respects_known_last_message() {
        assert!(!thread_reply_is_unread(
            200,
            51,
            Some(thread_topic(20)),
            false,
            200,
            20,
            0,
            50,
        ));
        assert!(thread_reply_is_unread(
            200,
            50,
            Some(thread_topic(20)),
            false,
            200,
            20,
            0,
            50,
        ));
    }
}
