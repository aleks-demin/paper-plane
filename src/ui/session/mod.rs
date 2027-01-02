mod chat_folder;
mod contacts_window;
mod content;
mod playback_manager;
mod sidebar;
mod telegram_link;

use std::cell::OnceCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::CompositeTemplate;

pub(crate) use self::chat_folder::folder_icon_name;
pub(crate) use self::chat_folder::ChatFolderChatPicker;
pub(crate) use self::chat_folder::ChatFolderDialog;
pub(crate) use self::chat_folder::ChatFolderIconPicker;
pub(crate) use self::chat_folder::ChatFolderMembershipDialog;
pub(crate) use self::contacts_window::ContactsWindow;
pub(crate) use self::contacts_window::Row as ContactRow;
pub(crate) use self::content::AnimationTile;
pub(crate) use self::content::ChatActionBar;
pub(crate) use self::content::ChatHistory;
pub(crate) use self::content::ChatHistoryRow;
pub(crate) use self::content::ChatInfoWindow;
pub(crate) use self::content::ChatSearchResults;
pub(crate) use self::content::Content;
pub(crate) use self::content::EventRow;
pub(crate) use self::content::ForumTopicBar;
pub(crate) use self::content::ForumTopicDialog;
pub(crate) use self::content::MediaAlbum;
pub(crate) use self::content::MediaPicture;
pub(crate) use self::content::MediaThumbnail;
pub(crate) use self::content::MediaTile;
pub(crate) use self::content::MediaViewer;
pub(crate) use self::content::MessageAnimation;
pub(crate) use self::content::MessageBodyExt;
pub(crate) use self::content::MessageBubble;
pub(crate) use self::content::MessageCaption;
pub(crate) use self::content::MessageDocument;
pub(crate) use self::content::MessageDocumentStatusIndicator;
pub(crate) use self::content::MessageIndicators;
pub(crate) use self::content::MessageInlineKeyboard;
pub(crate) use self::content::MessageLocation;
pub(crate) use self::content::MessageMedia;
pub(crate) use self::content::MessageReactions;
pub(crate) use self::content::MessageReply;
pub(crate) use self::content::MessageRow;
pub(crate) use self::content::MessageSponsored;
pub(crate) use self::content::MessageSticker;
pub(crate) use self::content::MessageText;
pub(crate) use self::content::MessageVenue;
pub(crate) use self::content::MessageVideoNote;
pub(crate) use self::content::MessageVoiceNote;
pub(crate) use self::content::ReactionsChooser;
pub(crate) use self::content::SendMediaItem;
pub(crate) use self::content::SendMediaKind;
pub(crate) use self::content::SendMediaWindow;
pub(crate) use self::content::UserPage;
pub(crate) use self::content::ViewerEntry;
pub(crate) use self::content::ViewerItem;
use self::playback_manager::PlaybackManager;
pub(crate) use self::sidebar::AppearanceSettings as SidebarAppearanceSettings;
pub(crate) use self::sidebar::Avatar as SidebarAvatar;
pub(crate) use self::sidebar::ChatFolderBar as SidebarChatFolderBar;
pub(crate) use self::sidebar::ChatList as SidebarChatList;
pub(crate) use self::sidebar::Contacts as SidebarContacts;
pub(crate) use self::sidebar::DataStorageSettings as SidebarDataStorageSettings;
pub(crate) use self::sidebar::ForumTopics;
pub(crate) use self::sidebar::GeneralSettings as SidebarGeneralSettings;
pub(crate) use self::sidebar::MiniThumbnail as SidebarMiniThumbnail;
pub(crate) use self::sidebar::ProfileSettings as SidebarProfileSettings;
pub(crate) use self::sidebar::Row as SidebarRow;
pub(crate) use self::sidebar::Search as SidebarSearch;
pub(crate) use self::sidebar::SearchItemRow as SidebarSearchItemRow;
pub(crate) use self::sidebar::SearchRow as SidebarSearchRow;
pub(crate) use self::sidebar::SearchSection as SidebarSearchSection;
pub(crate) use self::sidebar::SearchSectionRow as SidebarSearchSectionRow;
pub(crate) use self::sidebar::SearchSectionType as SidebarSearchSectionType;
pub(crate) use self::sidebar::Selection as SidebarSelection;
pub(crate) use self::sidebar::Settings as SidebarSettings;
pub(crate) use self::sidebar::Sidebar;
pub(crate) use self::sidebar::TabBar as SidebarTabBar;
use crate::model;
use crate::types::ChatId;
use crate::types::UserId;
use crate::ui;
use crate::utils;

