use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatHistoryRow {
        /// An `ChatHistoryItem` or `SponsoredMessage`
        pub(super) item: RefCell<Option<glib::Object>>,
        pub(super) thread: glib::WeakRef<model::MessageThread>,
        pub(super) highlight_handler:
            RefCell<Option<(glib::WeakRef<ui::ChatHistory>, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistoryRow {
        const NAME: &'static str = "PaplChatHistoryRow";
        type Type = super::ChatHistoryRow;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for ChatHistoryRow {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("item")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<model::MessageThread>("thread")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.set_item(value.get().unwrap()),
                "thread" => {
                    let thread = value.get::<Option<model::MessageThread>>().unwrap();
                    obj.set_thread(thread.as_ref());
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.item().to_value(),
                "thread" => obj.thread().to_value(),
                _ => unimplemented!(),
            }
        }
    }

    impl WidgetImpl for ChatHistoryRow {
        fn map(&self) {
            self.parent_map();
            let obj = self.obj();

            // The list item factory template can't look up the enclosing
            // `ChatHistory` in its builder scope, so obtain the thread from
            // the ancestor once the row is attached to the list view.
            if let Some(chat_history) = obj
                .ancestor(ui::ChatHistory::static_type())
                .and_downcast::<ui::ChatHistory>()
            {
                obj.set_thread(chat_history.thread().as_ref());
            }

            obj.connect_highlight();
            self.perform_history_action(ui::ChatHistory::add_to_viewed_message_ids);
        }

        fn unmap(&self) {
            self.perform_history_action(ui::ChatHistory::remove_from_viewed_message_ids);
            self.obj().disconnect_highlight();
            self.parent_unmap();
        }
    }
    impl BinImpl for ChatHistoryRow {}

    impl ChatHistoryRow {
        fn perform_history_action<F: Fn(&ui::ChatHistory, i64)>(&self, op: F) {
            let chat_history = utils::ancestor::<_, ui::ChatHistory>(&*self.obj());

            if let Some(item) = &*self.item.borrow() {
                if let Some(item) = item.downcast_ref::<model::ChatHistoryItem>() {
                    if let model::ChatHistoryItemType::Message(message) = item.type_() {
                        // A media album is displayed by one row on behalf of
                        // all of its messages, which must all be marked as
                        // viewed.
                        if let Some(album) = message.media_album() {
                            for member in album.messages() {
                                op(&chat_history, member.id());
                            }
                        } else {
                            op(&chat_history, message.id());
                        }
                    }
                } else if let Some(message) = item.downcast_ref::<model::SponsoredMessage>() {
                    op(&chat_history, message.message_id());
                }
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatHistoryRow(ObjectSubclass<imp::ChatHistoryRow>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatHistoryRow {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatHistoryRow {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn item(&self) -> Option<glib::Object> {
        self.imp().item.borrow().to_owned()
    }

    pub(crate) fn thread(&self) -> Option<model::MessageThread> {
        self.imp().thread.upgrade()
    }

    pub(crate) fn set_thread(&self, thread: Option<&model::MessageThread>) {
        if self.thread().as_ref() == thread {
            return;
        }

        self.imp().thread.set(thread);
        if let Some(child) = self
            .child()
            .and_then(|w| w.downcast::<ui::MessageRow>().ok())
        {
            child.set_thread(thread);
        }
        self.notify("thread");
    }

    pub(crate) fn set_item(&self, item: Option<glib::Object>) {
        let previous_item = self.item();
        if previous_item == item {
            return;
        }

        if item.is_none() {
            if let Some(child) = self
                .child()
                .and_then(|w| w.downcast::<ui::MessageRow>().ok())
            {
                child.clear_message();
            }
        }

        if let Some(ref item) = item {
            if let Some(item) = item.downcast_ref::<model::ChatHistoryItem>() {
                match item.type_() {
                    model::ChatHistoryItemType::Message(message) => {
                        use tdlib::enums::MessageContent::*;

                        match message.content().0 {
                            MessageExpiredPhoto
                            | MessageExpiredVideo
                            | MessageCall(_)
                            | MessageBasicGroupChatCreate(_)
                            | MessageSupergroupChatCreate(_)
                            | MessageChatChangeTitle(_)
                            | MessageChatChangePhoto(_) // TODO: Show photo thumbnail
                            | MessageChatDeletePhoto
                            | MessageChatAddMembers(_)
                            | MessageChatJoinByLink
                            | MessageChatJoinByRequest
                            | MessageChatDeleteMember(_)
                            | MessagePinMessage(_)
                            | MessageScreenshotTaken
                            | MessageGameScore(_)
                            | MessageContactRegistered
                            | MessageForumTopicCreated(_)
                            | MessageForumTopicEdited(_)
                            | MessageForumTopicIsClosedToggled(_)
                            | MessageForumTopicIsHiddenToggled(_)
                            | MessageChatUpgradeFrom(_)
                            | MessageChatUpgradeTo(_)
                            | MessagePaidMessagePriceChanged(_) => {
                                self.get_or_create_event_row()
                                    .set_label(&strings::message_content(message));
                            }
                            _ => self.update_or_create_message_row(message.to_owned().upcast()),
                        }
                    }
                    model::ChatHistoryItemType::DayDivider(date) => {
                        let fmt = if date.year() == glib::DateTime::now_local().unwrap().year() {
                            // Translators: This is a date format in the day divider without the year
                            gettext("%B %e")
                        } else {
                            // Translators: This is a date format in the day divider with the year
                            gettext("%B %e, %Y")
                        };
                        let date = date.format(&fmt).unwrap().to_string();

                        let child = self.get_or_create_event_row();
                        child.set_label(&date);
                    }
                }
            } else if let Some(sponsored_message) = item.downcast_ref::<model::SponsoredMessage>() {
                let content = &sponsored_message.content().0;
                if !matches!(
                    content,
                    tdlib::enums::MessageContent::MessageText(_)
                        | tdlib::enums::MessageContent::MessageAnimation(_)
                        | tdlib::enums::MessageContent::MessagePhoto(_)
                        | tdlib::enums::MessageContent::MessageVideo(_)
                ) {
                    log::debug!("Unsupported sponsored message of type: {:?}", content);
                }

                self.update_or_create_message_row(sponsored_message.to_owned().upcast());
            } else {
                unreachable!("Unexpected item type: {:?}", item);
            }
        }

        self.imp().item.replace(item);
        self.notify("item");
        self.update_highlight();
    }

    fn connect_highlight(&self) {
        let obj = self.clone();
        let Some(chat_history) = obj
            .ancestor(ui::ChatHistory::static_type())
            .and_downcast::<ui::ChatHistory>()
        else {
            return;
        };

        if obj.imp().highlight_handler.borrow().is_some() {
            return;
        }

        let handler_id = chat_history.connect_notify_local(
            Some("highlighted-message-id"),
            clone!(
                #[weak]
                obj,
                move |_, _| obj.update_highlight()
            ),
        );
        obj.imp()
            .highlight_handler
            .replace(Some((chat_history.downgrade(), handler_id)));
        obj.update_highlight();
    }

    fn disconnect_highlight(&self) {
        let handler = self.imp().highlight_handler.borrow_mut().take();
        if let Some((chat_history, handler_id)) = handler {
            if let Some(chat_history) = chat_history.upgrade() {
                chat_history.disconnect(handler_id);
            }
        }
    }

    fn update_highlight(&self) {
        let target = self
            .ancestor(ui::ChatHistory::static_type())
            .and_downcast::<ui::ChatHistory>()
            .map(|history| history.highlighted_message_id())
            .unwrap_or_default();

        let highlighted = target != 0 && self.item_contains_message(target);
        if let Some(child) = self
            .child()
            .and_then(|w| w.downcast::<ui::MessageRow>().ok())
        {
            child.set_search_highlighted(highlighted);
        }
    }

    fn item_contains_message(&self, message_id: i64) -> bool {
        let Some(item) = self.item() else {
            return false;
        };
        let Some(item) = item.downcast_ref::<model::ChatHistoryItem>() else {
            return false;
        };
        let model::ChatHistoryItemType::Message(message) = item.type_() else {
            return false;
        };

        message.id() == message_id
            || message.media_album().is_some_and(|album| {
                album
                    .messages()
                    .iter()
                    .any(|member| member.id() == message_id)
            })
    }

    fn update_or_create_message_row(&self, message: glib::Object) {
        match self
            .child()
            .and_then(|w| w.downcast::<ui::MessageRow>().ok())
        {
            Some(child) => {
                child.set_message(message);
                child.set_thread(self.thread().as_ref());
            }
            None => {
                let child = ui::MessageRow::new(&message);
                child.set_thread(self.thread().as_ref());
                self.set_child(Some(&child));
            }
        }
    }

    fn get_or_create_event_row(&self) -> ui::EventRow {
        if let Some(Ok(child)) = self.child().map(|w| w.downcast::<ui::EventRow>()) {
            child
        } else {
            let child = ui::EventRow::new();
            self.set_child(Some(&child));
            child
        }
    }
}
