mod album_layout;
mod animation;
mod animation_tile;
mod body;
mod bubble;
mod caption;
mod document;
mod indicators;
mod inline_keyboard;
mod location;
mod media_album_widget;
mod media_download_button;
mod media_loader;
mod media_picture;
mod media_thumbnail;
mod media_tile;
mod message_media;
mod reactions;
mod reactions_chooser;
mod reply;
mod sponsored;
mod sticker;
mod text;
mod venue;
mod video_note;
mod voice;

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::animation::MessageAnimation;
pub(crate) use self::animation_tile::AnimationTile;
pub(crate) use self::body::MessageBodyExt;
pub(crate) use self::bubble::MessageBubble;
pub(crate) use self::caption::MessageCaption;
pub(crate) use self::document::MessageDocument;
pub(crate) use self::document::StatusIndicator as MessageDocumentStatusIndicator;
pub(crate) use self::indicators::MessageIndicators;
pub(crate) use self::inline_keyboard::MessageInlineKeyboard;
pub(crate) use self::location::MessageLocation;
pub(crate) use self::media_album_widget::MediaAlbum;
pub(crate) use self::media_download_button::MediaDownloadButton;
pub(crate) use self::media_loader::MediaLoader;
pub(crate) use self::media_picture::MediaPicture;
pub(crate) use self::media_thumbnail::MediaThumbnail;
pub(crate) use self::media_tile::MediaTile;
pub(crate) use self::message_media::MessageMedia;
pub(crate) use self::reactions::MessageReactions;
pub(crate) use self::reactions_chooser::ReactionsChooser;
pub(crate) use self::reply::MessageReply;
pub(crate) use self::sponsored::MessageSponsored;
pub(crate) use self::sticker::MessageSticker;
pub(crate) use self::text::MessageText;
pub(crate) use self::venue::MessageVenue;
pub(crate) use self::video_note::MessageVideoNote;
pub(crate) use self::voice::MessageVoiceNote;
use super::save;
use super::save::SaveDestination;
use crate::model;
pub(crate) use crate::model::FileStatus;
use crate::ui;
use crate::utils;

const AVATAR_SIZE: i32 = 32;
const SPACING: i32 = 6;
const BODY_CACHE_LIMIT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ContentKind {
    Text,
    Media,
    Animation,
    Document,
    VideoNote,
    Voice,
    Location,
    Venue,
    Sticker,
    Sponsored,
}

impl ContentKind {
    fn from_message(message: &glib::Object) -> Self {
        use tdlib::enums::MessageContent::*;

        let Some(message) = message.downcast_ref::<model::Message>() else {
            return Self::Sponsored;
        };

        match message.content().0 {
            MessageAnimation(_) => Self::Animation,
            MessageAnimatedEmoji(data)
                if data
                    .animated_emoji
                    .sticker
                    .clone()
                    .map(|s| {
                        matches!(
                            s.format,
                            tdlib::enums::StickerFormat::Webp
                                | tdlib::enums::StickerFormat::Tgs
                                | tdlib::enums::StickerFormat::Webm
                        )
                    })
                    .unwrap_or_default() =>
            {
                Self::Sticker
            }
            MessageLocation(_) => Self::Location,
            MessagePhoto(_) | MessageVideo(_) => Self::Media,
            MessageSticker(data)
                if matches!(
                    data.sticker.format,
                    tdlib::enums::StickerFormat::Webp
                        | tdlib::enums::StickerFormat::Tgs
                        | tdlib::enums::StickerFormat::Webm
                ) =>
            {
                Self::Sticker
            }
            MessageDocument(_) => Self::Document,
            MessageVideoNote(_) => Self::VideoNote,
            MessageVoiceNote(_) => Self::Voice,
            MessageVenue(_) => Self::Venue,
            _ => Self::Text,
        }
    }