mod imp {

    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/mod.ui")]
    pub(crate) struct Session {
        pub(super) model: glib::WeakRef<model::ClientStateSession>,
        #[template_child]
        pub(super) split_view: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub(super) sidebar: TemplateChild<ui::Sidebar>,
        #[template_child]
        pub(super) content: TemplateChild<ui::Content>,
        #[template_child]
        pub(super) media_viewer: TemplateChild<ui::MediaViewer>,
        /// The shared playback engine, owning the single media stream
        /// used for playback across the session.
        pub(super) playback_manager: OnceCell<PlaybackManager>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Session {
        const NAME: &'static str = "Session";
        type Type = super::Session;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action("session.show-contacts", None, move |widget, _, _| {
                let parent = widget.root().and_then(|r| r.downcast().ok());
                let contacts = ui::ContactsWindow::new(parent.as_ref(), widget.clone());

                contacts.connect_contact_activated(clone!(
                    #[weak]
                    widget,
                    move |_, user_id| {
                        widget.select_chat(user_id);
                    }
                ));

                contacts.present();
            });

            klass.add_binding_action(
                gdk::Key::F,
                gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
                "session.begin-chats-search",
            );
            klass.install_action("session.begin-chats-search", None, |widget, _, _| {
                widget.begin_chats_search();
            });

            klass.add_binding_action(
                gdk::Key::f,
                gdk::ModifierType::CONTROL_MASK,
                "session.begin-chat-search",
            );
            klass.install_action("session.begin-chat-search", None, |widget, _, _| {
                widget.begin_chat_search();
            });

            klass.add_binding_action(
                gdk::Key::g,
                gdk::ModifierType::CONTROL_MASK,
                "session.search-older-result",
            );
            klass.install_action("session.search-older-result", None, |widget, _, _| {
                widget.search_older_result();
            });

            klass.add_binding_action(
                gdk::Key::g,
                gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
                "session.search-newer-result",
            );
            klass.install_action("session.search-newer-result", None, |widget, _, _| {
                widget.search_newer_result();
            });

            klass.add_binding_action(
                gdk::Key::v,
                gdk::ModifierType::CONTROL_MASK,
                "session.paste",
            );
            klass.install_action("session.paste", None, move |widget, _, _| {
                widget.handle_paste_action();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Session {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::ClientStateSession>("model")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            self.sidebar.connect_contact_activated(clone!(
                #[weak]
                obj,
                move |_, user_id| {
                    obj.imp().split_view.set_show_content(true);
                    obj.select_chat(user_id);
                }
            ));

            self.sidebar.connect_chat_activated(clone!(
                #[weak]
                obj,
                move |_, chat| {
                    obj.imp().content.hide_user_page();
                    // Forum chats with topics are shown as a topic list in the
                    // sidebar, so don't replace it with the content view.
                    if !(chat.is_forum() && chat.shows_topics()) {
                        obj.imp().split_view.set_show_content(true);
                    }
                }
            ));

            self.split_view.connect_notify_local(
                Some("show-content"),
                clone!(
                    #[weak]
                    obj,
                    move |split_view, _| {
                        if !split_view.shows_content() {
                            obj.imp().content.close_thread();
                        }
                    }
                ),
            );

            self.sidebar.connect_settings_page_requested(clone!(
                #[weak]
                obj,
                move |_, page| match page {
                    "profile-settings" => {
                        if let Some(session) = obj.model() {
                            obj.imp().content.show_profile_settings(&session);
                            obj.imp().split_view.set_show_content(true);
                        }
                    }
                    "general-settings" => {
                        obj.imp().content.show_general_settings();
                        obj.imp().split_view.set_show_content(true);
                    }
                    "appearance-settings" => {
                        obj.imp().content.show_appearance_settings();
                        obj.imp().split_view.set_show_content(true);
                    }
                    "data-storage-settings" => {
                        if let Some(session) = obj.model() {
                            obj.imp().content.show_data_storage_settings(&session);
                            obj.imp().split_view.set_show_content(true);
                        }
                    }
                    _ => {}
                }
            ));

            self.sidebar.connect_settings_page_dismissed(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.imp().content.hide_settings_page();
                    obj.imp().sidebar.clear_selected_settings_option();
                    obj.imp().split_view.set_show_content(false);
                }
            ));

            self.split_view.connect_show_content_notify(clone!(
                #[weak]
                obj,
                move |split_view| {
                    if !split_view.shows_content() {
                        obj.imp().content.hide_settings_page();
                        obj.imp().sidebar.clear_selected_settings_option();
                    }
                }
            ));
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "model" => self.model.set(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "model" => self.obj().model().to_value(),
                _ => unimplemented!(),
            }
        }
    }

    impl WidgetImpl for Session {}
    impl BinImpl for Session {}
}

glib::wrapper! {
    pub(crate) struct Session(ObjectSubclass<imp::Session>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl From<&model::ClientStateSession> for Session {
    fn from(model: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("model", model).build()
    }
}

impl Session {
    pub(crate) fn model(&self) -> Option<model::ClientStateSession> {
        self.imp().model.upgrade()
    }

    /// The shared playback engine of the session.
    pub(crate) fn playback_manager(&self) -> &PlaybackManager {
        self.imp()
            .playback_manager
            .get_or_init(PlaybackManager::new)
    }

    pub(crate) fn select_chat(&self, id: ChatId) {
        self.imp().content.hide_user_page();
        match self.model().unwrap().try_chat(id) {
            Some(chat) => self.imp().sidebar.set_selected_chat(Some(&chat)),
            None => utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    match tdlib::functions::create_private_chat(
                        id,
                        true,
                        obj.model().unwrap().client_().id(),
                    )
                    .await
                    {
                        Ok(tdlib::enums::Chat::Chat(data)) => obj
                            .imp()
                            .sidebar
                            .set_selected_chat(obj.model().unwrap().try_chat(data.id).as_ref()),
                        Err(e) => log::warn!("Failed to create private chat: {:?}", e),
                    }
                }
            )),
        }
    }

