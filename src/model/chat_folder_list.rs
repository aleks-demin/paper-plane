use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use gio::subclass::prelude::*;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::model;
use crate::types::ChatFolderId;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ChatFolderList)]
    pub(crate) struct ChatFolderList {
        pub(super) list: RefCell<Vec<model::ChatList>>,
        pub(super) folders: RefCell<HashMap<ChatFolderId, model::ChatFolder>>,
        pub(super) pending_positions:
            RefCell<HashMap<ChatFolderId, Vec<(model::Chat, tdlib::types::ChatPosition)>>>,
        pub(super) pending_unread_chat_counts: RefCell<HashMap<ChatFolderId, (i32, i32)>>,
        pub(super) pending_unread_message_counts: RefCell<HashMap<ChatFolderId, i32>>,
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) main_chat_list: glib::WeakRef<model::ChatList>,
        #[property(get)]
        pub(super) main_chat_list_position: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatFolderList {
        const NAME: &'static str = "ChatFolderList";
        type Type = super::ChatFolderList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatFolderList {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                Self::derived_properties()
                    .iter()
                    .cloned()
                    .chain(Some(
                        glib::ParamSpecBoolean::builder("has-folders")
                            .read_only()
                            .build(),
                    ))
                    .collect::<Vec<_>>()
            })
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "has-folders" => self.obj().has_folders().to_value(),
                _ => self.derived_property(id, pspec),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj()
                .connect_items_changed(|obj, _, _, _| obj.notify("has-folders"));
        }
    }

    impl ListModelImpl for ChatFolderList {
        fn item_type(&self) -> glib::Type {
            model::ChatList::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32 + 1
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            let obj = self.obj();

            if obj.main_chat_list_position() == position as i32 {
                obj.main_chat_list().and_upcast()
            } else {
                self.list
                    .borrow()
                    .get(if (position as i32) < obj.main_chat_list_position() {
                        position
                    } else {
                        position - 1
                    } as usize)
                    .map(|item| item.upcast_ref())
                    .cloned()
            }
        }
    }

    impl ChatFolderList {
        pub(super) fn set_main_chat_list_position(&self, position: i32) {
            let obj = self.obj();
            if obj.main_chat_list_position() == position {
                return;
            }

            self.main_chat_list_position.set(position);
            obj.notify_main_chat_list_position();
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatFolderList(ObjectSubclass<imp::ChatFolderList>) @implements gio::ListModel;
}

impl From<&model::ClientStateSession> for ChatFolderList {
    fn from(session: &model::ClientStateSession) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("main-chat-list", session.main_chat_list())
            .build()
    }
}

impl ChatFolderList {
    pub(crate) fn has_folders(&self) -> bool {
        self.n_items() > 1
    }

    pub(crate) fn session_(&self) -> model::ClientStateSession {
        self.session().unwrap()
    }

    pub(crate) fn folder(&self, id: ChatFolderId) -> Option<model::ChatFolder> {
        self.imp().folders.borrow().get(&id).cloned()
    }

    pub(crate) fn folders(&self) -> Vec<model::ChatFolder> {
        let imp = self.imp();
        let folders = imp.folders.borrow();
        imp.list
            .borrow()
            .iter()
            .filter_map(|chat_list| {
                chat_list
                    .list_type()
                    .chat_folder_id()
                    .and_then(|id| folders.get(&id).cloned())
            })
            .collect()
    }

    pub(crate) fn get(&self, id: ChatFolderId) -> Option<model::ChatList> {
        self.imp()
            .list
            .borrow()
            .iter()
            .find(|chat_list| chat_list.list_type().chat_folder_id() == Some(id))
            .cloned()
    }

    pub(crate) fn update_chat_position(
        &self,
        id: ChatFolderId,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        if let Some(chat_list) = self.get(id) {
            chat_list.update_chat_position(chat, position);
        } else {
            self.imp()
                .pending_positions
                .borrow_mut()
                .entry(id)
                .or_default()
                .push((chat.clone(), position.clone()));
        }
    }

    pub(crate) fn set_unread_chat_count(
        &self,
        id: ChatFolderId,
        count: i32,
        unmuted_count: i32,
    ) {
        if let Some(chat_list) = self.get(id) {
            chat_list.set_unread_chat_count(count);
            chat_list.set_unread_unmuted_chat_count(unmuted_count);
        } else {
            self.imp()
                .pending_unread_chat_counts
                .borrow_mut()
                .insert(id, (count, unmuted_count));
        }
    }

    pub(crate) fn set_unread_message_count(&self, id: ChatFolderId, count: i32) {
        if let Some(chat_list) = self.get(id) {
            chat_list.set_unread_message_count(count);
        } else {
            self.imp()
                .pending_unread_message_counts
                .borrow_mut()
                .insert(id, count);
        }
    }

    fn internal_get_or_create(&self, id: ChatFolderId, position: u32) -> model::ChatList {
        let imp = self.imp();

        let mut list = imp.list.borrow_mut();

        match list
            .iter()
            .cloned()
            .enumerate()
            .find(|(_, chat_list)| chat_list.list_type().chat_folder_id() == Some(id))
        {
            Some((old_position, chat_list)) => {
                if position as usize != old_position {
                    list.remove(old_position);
                    drop(list);
                    self.delegate_items_changed(old_position as u32, 1, 0);

                    let mut order = imp.list.borrow_mut();
                    order.insert(position as usize, chat_list.clone());

                    drop(order);

                    self.delegate_items_changed(position, 0, 1);
                }

                chat_list
            }
            None => {
                let chat_list = model::ChatList::new(
                    &self.session_(),
                    tdlib::enums::ChatList::Folder(tdlib::types::ChatListFolder {
                        chat_folder_id: id,
                    }),
                );

                list.insert(position as usize, chat_list.to_owned());

                drop(list);

                self.delegate_items_changed(position, 0, 1);

                chat_list
            }
        }
    }

