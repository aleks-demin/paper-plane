use std::cell::Cell;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::OnceLock;

use gio::prelude::*;
use gio::subclass::prelude::*;
use glib::clone;
use glib::subclass::Signal;
use gtk::gio;
use gtk::glib;
use thiserror::Error;

use crate::model;
use crate::types::MessageId;

/// The maximum number of newer messages TDLib can return in a single
/// `getChatHistory` request through a negative offset.
const MAX_NEWER_MESSAGES: i32 = 99;

/// The number of newer messages requested when loading a window of messages
/// around the anchor. The rest of the request limit is filled with older
/// messages, so that the window is balanced.
const AROUND_NEWER_MESSAGES: i32 = 50;

/// The number of messages appended at once when loading a page progressively.
/// Small enough to keep one frame's row binding work short, large enough to
/// avoid excessive model notifications.
const PAGE_CHUNK_SIZE: usize = 8;

/// How a history page is fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FetchMode {
    /// Only read TDLib's local database. Used for the first paint.
    LocalOnly,
    /// Read the local database first; ask the server only if it has nothing.
    LocalThenRemote,
}

/// The outcome of loading a history page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadOutcome {
    /// `n` new messages were loaded.
    Loaded(usize),
    /// `LocalOnly` found nothing more locally; `LocalThenRemote` may find more.
    LocalExhausted,
    /// The server confirmed there are no more messages in this direction.
    End,
}

#[derive(Error, Debug)]
pub(crate) enum ChatHistoryError {
    #[error("The chat history is already loading messages")]
    AlreadyLoading,
    #[error("TDLib error: {0:?}")]
    Tdlib(tdlib::types::Error),
}

/// The outcome of integrating a message into its media album.
enum AlbumHandling {
    /// The message must be inserted into the list as a normal row.
    Row,
    /// The message was merged into its album, which is already displayed by
    /// the row of its representative. Nothing must be inserted.
    Merged,
    /// The message was merged into its album and the row of `replaced` must
    /// be replaced with one on behalf of `representative`.
    Promoted {
        replaced: model::Message,
        representative: model::Message,
    },
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatHistoryModel {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic: glib::WeakRef<model::ForumTopic>,
        pub(super) is_loading_older: Cell<bool>,
        pub(super) is_loading_newer: Cell<bool>,
        /// The message id from which the initial messages are loaded.
        pub(super) anchor: Cell<MessageId>,
        /// Whether this history is anchored at the last read message of a chat
        /// with unread messages.
        pub(super) is_unread_anchor: Cell<bool>,
        /// Whether all the messages newer than the loaded ones are already in
        /// the list.
        pub(super) at_newest: Cell<bool>,
        /// Whether the oldest message of the chat was already reached.
        pub(super) reached_oldest: Cell<bool>,
        /// Whether the initial fill of this history has finished.
        pub(super) initial_fill_done: Cell<bool>,
        pub(super) list: RefCell<VecDeque<model::ChatHistoryItem>>,
        /// Messages that arrived while `at_newest` was false. They are added to
        /// the list once the messages newer than the loaded ones are loaded.
        pub(super) pending_new_messages: RefCell<VecDeque<model::Message>>,
        /// The media albums that are currently displayed in the list, keyed by
        /// their TDLib media album id.
        ///
        /// The album is displayed by the row of its *representative*, which is
        /// always its oldest message. The other members of the album are not
        /// part of the list; they are owned by the album itself. This map holds
        /// the only strong references to the albums, so entries must be removed
        /// when their album is not displayed anymore.
        pub(super) albums: RefCell<HashMap<i64, model::MediaAlbum>>,
        pub(super) handlers: RefCell<Vec<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistoryModel {
        const NAME: &'static str = "ChatHistoryModel";
        type Type = super::ChatHistoryModel;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatHistoryModel {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("gap-detected").build()])
        }

