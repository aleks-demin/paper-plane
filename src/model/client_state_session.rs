use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::OnceLock;

use glib::clone;
use glib::prelude::*;
use glib::subclass::prelude::*;
use glib::subclass::Signal;
use glib::Properties;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::types::ChatId;
use crate::types::SecretChatId;
use crate::types::UserId;
use crate::utils;

const CUSTOM_EMOJI_CACHE_LIMIT: usize = 512;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ClientStateSession)]
    pub(crate) struct ClientStateSession {
        pub(super) chats: RefCell<HashMap<i64, model::Chat>>,
        pub(super) users: RefCell<HashMap<i64, model::User>>,
        pub(super) basic_groups: RefCell<HashMap<i64, model::BasicGroup>>,
        pub(super) supergroups: RefCell<HashMap<i64, model::Supergroup>>,
        pub(super) secret_chats: RefCell<HashMap<i32, model::SecretChat>>,
        pub(super) files: model::FileStore,
        pub(super) custom_emoji_textures: RefCell<HashMap<i64, gdk::Texture>>,
        pub(super) custom_emoji_waiters:
            RefCell<HashMap<i64, Vec<async_channel::Sender<Option<gdk::Texture>>>>>,

        #[property(get, set, construct_only)]
        pub(super) client: glib::WeakRef<model::Client>,
        #[property(get)]
        pub(super) me: glib::WeakRef<model::User>,
        #[property(get = Self::main_chat_list)]
        pub(super) main_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::archive_chat_list)]
        pub(super) archive_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::chat_folder_list)]
        pub(super) chat_folder_list: OnceCell<model::ChatFolderList>,
        #[property(get)]
        pub(super) private_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) group_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) channel_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        pub(super) media_manager: OnceCell<model::MediaManager>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientStateSession {
        const NAME: &'static str = "ClientStateSession";
        type Type = super::ClientStateSession;
    }

    impl ObjectImpl for ClientStateSession {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("chat-added")
                    .param_types([i64::static_type()])
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            utils::spawn(clone!(
                #[weak]
                obj,
                async move {
                    if let Err(e) = tdlib::functions::set_option(
                        "notification_group_count_max".to_string(),
                        Some(tdlib::enums::OptionValue::Integer(
                            tdlib::types::OptionValueInteger { value: 5 },
                        )),
                        obj.client_().id(),
                    )
                    .await
                    {
                        log::warn!(
                            "Error setting the notification_group_count_max option: {:?}",
                            e
                        );
                    }

                    obj.fetch_chats();
                }
            ));
        }
    }

    impl ClientStateSession {
        /// Returns the main chat list.
        pub(crate) fn main_chat_list(&self) -> model::ChatList {
            self.main_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Main))
                .to_owned()
        }

        /// Returns the list of archived chats.
        pub(crate) fn archive_chat_list(&self) -> model::ChatList {
            self.archive_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Archive))
                .to_owned()
        }

        pub(crate) fn chat_folder_list(&self) -> model::ChatFolderList {
            self.chat_folder_list
                .get_or_init(|| model::ChatFolderList::from(&*self.obj()))
                .to_owned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientStateSession(ObjectSubclass<imp::ClientStateSession>);
}

impl ClientStateSession {
    pub(crate) fn new(client: &model::Client, me: tdlib::types::User) -> Self {
        let obj: Self = glib::Object::builder().property("client", client).build();
        obj.imp().me.set(Some(&obj.upsert_user(me)));
        obj
    }

    pub(crate) fn client_(&self) -> model::Client {
        self.client().unwrap()
    }

    pub(crate) fn me_(&self) -> model::User {
        self.me().unwrap()
    }

    /// Returns the [`MediaManager`] used by this session.
    pub(crate) fn media_manager(&self) -> &model::MediaManager {
        self.imp()
            .media_manager
            .get_or_init(|| model::MediaManager::new(self))
    }

