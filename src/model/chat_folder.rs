use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::ChatFolderId;
use crate::types::ChatId;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ChatFolder)]
    pub(crate) struct ChatFolder {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<ChatFolderId>,
        #[property(get)]
        pub(super) title: RefCell<String>,
        #[property(get)]
        pub(super) icon: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatFolder {
        const NAME: &'static str = "ChatFolder";
        type Type = super::ChatFolder;
    }

    impl ObjectImpl for ChatFolder {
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
    pub(crate) struct ChatFolder(ObjectSubclass<imp::ChatFolder>);
}

impl ChatFolder {
    pub(crate) fn new(
        session: &model::ClientStateSession,
        info: &tdlib::types::ChatFolderInfo,
    ) -> Self {
        let obj: Self = glib::Object::builder()
            .property("session", session)
            .property("id", info.id)
            .build();
        obj.update_info(info);
        obj
    }

    pub(crate) fn update_info(&self, info: &tdlib::types::ChatFolderInfo) {
        self.set_title(info.name.text.text.clone());
        self.set_icon(info.icon.name.clone());
    }

    fn set_title(&self, title: String) {
        if *self.imp().title.borrow() == title {
            return;
        }
        self.imp().title.replace(title);
        self.notify_title();
    }

    fn set_icon(&self, icon: String) {
        if *self.imp().icon.borrow() == icon {
            return;
        }
        self.imp().icon.replace(icon);
        self.notify_icon();
    }

    pub(crate) fn session_(&self) -> model::ClientStateSession {
        self.session().unwrap()
    }

    pub(crate) fn client_id(&self) -> i32 {
        self.session_().client_().id()
    }

    pub(crate) async fn fetch_rules(
        &self,
    ) -> Result<tdlib::types::ChatFolder, tdlib::types::Error> {
        match tdlib::functions::get_chat_folder(self.id(), self.client_id()).await? {
            tdlib::enums::ChatFolder::ChatFolder(data) => Ok(data),
        }
    }

    pub(crate) async fn save_rules(
        &self,
        rules: tdlib::types::ChatFolder,
    ) -> Result<(), tdlib::types::Error> {
        let tdlib::enums::ChatFolderInfo::ChatFolderInfo(info) =
            tdlib::functions::edit_chat_folder(self.id(), rules, self.client_id()).await?;
        self.update_info(&info);
        Ok(())
    }

    pub(crate) async fn create(
        session: &model::ClientStateSession,
        rules: tdlib::types::ChatFolder,
    ) -> Result<(), tdlib::types::Error> {
        let _ = tdlib::functions::create_chat_folder(rules, session.client_().id()).await?;
        Ok(())
    }

    pub(crate) async fn fetch_chats_to_leave(&self) -> Result<Vec<ChatId>, tdlib::types::Error> {
        match tdlib::functions::get_chat_folder_chats_to_leave(self.id(), self.client_id()).await? {
            tdlib::enums::Chats::Chats(data) => Ok(data.chat_ids),
        }
    }

    pub(crate) async fn delete(
        &self,
        leave_chat_ids: Vec<ChatId>,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::delete_chat_folder(self.id(), leave_chat_ids, self.client_id()).await
    }

    pub(crate) async fn can_add_chat(&self, chat_id: ChatId) -> Result<bool, tdlib::types::Error> {
        let tdlib::enums::ChatLists::ChatLists(data) =
            tdlib::functions::get_chat_lists_to_add_chat(chat_id, self.client_id()).await?;
        Ok(data.chat_lists.iter().any(|chat_list| {
            matches!(
                chat_list,
                tdlib::enums::ChatList::Folder(data) if data.chat_folder_id == self.id()
            )
        }))
    }

    pub(crate) async fn add_chat(&self, chat_id: ChatId) -> Result<(), tdlib::types::Error> {
        tdlib::functions::add_chat_to_list(
            chat_id,
            tdlib::enums::ChatList::Folder(tdlib::types::ChatListFolder {
                chat_folder_id: self.id(),
            }),
            self.client_id(),
        )
        .await
    }

    pub(crate) async fn remove_chat(&self, chat_id: ChatId) -> Result<(), tdlib::types::Error> {
        let mut rules = self.fetch_rules().await?;
        rules.pinned_chat_ids.retain(|id| *id != chat_id);
        rules.included_chat_ids.retain(|id| *id != chat_id);
        if !rules.excluded_chat_ids.contains(&chat_id) {
            rules.excluded_chat_ids.push(chat_id);
        }
        self.save_rules(rules).await
    }

    pub(crate) fn plain_name(title: &str) -> tdlib::types::ChatFolderName {
        tdlib::types::ChatFolderName {
            text: tdlib::types::FormattedText {
                text: title.to_string(),
                entities: Vec::new(),
            },
            animate_custom_emoji: false,
        }
    }
}