        fn dispose(&self) {
            if let Some(chat) = self.chat.upgrade() {
                for handler in self.handlers.borrow_mut().drain(..) {
                    chat.disconnect(handler);
                }
            }
        }
    }

    impl ListModelImpl for ChatHistoryModel {
        fn item_type(&self) -> glib::Type {
            model::ChatHistoryItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(glib::object::Cast::upcast_ref::<glib::Object>)
                .cloned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatHistoryModel(ObjectSubclass<imp::ChatHistoryModel>)
        @implements gio::ListModel;
}

impl ChatHistoryModel {
    /// Creates a `ChatHistoryModel` for the specified chat.
    ///
    /// If the chat has unread messages, the history is anchored at the last
    /// read message, so that the messages are loaded around it instead of the
    /// last message of the chat.
    pub(crate) fn new(chat: &model::Chat, topic: Option<&model::ForumTopic>) -> Self {
        let unread_count = topic
            .map(|t| t.unread_count())
            .unwrap_or_else(|| chat.unread_count());
        let anchor = if unread_count > 0 {
            topic
                .map(|t| t.last_read_inbox_message_id())
                .unwrap_or_else(|| chat.last_read_inbox_message_id())
        } else {
            0
        };

        log::debug!(
            "Creating chat history model for chat {} topic {:?} (unread_count = {}, anchor = {}, at_newest = {})",
            chat.id(),
            topic.map(|t| t.id()),
            unread_count,
            anchor,
            anchor == 0,
        );

        Self::with_anchor(chat, topic, anchor, anchor != 0, anchor == 0)
    }

    /// Creates a `ChatHistoryModel` for the specified chat, anchored at the
    /// newest message of the chat, even if it has unread messages.
    pub(crate) fn new_at_newest(chat: &model::Chat, topic: Option<&model::ForumTopic>) -> Self {
        log::debug!(
            "Creating chat history model for chat {} topic {:?} (anchor = 0, at_newest = true)",
            chat.id(),
            topic.map(|t| t.id()),
        );

        Self::with_anchor(chat, topic, 0, false, true)
    }

    /// Creates a `ChatHistoryModel` for the specified chat, anchored at the
    /// message with the specified id.
    ///
    /// This can be used to show a specific message of a chat, e.g. when
    /// jumping to a replied message, without having to load the whole history
    /// in between.
    pub(crate) fn new_for_message(
        chat: &model::Chat,
        topic: Option<&model::ForumTopic>,
        message_id: MessageId,
    ) -> Self {
        Self::with_anchor(chat, topic, message_id, false, false)
    }

    /// Creates a `ChatHistoryModel` for the specified chat, anchored at the
    /// message with the specified id, optionally marking the anchor as the
    /// last read message of a chat with unread messages.
    pub(crate) fn new_anchored(
        chat: &model::Chat,
        topic: Option<&model::ForumTopic>,
        message_id: MessageId,
        is_unread_anchor: bool,
    ) -> Self {
        log::debug!(
            "Creating chat history model for chat {} topic {:?} (anchor = {message_id}, is_unread_anchor = {is_unread_anchor})",
            chat.id(),
            topic.map(|t| t.id()),
        );

        Self::with_anchor(chat, topic, message_id, is_unread_anchor, false)
    }

    fn with_anchor(
        chat: &model::Chat,
        topic: Option<&model::ForumTopic>,
        anchor: MessageId,
        is_unread_anchor: bool,
        at_newest: bool,
    ) -> Self {
        let obj: ChatHistoryModel = glib::Object::new();

        let imp = obj.imp();
        imp.chat.set(Some(chat));
        imp.topic.set(topic);
        imp.anchor.set(anchor);
        imp.is_unread_anchor.set(is_unread_anchor);
        imp.at_newest.set(at_newest);

        chat.set_history(&obj);

        imp.handlers
            .borrow_mut()
            .push(chat.connect_new_message(clone!(
                #[weak]
                obj,
                move |_, message| {
                    obj.handle_new_message(message);
                }
            )));
        imp.handlers
            .borrow_mut()
            .push(chat.connect_deleted_message(clone!(
                #[weak]
                obj,
                move |_, message| {
                    obj.handle_deleted_message(message);
                }
            )));
        if topic.is_none() {
            imp.handlers
                .borrow_mut()
                .push(chat.connect_last_message_notify(clone!(
                    #[weak]
                    obj,
                    move |chat| {
                        obj.check_newest_gap(chat.last_message());
                    }
                )));
        }

        obj
    }

    fn check_newest_gap(&self, last: Option<model::Message>) {
        let imp = self.imp();

        // During the initial fill, or with an empty list, `newest_loaded_id`
        // is meaningless.
        if !imp.initial_fill_done.get() || !self.at_newest() {
            return;
        }
        let Some(last) = last else {
            return;
        };
        let Some(newest_loaded) = self.newest_loaded_id() else {
            return;
        };

        if last.id() > newest_loaded && !self.contains(last.id()) {
            // The newest message wasn't delivered through `new-message`, so
            // there may be a gap between it and the loaded window.
            log::debug!(
                "Gap detected at the newest end (newest_loaded = {newest_loaded}, last_message = {})",
                last.id(),
            );
            imp.at_newest.set(false);
            self.emit_by_name::<()>("gap-detected", &[]);
        }
    }

    pub(crate) fn connect_gap_detected<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("gap-detected", true, move |values| {
            let obj = values[0].get().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.upgrade()
    }

    fn message_matches_topic(topic: &model::ForumTopic, message: &model::Message) -> bool {
        let topic_id = message.topic_id();
        topic_id == topic.id() || (topic.is_general() && topic_id == 0)
    }

    fn matches_topic(&self, message: &model::Message) -> bool {
        match self.topic() {
            Some(topic) => Self::message_matches_topic(&topic, message),
            None => true,
        }
    }

    fn last_message(&self) -> Option<model::Message> {
        match self.topic() {
            Some(topic) => topic.last_message(),
            None => self.chat().last_message(),
        }
    }

    /// Fetches a page of messages, preferring TDLib's local database.
    ///
    /// The outer error is a TDLib failure. The inner error is a `LoadOutcome`
    /// other than `Loaded`.
    async fn fetch_page(
        &self,
        from: MessageId,
        offset: i32,
        limit: i32,
        mode: FetchMode,
        keep: impl Fn(&model::Message) -> bool,
    ) -> Result<Result<Vec<model::Message>, LoadOutcome>, ChatHistoryError> {
        let chat = self.chat();
        let topic = self.topic();
        let filter = |messages: Vec<model::Message>| -> Vec<model::Message> {
            messages
                .into_iter()
                .filter(|m| {
                    keep(m)
                        && topic
                            .as_ref()
                            .is_none_or(|t| Self::message_matches_topic(t, m))
                })
                .collect()
        };

        if let Some(topic) = self.topic() {
            // TDLib doesn't expose a local-only variant of
            // getForumTopicHistory, so every page is fetched from the
            // server. The first call fills the local cache for subsequent
            // requests.
            let messages = filter(
                chat.get_forum_topic_history(topic.id(), from, offset, limit)
                    .await
                    .map_err(ChatHistoryError::Tdlib)?,
            );
            return Ok(if messages.is_empty() {
                Err(LoadOutcome::End)
            } else {
                Ok(messages)
            });
        }

        let local = filter(
            chat.get_chat_history(from, offset, limit, true)
                .await
                .map_err(ChatHistoryError::Tdlib)?,
        );
        if !local.is_empty() {
            return Ok(Ok(local));
        }
        if mode == FetchMode::LocalOnly {
            return Ok(Err(LoadOutcome::LocalExhausted));
        }

        let remote = filter(
            chat.get_chat_history(from, offset, limit, false)
                .await
                .map_err(ChatHistoryError::Tdlib)?,
        );
        Ok(if remote.is_empty() {
            Err(LoadOutcome::End)
        } else {
            Ok(remote)
        })
    }

    /// Returns the id of the newest loaded message, taking into account that
    /// an album row displays its oldest message while newer members of the
    /// album may already be loaded.
    fn newest_loaded_id(&self) -> Option<MessageId> {
        let list = self.imp().list.borrow();
        let message = list.front()?.message()?;

        Some(match message.media_album() {
            Some(album) => album.last_message_id().unwrap_or_else(|| message.id()),
            None => message.id(),
        })
    }

    /// Whether the message with the specified id is already loaded in this
    /// history.
    fn contains(&self, message_id: MessageId) -> bool {
        self.find_message_position(message_id).is_some()
    }

    /// Returns the position of the loaded message closest to the specified id:
    /// the newest loaded message with an id less than or equal to it,
    /// otherwise the oldest loaded message.
    pub(crate) fn nearest_position(&self, message_id: MessageId) -> Option<u32> {
        let list = self.imp().list.borrow();
        let mut oldest_position = None;

        for (index, item) in list.iter().enumerate() {
            if let Some(message) = item.message() {
                if message.id() <= message_id {
                    return Some(index as u32);
                }
                oldest_position = Some(index as u32);
            }
        }

        oldest_position
    }

    fn mark_at_newest(&self) {
        let imp = self.imp();
        if !imp.at_newest.get() {
            imp.at_newest.set(true);
            self.flush_pending_new_messages();
        }
    }

    /// Loads older messages from this chat history.
    pub(crate) async fn load_older_messages(
        &self,
        limit: i32,
        mode: FetchMode,
        progressive: bool,
    ) -> Result<LoadOutcome, ChatHistoryError> {
        let imp = self.imp();

        if imp.is_loading_older.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }
        if imp.reached_oldest.get() {
            return Ok(LoadOutcome::End);
        }

        let from_message_id = imp
            .list
            .borrow()
            .iter()
            .rev()
            .find_map(|item| item.message())
            .map(|m| m.id())
            .unwrap_or(imp.anchor.get());

        log::debug!(
            "load_older_messages: from_message_id = {from_message_id}, limit = {limit}, mode = {mode:?}"
        );

        imp.is_loading_older.set(true);

        let result = self
            .fetch_page(from_message_id, 0, limit, mode, |m| {
                from_message_id == 0 || m.id() < from_message_id
            })
            .await;

        let messages = match result {
            Err(err) => {
                imp.is_loading_older.set(false);
                return Err(err);
            }
            Ok(Ok(messages)) => messages,
            Ok(Err(outcome)) => {
                imp.is_loading_older.set(false);
                log::debug!("load_older_messages: outcome = {outcome:?}");
                if outcome == LoadOutcome::End {
                    imp.reached_oldest.set(true);
                }
                return Ok(outcome);
            }
        };

        let count = messages.len();
        if progressive {
            self.append_progressively(messages).await;
        } else {
            self.append(messages);
        }
        imp.is_loading_older.set(false);
        log::debug!("load_older_messages: appended {count} messages");
        Ok(LoadOutcome::Loaded(count))
    }

    /// Loads a window of messages around the anchor of this chat history.
    pub(crate) async fn load_around_anchor(
        &self,
        mode: FetchMode,
    ) -> Result<LoadOutcome, ChatHistoryError> {
        let imp = self.imp();

        if imp.is_loading_older.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }

        debug_assert!(
            imp.list.borrow().is_empty(),
            "load_around_anchor is only valid on a fresh chat history model"
        );

        let anchor = imp.anchor.get();

        log::debug!(
            "load_around_anchor: anchor = {anchor}, newer_limit = {AROUND_NEWER_MESSAGES}, older_limit = {}, mode = {mode:?}",
            AROUND_NEWER_MESSAGES * 2,
        );

        imp.is_loading_older.set(true);

        let result = self
            .fetch_page(
                anchor,
                -AROUND_NEWER_MESSAGES,
                AROUND_NEWER_MESSAGES * 2,
                mode,
                |_| true,
            )
            .await;

        imp.is_loading_older.set(false);

        let messages = match result? {
            Ok(messages) => messages,
            Err(outcome) => {
                if outcome == LoadOutcome::LocalExhausted && mode == FetchMode::LocalOnly {
                    // The window around the anchor may not be cached, while the
                    // anchor itself is. Show it instead of making the first
                    // paint wait for the server.
                    if let Some(message) = self.chat().fetch_message_local(anchor).await {
                        if !self.matches_topic(&message) {
                            return Ok(LoadOutcome::LocalExhausted);
                        }
                        let is_last = self
                            .last_message()
                            .is_some_and(|last| last.id() == message.id());
                        self.insert(message);
                        if is_last {
                            self.mark_at_newest();
                        }
                        log::debug!("load_around_anchor: loaded only the cached anchor");
                        return Ok(LoadOutcome::Loaded(1));
                    }
                }
                log::debug!("load_around_anchor: outcome = {outcome:?}");
                return Ok(outcome);
            }
        };

        let count = messages.len();
        let reached_newest = self
            .last_message()
            .is_some_and(|last| messages.iter().any(|m| m.id() == last.id()));

        self.append(messages);
        if reached_newest {
            self.mark_at_newest();
        }

        let mut added = count;
        // Depending on the TDLib version, `getChatHistory` might not return the
        // message with the id `anchor` itself.
        if self.find_message_position(anchor).is_none() {
            let anchor_message = match mode {
                FetchMode::LocalOnly => self.chat().fetch_message_local(anchor).await,
                FetchMode::LocalThenRemote => match self.chat().fetch_message(anchor).await {
                    Ok(message) => Some(message),
                    Err(e) => {
                        // A missing anchor is not fatal: the message may have
                        // been deleted or not be cached yet.
                        log::debug!("load_around_anchor: couldn't fetch anchor {anchor}: {e:?}");
                        None
                    }
                },
            };

            if let Some(message) = anchor_message {
                if !self.matches_topic(&message) {
                    log::debug!("load_around_anchor: anchor {anchor} doesn't belong to this topic");
                    return Ok(LoadOutcome::Loaded(added));
                }
                let is_last = self
                    .last_message()
                    .is_some_and(|last| last.id() == message.id());
                self.insert(message);
                added += 1;
                if is_last {
                    self.mark_at_newest();
                }
            }
        }

        log::debug!(
            "load_around_anchor: appended {added} messages, reached_newest = {reached_newest}, at_newest = {}",
            imp.at_newest.get(),
        );

        Ok(LoadOutcome::Loaded(added))
    }

    /// Loads messages that are newer than the newest loaded message.
    pub(crate) async fn load_newer_messages(
        &self,
        limit: i32,
        mode: FetchMode,
        progressive: bool,
    ) -> Result<LoadOutcome, ChatHistoryError> {
        let imp = self.imp();

        if imp.at_newest.get() {
            return Ok(LoadOutcome::End);
        }
        if imp.is_loading_newer.get() {
            return Err(ChatHistoryError::AlreadyLoading);
        }

        let newest_message_id = self.newest_loaded_id().unwrap_or(imp.anchor.get());
        let limit = limit.clamp(1, MAX_NEWER_MESSAGES);

        log::debug!(
            "load_newer_messages: newest_message_id = {newest_message_id}, limit = {limit}, mode = {mode:?}"
        );

        imp.is_loading_newer.set(true);

        let result = self
            .fetch_page(newest_message_id, -limit, limit + 1, mode, |m| {
                m.id() > newest_message_id
            })
            .await;

        let messages = match result {
            Err(err) => {
                imp.is_loading_newer.set(false);
                return Err(err);
            }
            Ok(Ok(messages)) => messages,
            Ok(Err(outcome)) => {
                imp.is_loading_newer.set(false);
                if outcome == LoadOutcome::End {
                    self.mark_at_newest();
                    log::debug!("load_newer_messages: no newer messages, at_newest = true");
                } else {
                    log::debug!("load_newer_messages: outcome = {outcome:?}");
                }
                return Ok(outcome);
            }
        };

        let count = messages.len();
        if progressive {
            let chunks = chunk_messages(messages, PAGE_CHUNK_SIZE);
            let mut first = true;
            for chunk in chunks.into_iter().rev() {
                if !first {
                    glib::timeout_future(std::time::Duration::from_millis(1)).await;
                }
                first = false;
                self.prepend(chunk);
            }
        } else {
            self.prepend(messages);
        }
        imp.is_loading_newer.set(false);

        log::debug!("load_newer_messages: prepended {count} messages");
        Ok(LoadOutcome::Loaded(count))
    }

    fn items_changed(&self, position: u32, removed: u32, added: u32) {
        let imp = self.imp();

        // Insert day dividers where needed
        let added = {
            let position = position as usize;
            let added = added as usize;

            let mut list = imp.list.borrow_mut();
            let mut previous_timestamp = if position + added < list.len() {
                list.get(position + added)
                    .and_then(|item| item.message_timestamp())
            } else {
                None
            };
            let mut dividers: Vec<(usize, model::ChatHistoryItem)> = vec![];

            for (index, current) in list.range(position..position + added).enumerate().rev() {
                if let Some(current_timestamp) = current.message_timestamp() {
                    if Some(current_timestamp.ymd()) != previous_timestamp.as_ref().map(|t| t.ymd())
                    {
                        let divider_pos = position + index + 1;
                        dividers.push((
                            divider_pos,
                            model::ChatHistoryItem::for_day_divider(current_timestamp.clone()),
                        ));
                        previous_timestamp = Some(current_timestamp);
                    }
                }
            }

            let dividers_len = dividers.len();
            for (position, item) in dividers {
                list.insert(position, item);
            }

            (added + dividers_len) as u32
        };

        // Check and remove no more needed day divider after removing messages
        let removed = {
            let mut removed = removed as usize;

            if removed > 0 {
                let mut list = imp.list.borrow_mut();
                let position = position as usize;
                let item_before_removed = list.get(position);

                if let Some(model::ChatHistoryItemType::DayDivider(_)) =
                    item_before_removed.map(|i| i.type_())
                {
                    let item_after_removed = if position > 0 {
                        list.get(position - 1)
                    } else {
                        None
                    };

                    match item_after_removed.map(|item| item.type_()) {
                        None | Some(model::ChatHistoryItemType::DayDivider(_)) => {
                            // The message was already removed by `remove()`,
                            // so the divider that was below it has shifted to
                            // `position` itself.
                            list.remove(position);

                            removed += 1;
                        }
                        _ => {}
                    }
                }
            }

            removed as u32
        };

        // Check and remove no more needed day divider after adding messages
        let (position, removed) = {
            let mut removed = removed;
            let mut position = position as usize;

            if added > 0 && position > 0 {
                let mut list = imp.list.borrow_mut();
                let last_added_timestamp = list.get(position).unwrap().message_timestamp().unwrap();
                let next_item = list.get(position - 1);

                if let Some(model::ChatHistoryItemType::DayDivider(date)) =
                    next_item.map(|item| item.type_())
                {
                    if date.ymd() == last_added_timestamp.ymd() {
                        list.remove(position - 1);

                        removed += 1;
                        position -= 1;
                    }
                }
            }

            (position as u32, removed)
        };

        #[cfg(debug_assertions)]
        {
            let len = imp.list.borrow().len() as u32;
            debug_assert!(
                position + added <= len,
                "items_changed({position}, {removed}, {added}): position + added ({}) exceeds n_items ({len})",
                position + added
            );
        }

        self.emit_items_changed(position, removed, added);
    }

    fn emit_items_changed(&self, position: u32, removed: u32, added: u32) {
        self.upcast_ref::<gio::ListModel>()
            .items_changed(position, removed, added);
    }

    fn push_front(&self, message: model::Message) {
        match self.handle_album_message(&message) {
            AlbumHandling::Row => {
                self.imp()
                    .list
                    .borrow_mut()
                    .push_front(model::ChatHistoryItem::for_message(message));

                self.items_changed(0, 0, 1);
            }
            AlbumHandling::Merged => {}
            AlbumHandling::Promoted {
                replaced,
                representative,
            } => self.replace_representative(&replaced, &representative),
        }
    }

    fn insert(&self, message: model::Message) {
        match self.handle_album_message(&message) {
            AlbumHandling::Row => {}
            AlbumHandling::Merged => return,
            AlbumHandling::Promoted {
                replaced,
                representative,
            } => {
                self.replace_representative(&replaced, &representative);
                return;
            }
        }

        let imp = self.imp();

        let index = {
            let mut list = imp.list.borrow_mut();

            let index = message_ordering(&list, &message);
            list.insert(index, model::ChatHistoryItem::for_message(message));
            index
        };

        self.items_changed(index as u32, 0, 1);
    }

    fn insert_row(&self, message: model::Message) {
        let imp = self.imp();

        let index = {
            let mut list = imp.list.borrow_mut();

            let index = message_ordering(&list, &message);
            list.insert(index, model::ChatHistoryItem::for_message(message));
            index
        };

        self.items_changed(index as u32, 0, 1);
    }

    async fn append_progressively(&self, messages: Vec<model::Message>) {
        let chunks = chunk_messages(messages, PAGE_CHUNK_SIZE);
        let mut first = true;
        for chunk in chunks {
            if !first {
                glib::timeout_future(std::time::Duration::from_millis(1)).await;
            }
            first = false;
            self.append(chunk);
        }
    }

    fn prepend(&self, messages: Vec<model::Message>) {
        let imp = self.imp();

        let mut added = 0usize;
        let mut swaps: Vec<(model::Message, model::Message)> = Vec::new();

        // The messages are ordered from the newest to the oldest. Prepend
        // them from the oldest to the newest, so that the newest message
        // ends up at the front of the list.
        for message in messages.into_iter().rev() {
            match self.handle_album_message(&message) {
                AlbumHandling::Row => {
                    imp.list
                        .borrow_mut()
                        .push_front(model::ChatHistoryItem::for_message(message));
                    added += 1;
                }
                AlbumHandling::Merged => {}
                AlbumHandling::Promoted {
                    replaced,
                    representative,
                } => queue_album_swap(&mut swaps, replaced, representative),
            }
        }

        if added > 0 {
            self.items_changed(0, 0, added as u32);
        }

        // The swaps are applied after the coalesced emission above, so that
        // every emission is consistent with the state of the list at the time
        // it is sent.
        self.apply_album_swaps(swaps);
    }

    fn append(&self, messages: Vec<model::Message>) {
        let imp = self.imp();
        imp.list.borrow_mut().reserve(messages.len());

        let mut added = 0usize;
        let mut swaps: Vec<(model::Message, model::Message)> = Vec::new();

        for message in messages {
            match self.handle_album_message(&message) {
                AlbumHandling::Row => {
                    imp.list
                        .borrow_mut()
                        .push_back(model::ChatHistoryItem::for_message(message));
                    added += 1;
                }
                AlbumHandling::Merged => {}
                AlbumHandling::Promoted {
                    replaced,
                    representative,
                } => queue_album_swap(&mut swaps, replaced, representative),
            }
        }

        if added > 0 {
            let index = imp.list.borrow().len() - added;
            self.items_changed(index as u32, 0, added as u32);
        }

        // The swaps are applied after the coalesced emission above, so that
        // every emission is consistent with the state of the list at the time
        // it is sent.
        self.apply_album_swaps(swaps);
    }

    /// Integrates a message into its media album before it is inserted into
    /// the list.
    ///
    /// Photos and videos that were sent together as an album
    /// share the same non-zero `media_album_id`. Such messages don't get
    /// individual rows: the first member of an album that is seen becomes its
    /// *representative* and its row displays the whole album, and every
    /// further member is added to the album instead. The representative is
    /// always the oldest message of the album, so the position of the album
    /// row in the list matches its position.
    ///
    /// The row of the album is updated through the `items-changed` signal of
    /// the album's store, so merging a message into an existing album doesn't
    /// change this list model. An album is only displayed as such once it has
    /// at least two members; before that, its representative is displayed as
    /// a normal message.
    fn handle_album_message(&self, message: &model::Message) -> AlbumHandling {
        use tdlib::enums::MessageContent;

        let album_id = message.media_album_id();
        let is_groupable = matches!(
            message.content().0,
            MessageContent::MessagePhoto(_) | MessageContent::MessageVideo(_)
        );

        if album_id == 0 || !is_groupable {
            return AlbumHandling::Row;
        }

        let album = {
            let mut albums = self.imp().albums.borrow_mut();

            match albums.get(&album_id) {
                Some(album) => album.clone(),
                None => {
                    let album = model::MediaAlbum::new(album_id);
                    album.add_message(message.clone());
                    // The message is the first member of the album that is
                    // seen, so it becomes its representative. It is displayed
                    // as a normal row until a second member is loaded.
                    message.set_media_album(Some(&album));
                    albums.insert(album_id, album);
                    return AlbumHandling::Row;
                }
            }
        };

        let old_representative = album.first_message();
        let len_before = album.len();
        album.add_message(message.clone());
        let was_added = album.len() != len_before;

        let is_older = old_representative
            .as_ref()
            .is_some_and(|old| message.id() < old.id());

        // When the album goes from one to two members, the row of its
        // representative must be rebound, so that it is displayed as an album
        // instead of a normal message.
        let needs_rebind = was_added && album.len() == 2;

        if !is_older && !needs_rebind {
            // The message is newer than the representative, so the album row
            // keeps its position and is updated through the store.
            return AlbumHandling::Merged;
        }

        let (replaced, representative) = if is_older {
            // The message is older than the current representative, so it
            // replaces it. The replaced message stays part of the album, but
            // it is not displayed as a row anymore.
            if let Some(old_representative) = old_representative.as_ref() {
                old_representative.set_media_album(None);
            }
            message.set_media_album(Some(&album));

            (
                old_representative.unwrap_or_else(|| message.clone()),
                message.clone(),
            )
        } else {
            // The representative keeps its role; only its row must be
            // rebound.
            let representative = old_representative.unwrap_or_else(|| message.clone());
            (representative.clone(), representative)
        };

        AlbumHandling::Promoted {
            replaced,
            representative,
        }
    }

    /// Applies album representative changes collected while loading a page.
    ///
    /// Multiple promotions of the same album are coalesced into a single
    /// replacement, so that loading a page containing several members of an
    /// album doesn't remove and reinsert its row over and over.
    fn apply_album_swaps(&self, swaps: Vec<(model::Message, model::Message)>) {
        for (replaced, representative) in swaps {
            self.replace_representative(&replaced, &representative);
        }
    }

    /// Replaces the row that displays an album on behalf of `replaced` with
    /// one on behalf of `representative`.
    ///
    /// Both messages must belong to the same media album and the album
    /// back-pointers must already be up to date. When the row keeps its
    /// position and day, it is replaced in place so the list view is notified
    /// only once and can rebind the row without destroying it.
    fn replace_representative(&self, replaced: &model::Message, representative: &model::Message) {
        let imp = self.imp();

        let (replaced_index, target_index, replaced_timestamp) = {
            let list = imp.list.borrow();

            let Some(replaced_index) = find_message_index(&list, replaced) else {
                // The replaced message was never loaded; just insert the new
                // representative if needed.
                drop(list);
                self.insert_row(representative.clone());
                return;
            };

            let replaced_timestamp = list[replaced_index].message_timestamp();

            let mut without_replaced = list.clone();
            without_replaced.remove(replaced_index);
            let target_index = message_ordering(&without_replaced, representative);

            (replaced_index, target_index, replaced_timestamp)
        };

        let representative_timestamp = glib::DateTime::from_unix_utc(representative.date().into())
            .and_then(|t| t.to_local())
            .unwrap();
        let same_day =
            replaced_timestamp.as_ref().map(|t| t.ymd()) == Some(representative_timestamp.ymd());

        if target_index != replaced_index || !same_day {
            // The replacement changes the row's position or its day divider,
            // so let the regular insertion/removal path adjust both.
            self.remove(replaced.clone());
            self.insert_row(representative.clone());
            return;
        }

        {
            let mut list = imp.list.borrow_mut();
            list[replaced_index] = model::ChatHistoryItem::for_message(representative.clone());
        }

        self.emit_items_changed(replaced_index as u32, 1, 1);
    }

    fn remove(&self, message: model::Message) {
        let imp = self.imp();

        // Put this in a block, so that we only need to borrow the list once and the runtime
        // borrow checker does not panic in Self::items_changed when it borrows the list again.
        let index = {
            let mut list = imp.list.borrow_mut();

            match find_message_index(&list, &message) {
                Some(index) => {
                    list.remove(index);
                    index as u32
                }
                // The message is not in this list, e.g. because it was never
                // loaded. There is nothing to remove.
                None => return,
            }
        };

        self.items_changed(index, 1, 0);
    }

    fn handle_new_message(&self, message: model::Message) {
        if !self.matches_topic(&message) {
            return;
        }
        if !self.imp().at_newest.get() {
            // There might be messages between the newest loaded message and
            // this one that are not loaded yet. Keep the message pending
            // instead of creating a hole in the list.
            log::debug!(
                "New message {} queued as pending (not at newest yet)",
                message.id(),
            );
            self.imp()
                .pending_new_messages
                .borrow_mut()
                .push_back(message);
            return;
        }

        log::debug!(
            "New message {} pushed to the front of the history",
            message.id(),
        );
        self.push_front(message);
    }

    fn handle_deleted_message(&self, message: model::Message) {
        self.imp()
            .pending_new_messages
            .borrow_mut()
            .retain(|m| m.id() != message.id());

        let album_id = message.media_album_id();
        if album_id != 0 {
            let album = self.imp().albums.borrow().get(&album_id).cloned();
            if let Some(album) = album {
                self.remove_album_message(&album, &message);
                return;
            }
        }

        self.remove(message);
    }

    /// Removes a deleted message from its media album and adjusts the album
    /// row accordingly.
    ///
    /// The album is displayed as long as it has at least two members. When it
    /// goes below that, its row becomes a normal message row or is removed.
    fn remove_album_message(&self, album: &model::MediaAlbum, message: &model::Message) {
        let was_representative = album.first_message_id() == Some(message.id());

        album.remove_message(message.id());

        if album.len() >= 2 {
            if was_representative {
                // The next-oldest message becomes the representative and
                // takes the place of the deleted one.
                let new_representative = album.first_message().unwrap();
                new_representative.set_media_album(Some(album));
                self.replace_representative(message, &new_representative);
            } else {
                // The album row is updated through the store's
                // `items-changed` signal.
            }
            return;
        }

        // The album is not displayed as an album anymore, so it is forgotten.
        // It will be created again if its messages are loaded again.
        self.imp().albums.borrow_mut().remove(&album.id());

        if album.is_empty() {
            // The deleted message was the only member and therefore the row.
            self.remove(message.clone());
            return;
        }

        let remaining = album.first_message().unwrap();
        remaining.set_media_album(None);

        if was_representative {
            // The remaining message was only displayed inside the album row:
            // rebind the row of the deleted message as a normal row of the
            // remaining message.
            self.replace_representative(message, &remaining);
        } else {
            // The row shows the remaining message itself, which must be
            // rebound as a normal message row.
            self.replace_representative(&remaining, &remaining);
        }
    }

    fn flush_pending_new_messages(&self) {
        let imp = self.imp();

        let pending: Vec<model::Message> =
            imp.pending_new_messages.borrow_mut().drain(..).collect();
        log::debug!("Flushing {} pending new messages", pending.len());

        // The messages are ordered from the oldest to the newest. Prepend them
        // in order, so that the newest message ends up at the front of the list.
        for message in pending {
            self.push_front(message);
        }
    }

    /// Returns the position of the message with the specified id in this chat
    /// history, if it is loaded.
    pub(crate) fn find_message_position(&self, message_id: MessageId) -> Option<u32> {
        // Every message in the list is also alive in the message cache of the
        // chat, so we can use it to compare against the day dividers.
        let message = self.chat().message(message_id)?;

        let list = self.imp().list.borrow();

        list.binary_search_by(|item| match item.type_() {
            model::ChatHistoryItemType::Message(other_message) => {
                message_id.cmp(&other_message.id())
            }
            model::ChatHistoryItemType::DayDivider(date_time) => {
                let ordering = glib::DateTime::from_unix_utc(message.date() as i64)
                    .unwrap()
                    .cmp(date_time);
                if let Ordering::Equal = ordering {
                    // We found the day divider of the message. Therefore, the message
                    // must be among the following elements.
                    Ordering::Greater
                } else {
                    ordering
                }
            }
        })
        .ok()
        .map(|index| index as u32)
        .or_else(|| {
            // The message may be a member of a media album that is displayed
            // by the row of its representative.
            drop(list);

            let album_id = message.media_album_id();
            if album_id == 0 {
                return None;
            }

            let album = self.imp().albums.borrow().get(&album_id).cloned()?;
            let representative_id = album.first_message_id()?;
            if representative_id == message_id {
                // The message is the representative itself, so it was already
                // covered by the search above.
                return None;
            }

            self.find_message_position(representative_id)
        })
    }

    /// The message id from which this chat history loads the initial messages.
    pub(crate) fn anchor(&self) -> MessageId {
        self.imp().anchor.get()
    }

    /// Re-anchors this chat history at the message with the specified id
    /// without reloading it, e.g. when jumping to a message that is already
    /// loaded.
    pub(crate) fn set_anchor(&self, message_id: MessageId, is_unread_anchor: bool) {
        self.imp().anchor.set(message_id);
        self.imp().is_unread_anchor.set(is_unread_anchor);
    }

    /// Whether this chat history is anchored at the last read message of a
    /// chat with unread messages.
    pub(crate) fn is_unread_anchor(&self) -> bool {
        self.imp().is_unread_anchor.get()
    }

    /// Whether all the messages newer than the loaded ones are already in the
    /// list.
    pub(crate) fn at_newest(&self) -> bool {
        self.imp().at_newest.get()
    }

    /// Whether the oldest message of the chat was already reached.
    pub(crate) fn reached_oldest(&self) -> bool {
        self.imp().reached_oldest.get()
    }

    /// Marks the initial fill of this history as finished.
    pub(crate) fn mark_initial_fill_done(&self) {
        self.imp().initial_fill_done.set(true);
    }

    pub(crate) fn chat(&self) -> model::Chat {
        self.imp().chat.upgrade().unwrap()
    }
}

