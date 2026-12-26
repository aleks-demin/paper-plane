mod album_layout;
mod base;
mod bubble;
mod caption;
mod document;
mod file_status;
mod indicators;
mod location;
mod media_album;
mod media_album_grid;
mod media_album_layout;
mod media_download_button;
mod media_loader;
mod media_photo_tile;
mod media_picture;
mod media_thumbnail;
mod media_video_tile;
mod photo;
mod reactions;
mod reactions_chooser;
mod reply;
mod sponsored;
mod sticker;
mod text;
mod venue;
mod video;
mod voice;

use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::base::MessageBase;
pub(crate) use self::base::MessageBaseExt;
pub(crate) use self::base::MessageBaseImpl;
pub(crate) use self::bubble::MessageBubble;
pub(crate) use self::document::MessageDocument;
pub(crate) use self::document::StatusIndicator as MessageDocumentStatusIndicator;
pub(crate) use self::file_status::FileStatus;
pub(crate) use self::indicators::MessageIndicators;
pub(crate) use self::caption::MessageCaption;
pub(crate) use self::location::MessageLocation;
pub(crate) use self::media_album::MessageMediaAlbum;
pub(crate) use self::media_album_grid::MediaAlbumGrid;
pub(crate) use self::media_download_button::MediaDownloadButton;
pub(crate) use self::media_loader::MediaLoader;
pub(crate) use self::media_photo_tile::MediaPhotoTile;
pub(crate) use self::media_picture::MediaPicture;
pub(crate) use self::media_thumbnail::MediaThumbnail;
pub(crate) use self::media_video_tile::MediaVideoTile;
pub(crate) use self::photo::MessagePhoto;
pub(crate) use self::reactions::MessageReactions;
pub(crate) use self::reactions_chooser::ReactionsChooser;
pub(crate) use self::reply::MessageReply;
pub(crate) use self::sponsored::MessageSponsored;
pub(crate) use self::sticker::MessageSticker;
pub(crate) use self::text::MessageText;
pub(crate) use self::venue::MessageVenue;
pub(crate) use self::video::MessageVideo;
pub(crate) use self::voice::MessageVoiceNote;
use crate::model;
use crate::ui;
use crate::utils;

const AVATAR_SIZE: i32 = 32;
const SPACING: i32 = 6;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/mod.ui")]
    pub(crate) struct Row {
        /// A `model::Message` or `SponsoredMessage`
        pub(super) message: RefCell<Option<glib::Object>>,
        pub(super) content: RefCell<Option<gtk::Widget>>,
        pub(super) avatar: RefCell<Option<ui::Avatar>>,
        /// The signal handler ids of the `can_be_*` properties of the current
        /// message, which are used to update the actions when the properties
        /// are fetched lazily.
        pub(super) properties_handler_ids: RefCell<Vec<glib::SignalHandlerId>>,
        /// The signal handler id of the `available-reactions` property of the
        /// current message's chat, which is used to update the actions when
        /// the chat's reaction settings change.
        pub(super) chat_properties_handler_id: RefCell<Option<glib::SignalHandlerId>>,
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
            klass.install_action("message-row.edit", None, move |widget, _, _| widget.edit());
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
                vec![glib::ParamSpecObject::builder::<glib::Object>("message")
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
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.message().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let Some(avatar) = self.avatar.borrow().as_ref() {
                avatar.unparent();
            }

            if let Some(content) = self.content.borrow().as_ref() {
                content.unparent();
            }
        }
    }

    impl WidgetImpl for Row {}
}

glib::wrapper! {
    pub(crate) struct Row(ObjectSubclass<imp::Row>)
        @extends gtk::Widget;
}

#[gtk::template_callbacks]
impl Row {
    pub(crate) fn new(message: &glib::Object) -> Self {
        let layout_manager = gtk::BoxLayout::builder().spacing(SPACING).build();
        glib::Object::builder()
            .property("layout-manager", layout_manager)
            .property("message", message)
            .build()
    }