    /// Returns the cached texture of the given custom emoji, if it has already
    /// been loaded.
    pub(crate) fn custom_emoji_texture(&self, id: i64) -> Option<gdk::Texture> {
        self.imp().custom_emoji_textures.borrow().get(&id).cloned()
    }

    /// Requests the texture of the given custom emoji. If it is not cached
    /// yet, a single load is started and all callers wait on the same result.
    pub(crate) fn request_custom_emoji(
        &self,
        id: i64,
    ) -> async_channel::Receiver<Option<gdk::Texture>> {
        let (sender, receiver) = async_channel::unbounded();

        if let Some(texture) = self.custom_emoji_texture(id) {
            let _ = sender.try_send(Some(texture));
            return receiver;
        }

        let start_load = {
            let mut waiters = self.imp().custom_emoji_waiters.borrow_mut();
            match waiters.entry(id) {
                Entry::Occupied(mut entry) => {
                    entry.get_mut().push(sender);
                    false
                }
                Entry::Vacant(entry) => {
                    entry.insert(vec![sender]);
                    true
                }
            }
        };

        if start_load {
            let session = self.clone();
            utils::spawn(async move {
                let result = session.load_custom_emoji(id).await;

                if let Some(texture) = result.as_ref() {
                    let mut textures = session.imp().custom_emoji_textures.borrow_mut();
                    if textures.len() >= CUSTOM_EMOJI_CACHE_LIMIT {
                        textures.clear();
                    }
                    textures.insert(id, texture.clone());
                }

                let waiters = session
                    .imp()
                    .custom_emoji_waiters
                    .borrow_mut()
                    .remove(&id)
                    .unwrap_or_default();
                for waiter in waiters {
                    let _ = waiter.send(result.clone()).await;
                }
            });
        }

        receiver
    }

    async fn load_custom_emoji(&self, id: i64) -> Option<gdk::Texture> {
        let client_id = self.client_().id();
        let sticker = match tdlib::functions::get_custom_emoji_stickers(vec![id], client_id).await {
            Ok(tdlib::enums::Stickers::Stickers(data)) => data.stickers.into_iter().next(),
            Err(e) => {
                log::debug!("Failed to get custom emoji {id}: {e:?}");
                return None;
            }
        }?;

        let file = sticker
            .thumbnail
            .map(|thumbnail| thumbnail.file)
            .unwrap_or(sticker.sticker);
        let file = match self.download_file(file.id).await {
            Ok(file) => file,
            Err(e) => {
                log::debug!("Failed to download custom emoji {id}: {e:?}");
                return None;
            }
        };

        let path = file.local.path;
        let result = gio::spawn_blocking(move || gdk::Texture::from_filename(&path))
            .await
            .ok()?
            .ok()?;
        Some(result)
    }

    /// Returns all known chats sorted by title.
    pub(crate) fn chats(&self) -> Vec<model::Chat> {
        let mut chats: Vec<model::Chat> = self.imp().chats.borrow().values().cloned().collect();
        chats.sort_by_cached_key(|chat| chat.title().to_lowercase());
        chats
    }

    /// Returns the `model::Chat` of the specified id, if present.
    pub(crate) fn try_chat(&self, id: ChatId) -> Option<model::Chat> {
        self.imp().chats.borrow().get(&id).cloned()
    }

    /// Waits until the `model::Chat` of the specified id is known to this
    /// session, if it isn't already.
    pub(crate) async fn wait_for_chat(&self, id: ChatId) -> Option<model::Chat> {
        if let Some(chat) = self.try_chat(id) {
            return Some(chat);
        }

        let (sender, receiver) = async_channel::bounded(1);
        let handler_id = self.connect_local("chat-added", false, move |values| {
            let added_id = values[1].get::<ChatId>().unwrap();
            if added_id == id {
                let _ = sender.try_send(());
            }
            None
        });

        // Check once more after connecting, in case the chat was added between
        // the initial check and the signal connection.
        if let Some(chat) = self.try_chat(id) {
            self.disconnect(handler_id);
            return Some(chat);
        }

        let received = receiver.recv().await;
        self.disconnect(handler_id);
        received.ok()?;
        self.try_chat(id)
    }