    fn type_class(self) -> Option<&'static str> {
        match self {
            Self::Text => Some("text"),
            Self::Media | Self::Animation => Some("media"),
            Self::Document => Some("document"),
            Self::VideoNote => Some("video-note"),
            Self::Voice => Some("voice"),
            Self::Location => Some("location"),
            Self::Venue => Some("venue"),
            Self::Sticker => Some("sticker"),
            Self::Sponsored => Some("sponsored"),
        }
    }

    fn hide_sender(self) -> bool {
        !matches!(self, Self::Text)
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/mod.ui")]
    pub(crate) struct Row {
        /// A `model::Message` or `SponsoredMessage`
        pub(super) message: RefCell<Option<glib::Object>>,
        /// The thread in which the message is displayed, if any.
        pub(super) thread: glib::WeakRef<model::MessageThread>,
        pub(super) bubble: RefCell<Option<ui::MessageBubble>>,
        pub(super) bodies: RefCell<HashMap<ContentKind, gtk::Widget>>,
        pub(super) suffixes: RefCell<HashMap<ContentKind, gtk::Widget>>,
        pub(super) body_lru: RefCell<VecDeque<ContentKind>>,
        pub(super) current_kind: Cell<Option<ContentKind>>,
        pub(super) content_message: RefCell<Option<glib::Object>>,
        pub(super) avatar: RefCell<Option<ui::Avatar>>,
        /// The context menu currently parented to this widget.
        pub(super) message_menu: RefCell<Option<gtk::PopoverMenu>>,
        /// The signal handler ids of the `can_be_*` properties of the current
        /// message, which are used to update the actions when the properties
        /// are fetched lazily.
        pub(super) properties_handler_ids: RefCell<Vec<glib::SignalHandlerId>>,
        /// The signal handler id of the `available-reactions` property of the
        /// current message's chat, which is used to update the actions when
        /// the chat's reaction settings change.
        pub(super) chat_properties_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        #[template_child]
        pub(super) right_click: TemplateChild<gtk::GestureClick>,
        #[template_child]
        pub(super) right_long_press: TemplateChild<gtk::GestureLongPress>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Row {
        const NAME: &'static str = "PaplMessageRow";
        type Type = super::Row;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_instance_callbacks();

            klass.install_action("message-row.reply", None, move |widget, _, _| {
                widget.reply()
            });
            klass.install_action("message-row.open", None, move |widget, _, _| {
                widget.open_active_body()
            });
            klass.install_action("message-row.edit", None, move |widget, _, _| widget.edit());
            klass.install_action("message-row.open-thread", None, move |widget, _, _| {
                widget.open_thread()
            });
            klass.install_action("message-row.revoke-delete", None, move |widget, _, _| {
                widget.show_delete_dialog(true)
            });
            klass.install_action("message-row.delete", None, move |widget, _, _| {
                widget.show_delete_dialog(false)
            });
            klass.install_action("message-row.react-menu", None, move |widget, _, _| {
                widget.show_reactions_chooser()
            });
            klass.install_action("message-row.copy-text", None, move |widget, _, _| {
                widget.copy_text()
            });
            klass.install_action_async(
                "message-row.save-to-downloads",
                None,
                |widget, _, _| async move {
                    widget.save_document(false).await;
                },
            );
            klass.install_action_async("message-row.save-as", None, |widget, _, _| async move {
                widget.save_document(true).await;
            });
            klass.install_action("message-row.report", None, move |widget, _, _| {
                widget.report_sponsored_message()
            });
            klass.install_action(
                "message-row.copy-sponsored-info",
                Some(glib::VariantTy::STRING),
                move |widget, _, variant| {
                    if let Some(text) = variant.and_then(|variant| variant.str()) {
                        widget.copy_sponsored_info(text);
                    }
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Row {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("message")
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
                "message" => obj.set_message(value.get().unwrap()),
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
                "message" => obj.message().to_value(),
                "thread" => obj.thread().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let Some(avatar) = self.avatar.borrow().as_ref() {
                avatar.unparent();
            }

            for kind in self.bodies.borrow().keys().copied().collect::<Vec<_>>() {
                if let Some(body) = self.bodies.borrow().get(&kind).cloned() {
                    clear_body(kind, &body);
                }
            }
            self.bodies.borrow_mut().clear();
            self.suffixes.borrow_mut().clear();

            if let Some(menu) = self.message_menu.borrow_mut().take() {
                menu.popdown();
                menu.unparent();
            }

            if let Some(bubble) = self.bubble.borrow().as_ref() {
                bubble.clear();
                bubble.unparent();
            }
        }
    }

    impl WidgetImpl for Row {}
}

glib::wrapper! {
    pub(crate) struct Row(ObjectSubclass<imp::Row>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

#[gtk::template_callbacks]
impl Row {
    pub(crate) fn new(message: &glib::Object) -> Self {
        let layout_manager = gtk::BoxLayout::builder().spacing(SPACING).build();
        let obj: Self = glib::Object::builder()
            .property("layout-manager", layout_manager)
            .build();

        let bubble: ui::MessageBubble = glib::Object::new();
        bubble.set_hexpand(true);
        bubble.set_valign(gtk::Align::Start);
        bubble.insert_before(&obj, gtk::Widget::NONE);
        obj.imp().bubble.replace(Some(bubble));

        obj.set_message(message.clone());
        obj
    }

    #[template_callback]
    fn on_released(&self, n_press: i32, _x: f64, _y: f64) {
        if n_press == 2 && self.can_reply_to_message() {
            self.reply();
        }
    }

    #[template_callback]
    fn on_right_click_pressed(&self) {
        self.imp()
            .right_click
            .set_state(gtk::EventSequenceState::Claimed);
    }

    #[template_callback]
    fn on_pressed(&self, _n_press: i32, x: f64, y: f64) {
        self.show_message_menu(x as i32, y as i32);
    }

    #[template_callback]
    fn on_long_pressed(&self, x: f64, y: f64) {
        self.imp()
            .right_long_press
            .set_state(gtk::EventSequenceState::Claimed);
        self.show_message_menu(x as i32, y as i32);
    }

    fn show_message_menu(&self, x: i32, y: i32) {
        self.prepare_message_menu();

        let Some(chat_history) = self
            .ancestor(ui::ChatHistory::static_type())
            .and_downcast::<ui::ChatHistory>()
        else {
            return;
        };

        if let Some(menu) = self.imp().message_menu.borrow_mut().take() {
            menu.popdown();
            menu.unparent();
        }

        let menu = chat_history.message_menu(self);
        menu.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x, y, 0, 0)));
        menu.set_parent(self);
        self.imp().message_menu.replace(Some(menu.clone()));
        menu.popup();
    }

    fn bubble(&self) -> ui::MessageBubble {
        self.imp().bubble.borrow().clone().unwrap()
    }

    pub(crate) fn set_search_highlighted(&self, highlighted: bool) {
        let bubble = self.bubble();
        if highlighted {
            bubble.add_css_class("search-highlighted");
        } else {
            bubble.remove_css_class("search-highlighted");
        }
    }

    fn clear_content(&self) {
        let imp = self.imp();

        if let Some(kind) = imp.current_kind.take() {
            if let Some(body) = imp.bodies.borrow().get(&kind).cloned() {
                clear_body(kind, &body);
            }
        }
        self.bubble().clear();
        imp.content_message.replace(None);
    }

    fn open_active_body(&self) {
        let imp = self.imp();
        let Some(kind) = imp.current_kind.get() else {
            return;
        };
        let Some(body) = imp.bodies.borrow().get(&kind).cloned() else {
            return;
        };

        match kind {
            ContentKind::Location => {
                if let Some(body) = body.downcast_ref::<ui::MessageLocation>() {
                    body.open();
                }
            }
            ContentKind::Venue => {
                if let Some(body) = body.downcast_ref::<ui::MessageVenue>() {
                    body.open();
                }
            }
            _ => {}
        }
    }

    fn reply(&self) {
        if let Ok(message) = self.message().downcast::<model::Message>() {
            self.activate_action("chat-history.reply", Some(&message.id().to_variant()))
                .unwrap();
        }
    }

    fn edit(&self) {
        if let Ok(message) = self.message().downcast::<model::Message>() {
            self.activate_action("chat-history.edit", Some(&message.id().to_variant()))
                .unwrap();
        }
    }

    fn open_thread(&self) {
        if let Ok(message) = self.message().downcast::<model::Message>() {
            self.activate_action("chat-history.open-thread", Some(&message.id().to_variant()))
                .unwrap();
        }
    }

    fn show_reactions_chooser(&self) {
        let Ok(message) = self.message().downcast::<model::Message>() else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let reactions = match message.available_reactions().await {
                    Ok(reactions) => reactions,
                    Err(e) => {
                        log::debug!("Error getting available message reactions: {e:?}");
                        return;
                    }
                };

                let emoji_reactions: Vec<_> = reactions
                    .into_iter()
                    .filter(|reaction| {
                        matches!(reaction.r#type, tdlib::enums::ReactionType::Emoji(_))
                    })
                    .collect();

                if emoji_reactions.is_empty() {
                    return;
                }

                let chooser = ui::ReactionsChooser::new(&message);
                chooser.set_reactions(emoji_reactions);
                chooser.set_parent(&obj);
                chooser.connect_closed(|chooser| chooser.unparent());
                chooser.popup();
            }
        ));
    }

    fn show_delete_dialog(&self, revoke: bool) {
        let window: gtk::Window = self.root().and_then(|root| root.downcast().ok()).unwrap();

        let message = if revoke {
            gettext("Do you want to delete this message for <b>everyone</b>?")
        } else {
            gettext("Do you want to delete this message?")
        };

        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Confirm Message Deletion"))
            .body_use_markup(true)
            .body(message)
            .build();

        dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
        dialog.set_default_response(Some("no"));
        dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

        dialog.choose(
            Some(&window),
            gio::Cancellable::NONE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |response| {
                    if response == "yes" {
                        if let Ok(message) = obj.message().downcast::<model::Message>() {
                            utils::spawn(async move {
                                if let Err(e) = message.delete(revoke).await {
                                    log::warn!(
                                        "Error deleting a message (revoke = {}): {:?}",
                                        revoke,
                                        e
                                    );
                                }
                            });
                        }
                    }
                }
            ),
        );
    }

    pub(crate) fn message(&self) -> glib::Object {
        self.imp().message.borrow().clone().unwrap()
    }

    pub(crate) fn thread(&self) -> Option<model::MessageThread> {
        self.imp().thread.upgrade()
    }

    pub(crate) fn set_thread(&self, thread: Option<&model::MessageThread>) {
        if self.thread().as_ref() == thread {
            return;
        }

        self.imp().thread.set(thread);
        if let Some(bubble) = self.imp().bubble.borrow().as_ref() {
            bubble.set_thread(thread);
        }
        if self.imp().message.borrow().is_some() {
            self.update_actions();
        }
        self.notify("thread");
    }

    pub(crate) fn set_message(&self, message: glib::Object) {
        let imp = self.imp();

        if imp.message.borrow().as_ref() == Some(&message) {
            // The message is unchanged, but the way it is displayed may have
            // changed, e.g. when it became the representative of a media
            // album with a second member.
            self.update_content(message);
            return;
        }

        if let Some(message) = message.downcast_ref::<model::Message>() {
            let is_channel_post = matches!(
                message.chat_().chat_type(),
                model::ChatType::Supergroup(data) if data.is_channel()
            );
            if is_channel_post || message.interaction_info().reply_count() > 0 {
                message.fetch_properties();
            }
            let show_avatar = if message.is_outgoing() {
                false
            } else if message.chat_().is_own_chat() {
                message.forward_info().is_some()
            } else {
                match message.chat_().chat_type() {
                    model::ChatType::BasicGroup(_) => true,
                    model::ChatType::Supergroup(supergroup) => !supergroup.is_channel(),
                    _ => false,
                }
            };

            if show_avatar {
                let avatar = self.get_or_create_avatar();

                if message.chat_().is_own_chat() {
                    match message.forward_info().unwrap().origin() {
                        model::MessageForwardOrigin::User(user) => {
                            avatar.set_custom_text(None);
                            avatar.set_item(Some(user.upcast()));
                        }
                        model::MessageForwardOrigin::Chat { chat, .. }
                        | model::MessageForwardOrigin::Channel { chat, .. } => {
                            avatar.set_custom_text(None);
                            avatar.set_item(Some(chat.upcast()));
                        }
                        model::MessageForwardOrigin::HiddenUser { sender_name } => {
                            avatar.set_item(None);
                            avatar.set_custom_text(Some(&sender_name));
                        }
                    }
                } else {
                    let avatar_item = match message.sender() {
                        model::MessageSender::User(user) => user.upcast(),
                        model::MessageSender::Chat(chat) => chat.upcast(),
                    };
                    avatar.set_custom_text(None);
                    avatar.set_item(Some(avatar_item));
                }

                let clickable_user = avatar.item().as_ref().and_then(item_user).is_some();
                avatar.set_cursor_from_name(clickable_user.then_some("pointer"));
            } else {
                if let Some(avatar) = imp.avatar.borrow().as_ref() {
                    avatar.unparent();
                }
                imp.avatar.replace(None);
            }
        } else {
            if let Some(avatar) = imp.avatar.borrow().as_ref() {
                avatar.unparent();
            }
            imp.avatar.replace(None);
        }

        self.update_content(message.clone());

        // Disconnect the properties handlers of the previous message
        let previous = imp.message.replace(Some(message));
        if let Some(previous) = previous {
            if let Some(handler_id) = imp.chat_properties_handler_id.take() {
                if let Some(previous_message) = previous.downcast_ref::<model::Message>() {
                    previous_message.chat_().disconnect(handler_id);
                }
            }
            for handler_id in imp.properties_handler_ids.borrow_mut().drain(..) {
                previous.disconnect(handler_id);
            }
        } else {
            debug_assert!(imp.properties_handler_ids.borrow().is_empty());
        }

        // The `can_be_*` properties of a message are fetched lazily, when its
        // context menu is opened. Update the actions whenever they change.
        if let Some(message) = self.message().downcast_ref::<model::Message>() {
            let obj_weak = self.downgrade();

            for pspec_name in [
                "can-be-edited",
                "can-be-deleted-only-for-self",
                "can-be-deleted-for-all-users",
                "can-get-message-thread",
            ] {
                let obj_weak = obj_weak.clone();

                let handler_id = message.connect_notify_local(Some(pspec_name), move |_, _| {
                    if let Some(obj) = obj_weak.upgrade() {
                        obj.update_actions();
                    }
                });
                imp.properties_handler_ids.borrow_mut().push(handler_id);
            }

            // Reactions availability is a chat-level setting. Update the
            // actions whenever the chat's `available-reactions` changes.
            let handler_id =
                message
                    .chat_()
                    .connect_notify_local(Some("available-reactions"), move |_, _| {
                        if let Some(obj) = obj_weak.upgrade() {
                            obj.update_actions();
                        }
                    });
            imp.chat_properties_handler_id.replace(Some(handler_id));
        }

        self.update_actions();

        self.notify("message");
    }

    fn can_reply_to_message(&self) -> bool {
        if let Some(message) = self.message().downcast_ref::<model::Message>() {
            message.chat_().can_send_messages()
        } else {
            false
        }
    }

    fn can_edit_message(&self) -> bool {
        if let Some(message) = self.message().downcast_ref::<model::Message>() {
            message.edit_kind().is_some()
                && message.can_be_edited()
                && message.chat_().can_send_messages()
        } else {
            false
        }
    }

    fn get_or_create_avatar(&self) -> ui::Avatar {
        let imp = self.imp();

        {
            let avatar_borrow = imp.avatar.borrow();
            if let Some(avatar) = avatar_borrow.clone() {
                return avatar;
            }
        }

        let avatar = ui::Avatar::new();
        avatar.set_size(AVATAR_SIZE);
        avatar.set_valign(gtk::Align::End);

        let gesture = gtk::GestureClick::builder().button(1).build();
        gesture.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, n_press, _, _| {
                if n_press == 1 {
                    obj.open_avatar_user();
                }
            }
        ));
        avatar.add_controller(gesture);

        // Insert at the beginning
        avatar.insert_after(self, gtk::Widget::NONE);

        imp.avatar.replace(Some(avatar.clone()));
        avatar
    }

    fn open_avatar_user(&self) {
        let Some(user) = self
            .imp()
            .avatar
            .borrow()
            .as_ref()
            .and_then(|avatar| avatar.item())
            .as_ref()
            .and_then(item_user)
        else {
            return;
        };
        let Some(session) = self
            .ancestor(ui::Session::static_type())
            .and_downcast::<ui::Session>()
        else {
            return;
        };
        session.show_user_page(&user);
    }

    fn copy_sponsored_info(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.clipboard().set_text(text);
        utils::show_toast(self, gettext("Copied to clipboard"));
    }

    fn report_sponsored_message(&self) {
        let Some(sponsored_message) = self.message().downcast::<model::SponsoredMessage>().ok()
        else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let mut option_id = String::new();

                loop {
                    match sponsored_message
                        .report(std::mem::take(&mut option_id))
                        .await
                    {
                        Ok(tdlib::enums::ReportSponsoredResult::Ok) => {
                            utils::show_toast(&obj, gettext("Sponsored message reported"));
                            obj.dismiss_sponsored_message(&sponsored_message, false);
                            break;
                        }
                        Ok(tdlib::enums::ReportSponsoredResult::AdsHidden) => {
                            utils::show_toast(&obj, gettext("Sponsored messages hidden"));
                            obj.dismiss_sponsored_message(&sponsored_message, true);
                            break;
                        }
                        Ok(tdlib::enums::ReportSponsoredResult::PremiumRequired) => {
                            utils::show_toast(
                                &obj,
                                gettext("Telegram Premium is required to hide sponsored messages"),
                            );
                            break;
                        }
                        Ok(tdlib::enums::ReportSponsoredResult::Failed) => {
                            utils::show_toast(&obj, gettext("Failed to report sponsored message"));
                            break;
                        }
                        Ok(tdlib::enums::ReportSponsoredResult::OptionRequired(data)) => {
                            let Some(chosen_id) = obj
                                .choose_sponsored_report_option(&data.title, &data.options)
                                .await
                            else {
                                break;
                            };
                            option_id = chosen_id;
                        }
                        Err(e) => {
                            log::warn!("Failed to report sponsored message: {e:?}");
                            utils::show_toast(&obj, gettext("Failed to report sponsored message"));
                            break;
                        }
                    }
                }
            }
        ));
    }

    async fn choose_sponsored_report_option(
        &self,
        title: &str,
        options: &[tdlib::types::ReportOption],
    ) -> Option<String> {
        let window = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())?;

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .build();
        list.add_css_class("boxed-list");

        for option in options {
            let row = gtk::ListBoxRow::new();
            let label = gtk::Label::builder()
                .label(option.text.as_str())
                .wrap(true)
                .xalign(0.0)
                .build();
            row.set_child(Some(&label));
            list.append(&row);
        }
        if let Some(first) = list.row_at_index(0) {
            list.select_row(Some(&first));
        }

        let dialog = adw::AlertDialog::builder()
            .heading(title)
            .body(gettext("Why are you reporting this sponsored message?"))
            .extra_child(&list)
            .build();
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("report", &gettext("_Report")),
        ]);
        dialog.set_default_response(Some("report"));
        dialog.set_response_appearance("report", adw::ResponseAppearance::Destructive);

        if dialog.choose_future(Some(&window)).await != "report" {
            return None;
        }

        let index = list.selected_row().map(|row| row.index()).unwrap_or(0);
        options.get(index as usize).map(|option| option.id.clone())
    }

    fn dismiss_sponsored_message(&self, sponsored_message: &model::SponsoredMessage, all: bool) {
        let Some(chat_history) = self
            .ancestor(ui::ChatHistory::static_type())
            .and_downcast::<ui::ChatHistory>()
        else {
            return;
        };

        if all {
            chat_history.remove_all_sponsored_messages();
        } else {
            chat_history.remove_sponsored_message(sponsored_message);
        }
    }

    /// Prepares the context menu of this message.
    ///
    /// The `can_be_*` properties of a message are only fetched when its
    /// context menu is opened, instead of for every message in the history.
    fn prepare_message_menu(&self) {
        if let Some(message) = self.message().downcast_ref::<model::Message>() {
            message.fetch_properties();
        }
    }

    /// Saves the document of this message to Downloads or to a location
    /// chosen by the user.
    async fn save_document(&self, save_as: bool) {
        let Ok(message) = self.message().downcast::<model::Message>() else {
            return;
        };
        let tdlib::enums::MessageContent::MessageDocument(data) = message.content().0 else {
            return;
        };

        let file = data.document.document;
        let file_name = if data.document.file_name.is_empty() {
            std::path::Path::new(&file.local.path)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file")
                .to_string()
        } else {
            data.document.file_name
        };
        let session = message.chat_().session_();

        let (destination, is_downloads) = if save_as {
            let Some(parent) = self
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            else {
                return;
            };

            let dialog = gtk::FileDialog::new();
            let title = gettext("Save File");
            dialog.set_title(&title);
            dialog.set_initial_name(Some(&file_name));

            let Ok(destination) = dialog.save_future(Some(&parent)).await else {
                return;
            };

            (SaveDestination::File(destination), false)
        } else {
            (SaveDestination::Downloads, true)
        };

        let model_file = session.file(&file);
        if model_file.status() != model::FileStatus::Downloaded {
            utils::show_toast(self, gettext("Downloading file…"));
        }

        // Resolve the current state first: the message content contains a
        // snapshot that can be stale after the cache is cleared.
        let path = match session.download_file(file.id).await {
            Ok(file) if !file.local.path.is_empty() => file.local.path,
            Ok(_) => {
                log::warn!("Downloaded file {} has no local path", file.id);
                if self.root().is_some() {
                    utils::show_toast(self, gettext("Failed to save file"));
                }
                return;
            }
            Err(err) => {
                log::warn!("Failed to download file {}: {err:?}", file.id);
                if self.root().is_some() {
                    utils::show_toast(self, gettext("Failed to save file"));
                }
                return;
            }
        };

        match save::save_file(&path, &file_name, destination).await {
            Ok(()) => {
                if self.root().is_some() {
                    let title = if is_downloads {
                        gettext("Saved to Downloads")
                    } else {
                        gettext("Saved")
                    };
                    utils::show_toast(self, title);
                }
            }
            Err(err) => {
                log::warn!("Failed to save file: {err}");
                if self.root().is_some() {
                    utils::show_toast(self, gettext("Failed to save file"));
                }
            }
        }
    }

    fn copy_text(&self) {
        let bubble = self.bubble();
        let label = find_message_caption(bubble.upcast_ref::<gtk::Widget>());

        let Some(label) = label else {
            return;
        };

        let text = label.selected_text().unwrap_or_else(|| label.plain_text());

        if text.is_empty() {
            return;
        }

        self.clipboard().set_text(&text);
        utils::show_toast(self, gettext("Copied to clipboard"));
    }

    fn update_actions(&self) {
        self.action_set_enabled("message-row.reply", self.can_reply_to_message());
        self.action_set_enabled("message-row.edit", self.can_edit_message());
        if let Some(message) = self.message().downcast_ref::<model::Message>() {
            self.action_set_enabled(
                "message-row.open-thread",
                self.thread().is_none()
                    && (message.can_get_message_thread()
                        || message.interaction_info().reply_count() > 0),
            );
        } else {
            self.action_set_enabled("message-row.open-thread", false);
        }

        if let Some(message) = self.message().downcast_ref::<model::Message>() {
            self.action_set_enabled("message-row.delete", message.can_be_deleted_only_for_self());
            self.action_set_enabled(
                "message-row.revoke-delete",
                message.can_be_deleted_for_all_users(),
            );
        } else {
            self.action_set_enabled("message-row.delete", false);
            self.action_set_enabled("message-row.revoke-delete", false);
        }

        if let Some(message) = self.message().downcast_ref::<model::Message>() {
            self.action_set_enabled("message-row.react-menu", message.chat_().can_react());
        } else {
            self.action_set_enabled("message-row.react-menu", false);
        }

        self.action_set_enabled(
            "message-row.open",
            matches!(
                self.imp().current_kind.get(),
                Some(ContentKind::Location | ContentKind::Venue)
            ),
        );

        if let Some(sponsored_message) = self.message().downcast_ref::<model::SponsoredMessage>() {
            self.action_set_enabled("message-row.report", sponsored_message.can_be_reported());
        } else {
            self.action_set_enabled("message-row.report", false);
        }
    }

    fn update_content(&self, message: glib::Object) {
        let imp = self.imp();
        let kind = ContentKind::from_message(&message);
        let same_kind = imp.current_kind.get() == Some(kind);
        let same_message = imp.content_message.borrow().as_ref() == Some(&message);
        let bubble = self.bubble();

        let is_outgoing = if let Some(message_) = message.downcast_ref::<model::Message>() {
            // Do not mark channel messages as outgoing
            match message_.chat_().chat_type() {
                model::ChatType::Supergroup(data) if data.is_channel() => false,
                _ => message_.is_outgoing(),
            }
        } else {
            false
        };

        if same_kind && same_message {
            // The message is unchanged, but the way it is displayed may have
            // changed, e.g. when it became the representative of a media
            // album with a second member.
            if let Some(body) = imp.bodies.borrow().get(&kind).cloned() {
                set_body_message(kind, &body, &message);
            }
            return;
        }

        let old_kind = imp.current_kind.take();
        if let Some(old_kind) = old_kind {
            // Media bodies can transition directly to the next media item:
            // `MessageMedia::set_message` disconnects the old handlers and
            // `MediaAlbum::bind` recycles/unbinds the old tiles itself.
            let skip_clear = old_kind == kind && kind == ContentKind::Media;
            if !skip_clear {
                if let Some(old_body) = imp.bodies.borrow().get(&old_kind).cloned() {
                    clear_body(old_kind, &old_body);
                }
            }
        }
        if message.is::<model::Message>() {
            bubble.begin_message_update();
        } else {
            bubble.clear();
        }

        let body = self.get_or_create_body(kind, &bubble);

        if let Some(message) = message.downcast_ref::<model::Message>() {
            bubble.update_from_message(message, kind.hide_sender());
        }
        bubble.set_type_class(kind.type_class());

        set_body_message(kind, &body, &message);
        bubble.body_stack().set_visible_child(&body);

        let suffix = imp.suffixes.borrow().get(&kind).cloned();
        let suffix_stack = bubble.suffix_stack();
        if let Some(suffix) = suffix {
            suffix_stack.set_visible(true);
            suffix_stack.set_visible_child(&suffix);
        } else {
            suffix_stack.set_visible(false);
        }

        imp.current_kind.set(Some(kind));
        imp.content_message.replace(Some(message));

        if is_outgoing {
            bubble.set_halign(gtk::Align::End);
        } else {
            bubble.set_halign(gtk::Align::Start);
        }
    }

    fn get_or_create_body(&self, kind: ContentKind, bubble: &ui::MessageBubble) -> gtk::Widget {
        let imp = self.imp();

        if let Some(body) = imp.bodies.borrow().get(&kind).cloned() {
            imp.body_lru.borrow_mut().retain(|k| *k != kind);
            imp.body_lru.borrow_mut().push_back(kind);
            return body;
        }

        let body = create_body(kind);
        body.set_hexpand(true);
        body.set_valign(gtk::Align::Start);

        if let Some(suffix) = take_body_suffix_widget(kind, &body) {
            suffix.set_hexpand(true);
            bubble.suffix_stack().add_child(&suffix);
            imp.suffixes.borrow_mut().insert(kind, suffix);
        }

        bubble.body_stack().add_child(&body);
        imp.bodies.borrow_mut().insert(kind, body.clone());
        imp.body_lru.borrow_mut().push_back(kind);

        while imp.body_lru.borrow().len() > BODY_CACHE_LIMIT {
            let evict_kind = imp.body_lru.borrow_mut().pop_front();
            let Some(evict_kind) = evict_kind else {
                break;
            };
            if imp.current_kind.get() == Some(evict_kind) || evict_kind == kind {
                imp.body_lru.borrow_mut().push_back(evict_kind);
                break;
            }

            let evicted_body = imp.bodies.borrow_mut().remove(&evict_kind);
            if let Some(evict_body) = evicted_body {
                clear_body(evict_kind, &evict_body);
                bubble.body_stack().remove(&evict_body);
                if let Some(suffix) = imp.suffixes.borrow_mut().remove(&evict_kind) {
                    bubble.suffix_stack().remove(&suffix);
                }
            }
        }

        body
    }

    pub(crate) fn clear_message(&self) {
        self.clear_content();

        let imp = self.imp();
        let previous = imp.message.replace(None);
        if let Some(previous) = previous {
            if let Some(message) = previous.downcast_ref::<model::Message>() {
                if let Some(handler_id) = imp.chat_properties_handler_id.take() {
                    message.chat_().disconnect(handler_id);
                }
                for handler_id in imp.properties_handler_ids.borrow_mut().drain(..) {
                    message.disconnect(handler_id);
                }
            } else {
                imp.chat_properties_handler_id.take();
                imp.properties_handler_ids.borrow_mut().clear();
            }
        }

        if let Some(avatar) = imp.avatar.borrow().as_ref() {
            avatar.set_item(None);
            avatar.set_custom_text(None);
            avatar.set_cursor_from_name(None);
        }
    }
}