/// Finds the index of the message in the sorted list.
fn find_message_index(
    list: &VecDeque<model::ChatHistoryItem>,
    message: &model::Message,
) -> Option<usize> {
    // The elements in this list are ordered. While the day dividers are ordered
    // only by their date time, the messages are additionally sorted by their id. We
    // can exploit this by applying a binary search.
    list.binary_search_by(|m| match m.type_() {
        model::ChatHistoryItemType::Message(other_message) => message.id().cmp(&other_message.id()),
        model::ChatHistoryItemType::DayDivider(date_time) => {
            let ordering = glib::DateTime::from_unix_utc(message.date() as i64)
                .unwrap()
                .cmp(date_time);
            if let Ordering::Equal = ordering {
                // We found the day divider of the message. Therefore, the message
                // must be among the following elements.
                Ordering::Greater
            } else {
                ordering
            }
        }
    })
    .ok()
}

/// Splits a fetched page into chunks while keeping messages of the same media
/// album together.
fn chunk_messages(messages: Vec<model::Message>, max_messages: usize) -> Vec<Vec<model::Message>> {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    let mut previous_album_id = 0;

    for message in messages {
        let album_id = message.media_album_id();

        if current.len() >= max_messages
            && (previous_album_id == 0 || album_id != previous_album_id)
        {
            chunks.push(std::mem::take(&mut current));
        }

        previous_album_id = album_id;
        current.push(message);
    }

    if !current.is_empty() {
        chunks.push(current);
    }

    chunks
}

/// Coalesces album representative swaps for the same album in one load batch.
fn queue_album_swap(
    swaps: &mut Vec<(model::Message, model::Message)>,
    replaced: model::Message,
    representative: model::Message,
) {
    if let Some((_, pending_representative)) = swaps
        .iter_mut()
        .find(|(_, pending_representative)| pending_representative.id() == replaced.id())
    {
        *pending_representative = representative;
    } else {
        swaps.push((replaced, representative));
    }
}

/// Returns the position at which the message must be inserted in the list.
fn message_ordering(list: &VecDeque<model::ChatHistoryItem>, message: &model::Message) -> usize {
    list.partition_point(|item| match item.type_() {
        model::ChatHistoryItemType::Message(other_message) => other_message.id() > message.id(),
        model::ChatHistoryItemType::DayDivider(date_time) => {
            let message_timestamp = glib::DateTime::from_unix_utc(message.date() as i64)
                .and_then(|t| t.to_local())
                .unwrap();
            // The day dividers are followed by the messages of their day, so a
            // divider must only be placed before messages of older days.
            message_timestamp.ymd() < date_time.ymd()
        }
    })
}