    fn delegate_items_changed(&self, position: u32, removed: u32, added: u32) {
        self.items_changed(
            if (position as i32) < self.main_chat_list_position() {
                position
            } else {
                position + 1
            },
            removed,
            added,
        );
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        if let tdlib::enums::Update::ChatFolders(update) = update {
            let imp = self.imp();

            let removed_positions: Vec<usize> = {
                let mut order = imp.list.borrow_mut();

                let removed_positions: Vec<usize> = order
                    .iter()
                    .map(|chat_list| chat_list.list_type().chat_folder_id().unwrap())
                    .enumerate()
                    .filter(|(_, old_id)| {
                        !update
                            .chat_folders
                            .iter()
                            .map(|info| info.id)
                            .any(|new_id| new_id == *old_id)
                    })
                    .map(|(position, _)| position)
                    .collect();

                // Remove from the highest position first, so that the
                // positions of the remaining removals are not shifted.
                for &position in removed_positions.iter().rev() {
                    order.remove(position);
                }

                removed_positions
            };

            let removed_ids: Vec<ChatFolderId> = imp
                .folders
                .borrow()
                .keys()
                .copied()
                .filter(|old_id| {
                    !update
                        .chat_folders
                        .iter()
                        .map(|info| info.id)
                        .any(|new_id| new_id == *old_id)
                })
                .collect();

            imp.folders
                .borrow_mut()
                .retain(|id, _| !removed_ids.contains(id));
            imp.pending_positions
                .borrow_mut()
                .retain(|id, _| !removed_ids.contains(id));
            imp.pending_unread_chat_counts
                .borrow_mut()
                .retain(|id, _| !removed_ids.contains(id));
            imp.pending_unread_message_counts
                .borrow_mut()
                .retain(|id, _| !removed_ids.contains(id));

            // Emit in descending order so that the positions stay valid
            // after each emission.
            removed_positions.into_iter().rev().for_each(|position| {
                self.delegate_items_changed(position as u32, 1, 0);
            });

            update
                .chat_folders
                .into_iter()
                .enumerate()
                .for_each(|(position, info)| {
                    let existing_folder = imp.folders.borrow().get(&info.id).cloned();
                    if let Some(folder) = existing_folder {
                        folder.update_info(&info);
                    } else {
                        let folder = model::ChatFolder::new(&self.session_(), &info);
                        imp.folders.borrow_mut().insert(info.id, folder);
                    }

                    let chat_list = self.internal_get_or_create(info.id, position as u32);
                    chat_list.set_title(info.name.text.text.as_str());
                    chat_list.set_icon(info.icon.name.as_str());

                    if let Some(positions) = imp.pending_positions.borrow_mut().remove(&info.id) {
                        for (chat, position) in positions {
                            chat_list.update_chat_position(&chat, &position);
                        }
                    }
                    if let Some((count, unmuted_count)) =
                        imp.pending_unread_chat_counts.borrow_mut().remove(&info.id)
                    {
                        chat_list.set_unread_chat_count(count);
                        chat_list.set_unread_unmuted_chat_count(unmuted_count);
                    }
                    if let Some(count) = imp
                        .pending_unread_message_counts
                        .borrow_mut()
                        .remove(&info.id)
                    {
                        chat_list.set_unread_message_count(count);
                    }
                });

            imp.set_main_chat_list_position(update.main_chat_list_position);
        }
    }

    fn visual_chat_lists(&self) -> Vec<model::ChatList> {
        let imp = self.imp();
        let mut result = imp.list.borrow().clone();
        let main_position = self.main_chat_list_position().max(0) as usize;
        result.insert(
            main_position.min(result.len()),
            self.main_chat_list().unwrap(),
        );
        result
    }

    pub(crate) fn can_move_folder(&self, id: ChatFolderId, delta: i32) -> bool {
        let visual = self.visual_chat_lists();
        let Some(position) = visual
            .iter()
            .position(|list| list.list_type().chat_folder_id() == Some(id))
        else {
            return false;
        };

        let target = position as i32 + delta;
        target >= 0 && target < visual.len() as i32
    }

    pub(crate) async fn move_folder(
        &self,
        id: ChatFolderId,
        delta: i32,
    ) -> Result<(), tdlib::types::Error> {
        let mut visual = self.visual_chat_lists();
        let Some(position) = visual
            .iter()
            .position(|list| list.list_type().chat_folder_id() == Some(id))
        else {
            return Ok(());
        };

        let target = position as i32 + delta;
        if target < 0 || target >= visual.len() as i32 {
            return Ok(());
        }

        visual.swap(position, target as usize);

        let mut folder_ids = Vec::new();
        let mut main_chat_list_position = 0;
        for (position, list) in visual.iter().enumerate() {
            match list.list_type().0 {
                tdlib::enums::ChatList::Main => {
                    main_chat_list_position = position as i32;
                }
                tdlib::enums::ChatList::Folder(data) => {
                    folder_ids.push(data.chat_folder_id);
                }
                _ => {}
            }
        }

        tdlib::functions::reorder_chat_folders(
            folder_ids,
            main_chat_list_position,
            self.session_().client_().id(),
        )
        .await
    }
}