    /// Returns the `model::Chat` of the specified id. Panics if the chat is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::Chat` exists in the list.
    pub(crate) fn chat(&self, id: ChatId) -> model::Chat {
        self.try_chat(id)
            .expect("Failed to get expected model::Chat")
    }

    /// Returns the `model::User` of the specified id, if present.
    pub(crate) fn try_user(&self, id: UserId) -> Option<model::User> {
        self.imp().users.borrow().get(&id).cloned()
    }

    pub(crate) fn upsert_user(&self, td_user: tdlib::types::User) -> model::User {
        let mut users = self.imp().users.borrow_mut();

        match users.entry(td_user.id) {
            Entry::Occupied(entry) => {
                let user = entry.get();
                user.update(td_user);
                user.to_owned()
            }
            Entry::Vacant(entry) => {
                let user = model::User::new(self, td_user);
                entry.insert(user.clone());
                user
            }
        }
    }

    /// Returns the `model::User` of the specified id. Panics if the user is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::User` exists in the list.
    pub(crate) fn user(&self, user_id: UserId) -> model::User {
        self.imp().users.borrow().get(&user_id).unwrap().clone()
    }

    /// Returns the `model::BasicGroup` of the specified id. Panics if the basic group is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::BasicGroup` exists in the list.
    pub(crate) fn basic_group(&self, basic_group_id: i64) -> model::BasicGroup {
        self.imp()
            .basic_groups
            .borrow()
            .get(&basic_group_id)
            .expect("Failed to get expected model::BasicGroup")
            .clone()
    }

    /// Returns the `model::Supergroup` of the specified id. Panics if the supergroup is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::Supergroup` exists in the list.
    pub(crate) fn supergroup(&self, supergroup_id: i64) -> model::Supergroup {
        self.imp()
            .supergroups
            .borrow()
            .get(&supergroup_id)
            .expect("Failed to get expected model::Supergroup")
            .clone()
    }

    /// Returns the `model::SecretChat` of the specified id. Panics if the secret chat is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::SecretChat` exists in the list.
    pub(crate) fn secret_chat(&self, id: SecretChatId) -> model::SecretChat {
        self.imp()
            .secret_chats
            .borrow()
            .get(&id)
            .expect("Failed to get expected model::SecretChat")
            .clone()
    }

    /// Returns the shared model of the given TDLib file, creating it if
    /// necessary.
    ///
    /// The given snapshot only seeds the model. If the model is created,
    /// TDLib is queried for its current state, as updates may have arrived
    /// while no widget was watching the file.
    pub(crate) fn file(&self, seed: &tdlib::types::File) -> model::File {
        let (file, is_new) = self.imp().files.get_or_create(seed);
        if is_new {
            self.reconcile_file(&file);
        }
        file
    }

    /// Returns the shared model of the specified file, if it is currently
    /// held by someone.
    pub(crate) fn try_file(&self, file_id: i32) -> Option<model::File> {
        self.imp().files.get(file_id)
    }

    fn reconcile_file(&self, file: &model::File) {
        let file_id = file.id();
        let revision = file.revision();
        let client_id = self.client_().id();

        utils::spawn(clone!(
            #[weak]
            file,
            async move {
                match tdlib::functions::get_file(file_id, client_id).await {
                    Ok(tdlib::enums::File::File(data)) => {
                        file.apply_if_revision(revision, data);
                    }
                    Err(e) => {
                        log::warn!("Error getting file {file_id}: {e:?}");
                    }
                }
            }
        ));
    }

    pub(crate) fn fetch_chats(&self) {
        self.archive_chat_list().fetch();
        self.main_chat_list().fetch();
    }