    #[template_callback]
    fn on_released(&self, n_press: i32, _x: f64, _y: f64) {
        if n_press == 2 && self.can_reply_to_message() {
            self.reply();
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
            &window,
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
            let is_text_message = matches!(
                message.content().0,
                tdlib::enums::MessageContent::MessageText(_)
            );

            // TODO: Support more message types in the future
            is_text_message && message.can_be_edited() && message.chat_().can_send_messages()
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

        // Insert at the beginning
        avatar.insert_after(self, gtk::Widget::NONE);

        imp.avatar.replace(Some(avatar.clone()));
        avatar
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

        if dialog.choose_future(&window).await != "report" {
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

    fn copy_text(&self) {
        let label = self
            .imp()
            .content
            .borrow()
            .as_ref()
            .and_then(|content| find_message_caption(content));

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

        if let Some(sponsored_message) = self.message().downcast_ref::<model::SponsoredMessage>() {
            self.action_set_enabled("message-row.report", sponsored_message.can_be_reported());
        } else {
            self.action_set_enabled("message-row.report", false);
        }
    }

    fn update_content(&self, message: glib::Object) {
        use tdlib::enums::MessageContent::*;

        let is_outgoing = if let Some(message_) = message.downcast_ref::<model::Message>() {
            // Do not mark channel messages as outgoing
            let is_outgoing = match message_.chat_().chat_type() {
                model::ChatType::Supergroup(data) if data.is_channel() => false,
                _ => message_.is_outgoing(),
            };

            if message_.media_album().is_some_and(|album| album.len() >= 2) {
                // The message represents a media album, which is displayed as
                // a grid of tiles instead of as its individual content.
                self.update_specific_content::<_, ui::MessageMediaAlbum>(message_);
            } else {
                match message_.content().0 {
                    MessageAnimation(_) | MessageVideo(_) => {
                        self.update_specific_content::<_, ui::MessageVideo>(message_);
                    }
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
                        self.update_specific_content::<_, ui::MessageSticker>(message_);
                    }
                    MessageLocation(_) => {
                        self.update_specific_content::<_, ui::MessageLocation>(message_);
                    }
                    MessagePhoto(_) => {
                        self.update_specific_content::<_, ui::MessagePhoto>(message_);
                    }
                    MessageSticker(data)
                        if matches!(
                            data.sticker.format,
                            tdlib::enums::StickerFormat::Webp
                                | tdlib::enums::StickerFormat::Tgs
                                | tdlib::enums::StickerFormat::Webm
                        ) =>
                    {
                        self.update_specific_content::<_, ui::MessageSticker>(message_);
                    }
                    MessageDocument(_) => {
                        self.update_specific_content::<_, ui::MessageDocument>(message_);
                    }
                    MessageVoiceNote(_) => {
                        self.update_specific_content::<_, ui::MessageVoiceNote>(message_);
                    }
                    MessageVenue(_) => {
                        self.update_specific_content::<_, ui::MessageVenue>(message_);
                    }
                    _ => {
                        self.update_specific_content::<_, ui::MessageText>(message_);
                    }
                }
            }

            is_outgoing
        } else if let Some(sponsored_message) = message.downcast_ref::<model::SponsoredMessage>() {
            self.update_specific_content::<_, ui::MessageSponsored>(sponsored_message);
            false
        } else {
            false
        };

        let content_ref = self.imp().content.borrow();
        let content = content_ref.as_ref().unwrap();

        if is_outgoing {
            content.set_halign(gtk::Align::End);
        } else {
            content.set_halign(gtk::Align::Start);
        }
    }

    fn update_specific_content<M, B>(&self, message: &M)
    where
        B: MessageBaseExt<Message = M>,
    {
        let mut content_ref = self.imp().content.borrow_mut();
        match content_ref.as_ref().and_then(|c| c.downcast_ref::<B>()) {
            Some(content) => {
                content.set_message(message);
            }
            None => {
                if let Some(old_content) = &*content_ref {
                    old_content.unparent();
                }
                log::debug!(
                    "Row::update_specific_content: creating {}",
                    std::any::type_name::<B>(),
                );

                let content = B::new(message);
                content.set_hexpand(true);
                content.set_valign(gtk::Align::Start);

                // Insert at the end
                content.insert_before(self, gtk::Widget::NONE);

                *content_ref = Some(content.upcast());
            }
        }
    }
}

fn find_message_caption(widget: &gtk::Widget) -> Option<ui::MessageCaption> {
    if let Some(label) = widget.downcast_ref::<ui::MessageCaption>() {
        return Some(label.clone());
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
