use std::cell::OnceCell;

use gio::prelude::*;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::model;
use crate::rich_text;
use crate::rich_text::RichText;
use crate::types::MessageId;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::MediaAlbum)]
    pub(crate) struct MediaAlbum {
        /// The TDLib media album id shared by all the messages of the album.
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<i64>,
        /// The messages of the album, sorted ascending by id.
        #[property(get)]
        pub(super) items: OnceCell<gio::ListStore>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaAlbum {
        const NAME: &'static str = "MediaAlbum";
        type Type = super::MediaAlbum;
    }

    impl ObjectImpl for MediaAlbum {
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
    pub(crate) struct MediaAlbum(ObjectSubclass<imp::MediaAlbum>);
}

/// A group of media messages (photos and videos) that were sent
/// together as an album.
///
/// The messages are kept in a [`gio::ListStore`] sorted ascending by id. The
/// album is displayed in the chat history by the row of its *representative*,
/// which is always its oldest message (see `ChatHistoryModel`).
impl MediaAlbum {
    pub(crate) fn new(id: i64) -> Self {
        let items = gio::ListStore::new::<model::Message>();
        let obj: Self = glib::Object::builder().property("id", id).build();
        obj.imp().items.set(items).unwrap();
        obj
    }

    /// The store holding the messages of this album.
    pub(crate) fn store(&self) -> gio::ListStore {
        self.imp().items.get().unwrap().clone()
    }

    /// The number of messages in this album.
    #[allow(clippy::len_without_is_empty)]
    pub(crate) fn len(&self) -> u32 {
        self.store().n_items()
    }

    /// Whether this album has no messages.
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds a message to this album, keeping the store sorted ascending by
    /// id.
    ///
    /// Does nothing if a message with the same id is already part of the
    /// album.
    pub(crate) fn add_message(&self, message: model::Message) {
        let store = self.store();
        let msg_id = message.id();
        let n = store.n_items();

        let mut low = 0;
        let mut high = n;
        while low < high {
            let mid = (low + high) / 2;
            let item = store
                .item(mid)
                .and_then(|obj| obj.downcast::<model::Message>().ok());

            // The store is typed to `model::Message` at construction time, so a
            // downcast failure is a programming error rather than a runtime
            // condition. Treat it as a "smaller id" to narrow the search range
            // toward the correct insertion point without panicking.
            let item_id = item.map(|item| item.id()).unwrap_or(msg_id);

            if item_id == msg_id {
                return;
            } else if item_id < msg_id {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        store.insert(low, &message);
    }

    /// Removes the message with the given id from this album and returns it,
    /// if it was part of the album.
    pub(crate) fn remove_message(&self, message_id: MessageId) -> Option<model::Message> {
        let store = self.store();
        let n = store.n_items();

        // The store is sorted ascending by message id, so a binary search
        // matches the invariant used by `add_message`.
        let mut low = 0;
        let mut high = n;
        while low < high {
            let mid = (low + high) / 2;
            let item = store
                .item(mid)
                .and_then(|obj| obj.downcast::<model::Message>().ok());

            let item = item?;
            let item_id = item.id();

            if item_id == message_id {
                store.remove(mid);
                return Some(item);
            } else if item_id < message_id {
                low = mid + 1;
            } else {
                high = mid;
            }
        }

        None
    }

    /// The messages of this album, ordered from the newest to the oldest.
    pub(crate) fn messages(&self) -> Vec<model::Message> {
        let store = self.store();
        let mut res = Vec::with_capacity(store.n_items() as usize);
        for i in 0..store.n_items() {
            if let Some(msg) = store
                .item(i)
                .and_then(|o| o.downcast::<model::Message>().ok())
            {
                res.push(msg);
            }
        }
        res
    }

    /// The oldest message of this album, which is its representative.
    pub(crate) fn first_message(&self) -> Option<model::Message> {
        self.store()
            .item(0)
            .and_then(|o| o.downcast::<model::Message>().ok())
    }

    /// The id of the oldest message of this album.
    pub(crate) fn first_message_id(&self) -> Option<MessageId> {
        self.first_message().map(|message| message.id())
    }

    /// The id of the newest message of this album.
    pub(crate) fn last_message_id(&self) -> Option<MessageId> {
        let len = self.len();
        if len > 0 {
            self.store()
                .item(len - 1)
                .and_then(|o| o.downcast::<model::Message>().ok())
                .map(|message| message.id())
        } else {
            None
        }
    }

    /// Selects the message holding the album's caption from messages ordered
    /// from the oldest to the newest.
    ///
    /// This is the last message with a non-empty caption, matching the caption
    /// displayed for the album. If the album has no caption, the representative
    /// (oldest message) is used.
    pub(crate) fn select_caption_message(messages: &[model::Message]) -> Option<&model::Message> {
        messages
            .iter()
            .rev()
            .find(|message| {
                message
                    .editable_text()
                    .is_some_and(|caption| !caption.text.is_empty())
            })
            .or_else(|| messages.first())
    }

    /// The message of this album whose caption should be edited.
    pub(crate) fn caption_message(&self) -> Option<model::Message> {
        let messages = self.messages();
        Self::select_caption_message(&messages).cloned()
    }

    /// The caption to show for this album.
    ///
    /// Telegram's official clients display the caption of the last message of
    /// the album that has one.
    pub(crate) fn caption(&self) -> RichText {
        match self
            .caption_message()
            .and_then(|message| message.editable_text())
        {
            Some(caption) if !caption.text.is_empty() => rich_text::parse(&caption),
            _ => RichText::default(),
        }
    }
}