    /// Fetches the contacts of the user.
    pub(crate) async fn fetch_contacts(&self) -> Result<Vec<model::User>, tdlib::types::Error> {
        let result = tdlib::functions::get_contacts(self.client_().id()).await;

        result.map(|data| {
            let tdlib::enums::Users::Users(users) = data;
            users.user_ids.into_iter().map(|id| self.user(id)).collect()
        })
    }

    fn set_private_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.private_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .private_chats_notification_settings
            .replace(settings);
        self.notify_private_chats_notification_settings();
    }

    fn set_group_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.group_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .group_chats_notification_settings
            .replace(settings);
        self.notify_group_chats_notification_settings();
    }

    fn set_channel_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.channel_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .channel_chats_notification_settings
            .replace(settings);
        self.notify_channel_chats_notification_settings();
    }

    /// Downloads a file of the specified id. This will only return when the file
    /// downloading has completed or has failed.
    ///
    /// The download progress is also reflected in the shared [`model::File`]
    /// of this file when one is alive.
    pub(crate) async fn download_file(
        &self,
        file_id: i32,
    ) -> Result<tdlib::types::File, tdlib::types::Error> {
        let client_id = self.client_().id();

        let existing = self
            .try_file(file_id)
            .map(|model| (model.revision(), model));
        let tdlib::enums::File::File(current) =
            tdlib::functions::get_file(file_id, client_id).await?;
        let model = if let Some((revision, model)) = existing {
            model.apply_if_revision(revision, current);
            model
        } else {
            let model = self.file(&current);
            model.apply(current);
            model
        };
        let revision = model.revision();

        let result = tdlib::functions::download_file(file_id, 5, 0, 0, true, client_id).await;

        result.map(|data| {
            let tdlib::enums::File::File(file) = data;
            model.apply_if_revision(revision, file.clone());
            file
        })
    }

    pub(crate) fn cancel_download_file(&self, file_id: i32) {
        let client_id = self.client_().id();
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::cancel_download_file(file_id, false, client_id).await
            {
                log::warn!("Error canceling a file: {:?}", e);
            }
        });
    }

    fn handle_chat_position_update(
        &self,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        use tdlib::enums::ChatList::*;

        match &position.list {
            Main => {
                self.main_chat_list().update_chat_position(chat, position);
            }
            Archive => {
                self.archive_chat_list()
                    .update_chat_position(chat, position);
            }
            Folder(data) => {
                self.chat_folder_list()
                    .update_chat_position(data.chat_folder_id, chat, position);
            }
        }
    }

    fn handle_file_update(&self, file: tdlib::types::File) {
        self.imp().files.update(file);
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        match update {
            NewChat(data) => {
                // No need to update the chat positions here, tdlib sends
                // the correct chat positions in other updates later
                let chat = model::Chat::new(self, data.chat);
                let chat_id = chat.id();
                self.imp().chats.borrow_mut().insert(chat_id, chat);
                self.emit_by_name::<()>("chat-added", &[&chat_id]);
            }
            ChatTitle(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatPhoto(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatViewAsTopics(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatPermissions(ref data) => self.chat(data.chat_id).handle_update(update),
            ForumTopic(ref data) => self.chat(data.chat_id).handle_update(update),
            ForumTopicInfo(ref data) => {
                if let Some(chat) = self.try_chat(data.info.chat_id) {
                    chat.handle_update(update);
                }
            }
            ChatLastMessage(ref data) => {
                let chat = self.chat(data.chat_id);
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatPosition(ref data) => {
                self.handle_chat_position_update(&self.chat(data.chat_id), &data.position)
            }
            ChatAddedToList(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatRemovedFromList(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatReadInbox(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatReadOutbox(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatDraftMessage(ref data) => {
                let chat = self.chat(data.chat_id);
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatFolders(_) => self.chat_folder_list().handle_update(update),
            ChatNotificationSettings(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatUnreadMentionCount(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatBlockList(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatIsMarkedAsUnread(ref data) => self.chat(data.chat_id).handle_update(update),
            DeleteMessages(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatAction(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageContent(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageEdited(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageInteractionInfo(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageMentionRead(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageSendSucceeded(ref data) => self.chat(data.message.chat_id).handle_update(update),
            NewMessage(ref data) => self.chat(data.message.chat_id).handle_update(update),
            BasicGroup(data) => {
                let mut basic_groups = self.imp().basic_groups.borrow_mut();
                match basic_groups.entry(data.basic_group.id) {
                    Entry::Occupied(entry) => entry.get().update(data.basic_group),
                    Entry::Vacant(entry) => {
                        entry.insert(model::BasicGroup::from(data.basic_group));
                    }
                }
            }
            File(update) => {
                self.handle_file_update(update.file);
            }
            ScopeNotificationSettings(update) => {
                use tdlib::enums::NotificationSettingsScope::*;

                let settings = model::BoxedScopeNotificationSettings(update.notification_settings);
                match update.scope {
                    PrivateChats => {
                        self.set_private_chats_notification_settings(settings);
                    }
                    GroupChats => {
                        self.set_group_chats_notification_settings(settings);
                    }
                    ChannelChats => {
                        self.set_channel_chats_notification_settings(settings);
                    }
                }
            }
            SecretChat(data) => {
                let mut secret_chats = self.imp().secret_chats.borrow_mut();
                match secret_chats.entry(data.secret_chat.id) {
                    Entry::Occupied(entry) => entry.get().update(data.secret_chat),
                    Entry::Vacant(entry) => {
                        entry.insert(model::SecretChat::new(
                            self.user(data.secret_chat.user_id),
                            data.secret_chat,
                        ));
                    }
                }
            }
            Supergroup(data) => {
                let supergroup_id = data.supergroup.id;
                let is_forum = data.supergroup.is_forum;
                {
                    let mut supergroups = self.imp().supergroups.borrow_mut();
                    match supergroups.entry(supergroup_id) {
                        Entry::Occupied(entry) => entry.get().update(data.supergroup),
                        Entry::Vacant(entry) => {
                            entry.insert(model::Supergroup::from(data.supergroup));
                        }
                    }
                }
                let chats: Vec<model::Chat> = self.imp().chats.borrow().values().cloned().collect();
                for chat in chats {
                    if chat
                        .chat_type()
                        .supergroup()
                        .is_some_and(|supergroup| supergroup.id() == supergroup_id)
                    {
                        chat.set_is_forum(is_forum);
                    }
                }
            }
            UnreadChatCount(data) => {
                use tdlib::enums::ChatList::*;

                match data.chat_list {
                    Main => {
                        let chat_list = self.main_chat_list();
                        chat_list.set_unread_chat_count(data.unread_count);
                        chat_list.set_unread_unmuted_chat_count(data.unread_unmuted_count);
                    }
                    Archive => {
                        let chat_list = self.archive_chat_list();
                        chat_list.set_unread_chat_count(data.unread_count);
                        chat_list.set_unread_unmuted_chat_count(data.unread_unmuted_count);
                    }
                    Folder(data_) => {
                        self.chat_folder_list().set_unread_chat_count(
                            data_.chat_folder_id,
                            data.unread_count,
                            data.unread_unmuted_count,
                        );
                    }
                }
            }
            UnreadMessageCount(data) => {
                use tdlib::enums::ChatList::*;

                match data.chat_list {
                    Main => {
                        self.main_chat_list()
                            .set_unread_message_count(data.unread_count);
                    }
                    Archive => {
                        self.archive_chat_list()
                            .set_unread_message_count(data.unread_count);
                    }
                    Folder(data_) => {
                        self.chat_folder_list()
                            .set_unread_message_count(data_.chat_folder_id, data.unread_count);
                    }
                }
            }
            User(data) => {
                self.upsert_user(data.user);
            }
            UserFullInfo(data) => {
                if let Some(user) = self.try_user(data.user_id) {
                    user.update_full_info(data.user_full_info);
                }
            }
            UserStatus(data) => {
                self.user(data.user_id).update_status(data.status);
            }
            _ => {}
        }
    }
}