    /// Shows the profile page of the given user in the content pane.
    pub(crate) fn show_user_page(&self, user: &model::User) {
        let imp = self.imp();
        imp.split_view.set_show_content(true);
        imp.content.show_user_page(user);
    }

    /// Shows the profile page of the user with the given id, fetching the
    /// user first if necessary.
    pub(crate) fn show_user_by_id(&self, user_id: UserId) {
        let Some(session) = self.model() else {
            return;
        };
        if let Some(user) = session.try_user(user_id) {
            self.show_user_page(&user);
            return;
        }

        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::get_user(user_id, client_id).await {
                    Ok(tdlib::enums::User::User(td_user)) => {
                        let Some(session) = obj.model() else {
                            return;
                        };
                        let user = session.upsert_user(td_user);
                        obj.show_user_page(&user);
                    }
                    Err(e) => {
                        log::debug!("Failed to get user {user_id}: {e:?}");
                        utils::show_toast(&obj, gettext("Couldn't open this user"));
                    }
                }
            }
        ));
    }

    /// Resolves a username and shows the corresponding user profile, or opens
    /// the public chat if the username belongs to a group or channel.
    pub(crate) fn show_user_by_username(&self, username: &str) {
        let Some(session) = self.model() else {
            return;
        };
        let username = username.trim_start_matches('@').to_string();
        if username.is_empty() {
            return;
        }

        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let username_for_log = username.clone();
                match tdlib::functions::search_public_chat(username, client_id).await {
                    Ok(tdlib::enums::Chat::Chat(chat)) => match chat.r#type {
                        tdlib::enums::ChatType::Private(data) => {
                            obj.show_user_by_id(data.user_id);
                        }
                        _ => {
                            let Some(session) = obj.model() else {
                                return;
                            };
                            if session.try_chat(chat.id).is_none() {
                                if let Err(e) = tdlib::functions::get_chat(chat.id, client_id).await
                                {
                                    log::debug!(
                                        "Failed to download chat {} for username {}: {e:?}",
                                        chat.id,
                                        username_for_log
                                    );
                                    utils::show_toast(&obj, gettext("Couldn't open this chat"));
                                    return;
                                }

                                for _ in 0..20 {
                                    if session.try_chat(chat.id).is_some() {
                                        break;
                                    }
                                    glib::timeout_future(std::time::Duration::from_millis(50))
                                        .await;
                                }
                            }

                            if session.try_chat(chat.id).is_some() {
                                obj.select_chat(chat.id);
                            } else {
                                utils::show_toast(&obj, gettext("Couldn't open this chat"));
                            }
                        }
                    },
                    Err(e) => {
                        log::debug!("Failed to resolve username {username_for_log}: {e:?}");
                        utils::show_toast(&obj, gettext("Couldn't open this user"));
                    }
                }
            }
        ));
    }

    /// Unselects the currently selected chat, if there is one.
    pub(crate) fn unselect_chat(&self) {
        self.imp()
            .sidebar
            .set_selected_chat(Option::<model::Chat>::None);
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().content.handle_paste_action();
    }

    /// Shows the given media in the media viewer of the session.
    ///
    /// The viewer is revealed with a transition that starts at
    /// `source_widget`.
    pub(crate) fn show_media_viewer(
        &self,
        source_widget: &impl IsA<gtk::Widget>,
        chat: &model::Chat,
        entries: Vec<ViewerEntry>,
        index: usize,
    ) {
        self.imp()
            .media_viewer
            .open(source_widget, chat, entries, index);
    }

    pub(crate) fn set_chat_open(&self, open: bool) {
        self.imp().content.set_chat_open(open);
    }

    pub(crate) fn jump_to_message_in_chat(&self, chat_id: i64, message_id: i64) {
        self.imp()
            .content
            .jump_to_message_in_chat(chat_id, message_id);
    }

    pub(crate) fn reveal_message_in_chat(&self, chat_id: i64, message_id: i64) {
        self.imp()
            .content
            .reveal_message_in_chat(chat_id, message_id);
    }

    pub(crate) fn begin_chats_search(&self) {
        let imp = self.imp();
        imp.split_view.set_show_content(false);
        imp.sidebar.begin_chats_search();
    }

    fn begin_chat_search(&self) {
        let imp = self.imp();
        if imp.split_view.shows_content() {
            imp.content.begin_chat_search();
        }
    }

    fn search_older_result(&self) {
        let imp = self.imp();
        if imp.split_view.shows_content() {
            imp.content.search_older_result();
        }
    }

    fn search_newer_result(&self) {
        let imp = self.imp();
        if imp.split_view.shows_content() {
            imp.content.search_newer_result();
        }
    }
}