fn item_user(item: &glib::Object) -> Option<model::User> {
    if let Some(user) = item.downcast_ref::<model::User>() {
        return Some(user.clone());
    }
    if let Some(chat) = item.downcast_ref::<model::Chat>() {
        return chat.chat_type().user();
    }
    None
}

fn create_body(kind: ContentKind) -> gtk::Widget {
    match kind {
        ContentKind::Text => <ui::MessageText as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Media => <ui::MessageMedia as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Animation => <ui::MessageAnimation as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Document => <ui::MessageDocument as ui::MessageBodyExt>::new().upcast(),
        ContentKind::VideoNote => <ui::MessageVideoNote as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Voice => <ui::MessageVoiceNote as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Location => <ui::MessageLocation as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Venue => <ui::MessageVenue as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Sticker => <ui::MessageSticker as ui::MessageBodyExt>::new().upcast(),
        ContentKind::Sponsored => <ui::MessageSponsored as ui::MessageBodyExt>::new().upcast(),
    }
}

fn take_body_suffix_widget(kind: ContentKind, body: &gtk::Widget) -> Option<gtk::Widget> {
    match kind {
        ContentKind::Location => body
            .downcast_ref::<ui::MessageLocation>()
            .and_then(ui::MessageBodyExt::take_suffix_widget),
        ContentKind::Venue => body
            .downcast_ref::<ui::MessageVenue>()
            .and_then(ui::MessageBodyExt::take_suffix_widget),
        _ => None,
    }
}

