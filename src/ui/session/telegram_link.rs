use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Session;
use crate::i18n::gettext_f;
use crate::utils;

impl Session {
    /// Opens a Telegram link in this session, falling back to the default URI
    /// handler for non-Telegram links.
    pub(crate) fn open_telegram_link(&self, url: &str) {
        if !crate::telegram_link::is_telegram_url(url) {
            utils::open_uri(url);
            return;
        }

        let Some(session) = self.model() else {
            return;
        };
        let client_id = session.client_().id();
        let url = url.to_string();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let link_type =
                    match tdlib::functions::get_internal_link_type(url.clone(), client_id).await {
                        Ok(link_type) => link_type,
                        Err(e) => {
                            log::debug!("Failed to resolve Telegram link {url}: {e:?}");
                            utils::show_toast(&obj, gettext("Couldn't open this link"));
                            return;
                        }
                    };

                obj.handle_telegram_link(link_type, url).await;
            }
        ));
    }

    async fn handle_telegram_link(&self, link_type: tdlib::enums::InternalLinkType, url: String) {
        use tdlib::enums::InternalLinkType;

        match link_type {
            InternalLinkType::Message(_) => {
                self.open_message_link(url).await;
            }
            InternalLinkType::PublicChat(data) => {
                if !self
                    .open_public_chat(data.chat_username, data.open_profile, url)
                    .await
                {
                    utils::show_toast(self, gettext("Couldn't open this link"));
                }
            }
            InternalLinkType::ChatInvite(data) => {
                self.open_chat_invite(data.invite_link).await;
            }
            InternalLinkType::BotStart(data) => {
                if !self
                    .open_bot_start(data.bot_username, data.start_parameter, data.autostart, url)
                    .await
                {
                    utils::show_toast(self, gettext("Couldn't open this link"));
                }
            }
            InternalLinkType::UserPhoneNumber(data) => {
                if !self
                    .open_user_phone_number(data.phone_number, data.open_profile)
                    .await
                {
                    utils::show_toast(self, gettext("Couldn't open this link"));
                }
            }
            InternalLinkType::SavedMessages => {
                let Some(session) = self.model() else {
                    return;
                };
                let me_id = session.me_().id();
                if !self.open_private_chat_with_user(me_id).await {
                    utils::show_toast(self, gettext("Couldn't open this chat"));
                }
            }
            _ => {
                log::debug!("Unsupported Telegram link: {url}");
                utils::show_toast(self, gettext("This Telegram link isn't supported yet"));
            }
        }
    }

    async fn open_message_link(&self, url: String) {
        let Some(session) = self.model() else {
            return;
        };
        let client_id = session.client_().id();

        let info = match tdlib::functions::get_message_link_info(url.clone(), client_id).await {
            Ok(tdlib::enums::MessageLinkInfo::MessageLinkInfo(info)) => info,
            Err(e) => {
                log::debug!("Failed to resolve message link {url}: {e:?}");
                utils::show_toast(self, gettext("Couldn't open this link"));
                return;
            }
        };

        if info.chat_id == 0 {
            utils::show_toast(self, gettext("Couldn't open this link"));
            return;
        }

        if let Some(message) = info.message {
            self.reveal_message_in_chat(info.chat_id, message.id);
            return;
        }

        if !self.open_chat_by_id(info.chat_id).await {
            utils::show_toast(self, gettext("Couldn't open this chat"));
        }
    }

    async fn open_public_chat(&self, username: String, open_profile: bool, url: String) -> bool {
        let Some(session) = self.model() else {
            return false;
        };
        let client_id = session.client_().id();

        let chat = match tdlib::functions::search_public_chat(username, client_id).await {
            Ok(tdlib::enums::Chat::Chat(chat)) => chat,
            Err(e) => {
                log::debug!("Failed to resolve public chat link {url}: {e:?}");
                return false;
            }
        };

        if let tdlib::enums::ChatType::Private(data) = chat.r#type {
            if open_profile {
                self.show_user_by_id(data.user_id);
                return true;
            }
            return self.open_private_chat_with_user(data.user_id).await;
        }

        self.open_chat_by_id(chat.id).await
    }

    async fn open_bot_start(
        &self,
        bot_username: String,
        start_parameter: String,
        autostart: bool,
        url: String,
    ) -> bool {
        let Some(session) = self.model() else {
            return false;
        };
        let client_id = session.client_().id();

        let chat = match tdlib::functions::search_public_chat(bot_username.clone(), client_id).await
        {
            Ok(tdlib::enums::Chat::Chat(chat)) => chat,
            Err(e) => {
                log::debug!("Failed to resolve bot link {url}: {e:?}");
                return false;
            }
        };

        let tdlib::enums::ChatType::Private(data) = chat.r#type else {
            return false;
        };
        let bot_user_id = data.user_id;

        if !self.open_chat_by_id(chat.id).await {
            return false;
        }

        if autostart || !start_parameter.is_empty() {
            if let Err(e) = tdlib::functions::send_bot_start_message(
                bot_user_id,
                chat.id,
                start_parameter,
                client_id,
            )
            .await
            {
                log::debug!("Failed to start bot {bot_username}: {e:?}");
            }
        }

        true
    }

    async fn open_user_phone_number(&self, phone_number: String, open_profile: bool) -> bool {
        let Some(session) = self.model() else {
            return false;
        };
        let client_id = session.client_().id();

        let td_user =
            match tdlib::functions::search_user_by_phone_number(phone_number, false, client_id)
                .await
            {
                Ok(tdlib::enums::User::User(user)) => user,
                Err(e) => {
                    log::debug!("Failed to resolve phone number link: {e:?}");
                    return false;
                }
            };

        let user = session.upsert_user(td_user);
        if open_profile {
            self.show_user_page(&user);
            true
        } else {
            self.open_private_chat_with_user(user.id()).await
        }
    }

    async fn open_chat_invite(&self, invite_link: String) {
        let Some(session) = self.model() else {
            return;
        };
        let client_id = session.client_().id();

        let info =
            match tdlib::functions::check_chat_invite_link(invite_link.clone(), client_id).await {
                Ok(tdlib::enums::ChatInviteLinkInfo::ChatInviteLinkInfo(info)) => info,
                Err(e) => {
                    log::debug!("Failed to check invite link {invite_link}: {e:?}");
                    utils::show_toast(self, gettext("Couldn't open this invite link"));
                    return;
                }
            };

        // If the chat is already accessible, e.g. because the user is already
        // a member, open it directly instead of asking to join it.
        if info.chat_id != 0 && self.open_chat_by_id(info.chat_id).await {
            return;
        }

        let Some(window) = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
        else {
            return;
        };

        let title = if info.title.is_empty() {
            gettext("Join Chat")
        } else {
            info.title.clone()
        };
        let member_count = gettext_f(
            "{count} members",
            &[("count", &info.member_count.to_string())],
        );
        let body = if info.description.trim().is_empty() {
            member_count
        } else {
            format!("{}\n\n{}", info.description.trim(), member_count)
        };

        let action = if info.creates_join_request {
            gettext("_Request to Join")
        } else {
            gettext("_Join")
        };
        let dialog = adw::AlertDialog::builder()
            .heading(title)
            .body(body)
            .build();
        dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("join", &action)]);
        dialog.set_default_response(Some("join"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("join", adw::ResponseAppearance::Suggested);

        if dialog.choose_future(Some(&window)).await != "join" {
            return;
        }

        match tdlib::functions::join_chat_by_invite_link(invite_link, client_id).await {
            Ok(tdlib::enums::Chat::Chat(chat)) => {
                if !self.open_chat_by_id(chat.id).await {
                    utils::show_toast(self, gettext("Couldn't open this chat"));
                }
            }
            Err(e) => {
                log::debug!("Failed to join chat by invite link: {e:?}");
                if e.message == "INVITE_REQUEST_SENT" {
                    utils::show_toast(self, gettext("Join request sent"));
                } else {
                    utils::show_toast(
                        self,
                        gettext_f("Failed to join chat: {error}", &[("error", &e.message)]),
                    );
                }
            }
        }
    }

    async fn open_chat_by_id(&self, chat_id: i64) -> bool {
        let Some(session) = self.model() else {
            return false;
        };
        let client_id = session.client_().id();

        if session.try_chat(chat_id).is_none() {
            if let Err(e) = tdlib::functions::get_chat(chat_id, client_id).await {
                log::debug!("Failed to download chat {chat_id}: {e:?}");
                return false;
            }
        }

        if session.wait_for_chat(chat_id).await.is_none() {
            log::warn!("Chat {chat_id} is still not known after downloading it");
            return false;
        }

        self.select_chat(chat_id);
        true
    }

    async fn open_private_chat_with_user(&self, user_id: i64) -> bool {
        let Some(session) = self.model() else {
            return false;
        };
        let client_id = session.client_().id();

        match tdlib::functions::create_private_chat(user_id, true, client_id).await {
            Ok(tdlib::enums::Chat::Chat(data)) => self.open_chat_by_id(data.id).await,
            Err(e) => {
                log::debug!("Failed to create private chat with user {user_id}: {e:?}");
                false
            }
        }
    }
}