fn set_body_message(kind: ContentKind, body: &gtk::Widget, message: &glib::Object) {
    match kind {
        ContentKind::Text => body
            .downcast_ref::<ui::MessageText>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Media => body
            .downcast_ref::<ui::MessageMedia>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Animation => body
            .downcast_ref::<ui::MessageAnimation>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Document => body
            .downcast_ref::<ui::MessageDocument>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::VideoNote => body
            .downcast_ref::<ui::MessageVideoNote>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Voice => body
            .downcast_ref::<ui::MessageVoiceNote>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Location => body
            .downcast_ref::<ui::MessageLocation>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Venue => body
            .downcast_ref::<ui::MessageVenue>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Sticker => body
            .downcast_ref::<ui::MessageSticker>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
        ContentKind::Sponsored => body
            .downcast_ref::<ui::MessageSponsored>()
            .unwrap()
            .set_message(message.downcast_ref().unwrap()),
    }
}

fn clear_body(kind: ContentKind, body: &gtk::Widget) {
    match kind {
        ContentKind::Text => body.downcast_ref::<ui::MessageText>().unwrap().clear(),
        ContentKind::Media => body.downcast_ref::<ui::MessageMedia>().unwrap().clear(),
        ContentKind::Animation => body.downcast_ref::<ui::MessageAnimation>().unwrap().clear(),
        ContentKind::Document => body.downcast_ref::<ui::MessageDocument>().unwrap().clear(),
        ContentKind::VideoNote => body.downcast_ref::<ui::MessageVideoNote>().unwrap().clear(),
        ContentKind::Voice => body.downcast_ref::<ui::MessageVoiceNote>().unwrap().clear(),
        ContentKind::Location => body.downcast_ref::<ui::MessageLocation>().unwrap().clear(),
        ContentKind::Venue => body.downcast_ref::<ui::MessageVenue>().unwrap().clear(),
        ContentKind::Sticker => body.downcast_ref::<ui::MessageSticker>().unwrap().clear(),
        ContentKind::Sponsored => body.downcast_ref::<ui::MessageSponsored>().unwrap().clear(),
    }
}

fn find_message_caption(widget: &gtk::Widget) -> Option<ui::MessageCaption> {
    if let Some(label) = widget.downcast_ref::<ui::MessageCaption>() {
        if label.is_visible() && !label.is_empty() {
            return Some(label.clone());
        }
    }

    let mut child = widget.first_child();
    while let Some(child_) = child {
        if let Some(label) = find_message_caption(&child_) {
            return Some(label);
        }
        child = child_.next_sibling();
    }

    None
}
