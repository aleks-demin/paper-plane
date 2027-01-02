mod chat_action_bar;
mod chat_history;
mod chat_history_row;
mod chat_info_window;
mod chat_search;
mod event_row;
pub(crate) mod forum_topics;
mod media_viewer;
mod media_viewer_page;
mod message_row;
mod save;
mod send_media_window;
mod user_page;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::chat_action_bar::ChatActionBar;
pub(crate) use self::chat_history::ChatHistory;
pub(crate) use self::chat_history_row::ChatHistoryRow;
pub(crate) use self::chat_info_window::ChatInfoWindow;
pub(crate) use self::chat_search::ChatSearchResults;
pub(crate) use self::event_row::EventRow;
pub(crate) use self::forum_topics::ForumTopicBar;
pub(crate) use self::forum_topics::ForumTopicDialog;
pub(crate) use self::media_viewer::MediaViewer;
pub(crate) use self::media_viewer::ViewerEntry;
pub(crate) use self::media_viewer::ViewerItem;
pub(crate) use self::message_row::AnimationTile;
pub(crate) use self::message_row::MediaAlbum;
pub(crate) use self::message_row::MediaPicture;
pub(crate) use self::message_row::MediaThumbnail;
pub(crate) use self::message_row::MediaTile;
pub(crate) use self::message_row::MessageAnimation;
pub(crate) use self::message_row::MessageBodyExt;
pub(crate) use self::message_row::MessageBubble;
pub(crate) use self::message_row::MessageCaption;
pub(crate) use self::message_row::MessageDocument;
pub(crate) use self::message_row::MessageDocumentStatusIndicator;
pub(crate) use self::message_row::MessageIndicators;
pub(crate) use self::message_row::MessageInlineKeyboard;
pub(crate) use self::message_row::MessageLocation;
pub(crate) use self::message_row::MessageMedia;
pub(crate) use self::message_row::MessageReactions;
pub(crate) use self::message_row::MessageReply;
pub(crate) use self::message_row::MessageSponsored;
pub(crate) use self::message_row::MessageSticker;
pub(crate) use self::message_row::MessageText;
pub(crate) use self::message_row::MessageVenue;
pub(crate) use self::message_row::MessageVideoNote;
pub(crate) use self::message_row::MessageVoiceNote;
pub(crate) use self::message_row::ReactionsChooser;
pub(crate) use self::message_row::Row as MessageRow;
pub(crate) use self::send_media_window::SendMediaItem;
pub(crate) use self::send_media_window::SendMediaKind;
pub(crate) use self::send_media_window::SendMediaWindow;
pub(crate) use self::user_page::UserPage;
use crate::model;
use crate::ui;
use crate::ui::SidebarAppearanceSettings as AppearanceSettings;
use crate::ui::SidebarDataStorageSettings as DataStorageSettings;
use crate::ui::SidebarGeneralSettings as GeneralSettings;
use crate::ui::SidebarProfileSettings as ProfileSettings;
use crate::utils;

#[derive(Clone, Debug, Default)]
enum HistorySelection {
    #[default]
    Main,
    Topic(model::ForumTopic),
    Thread(model::MessageThread),
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/mod.ui")]
    pub(crate) struct Content {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) selection: RefCell<HistorySelection>,
        pub(super) thread_open_generation: Cell<u64>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) unselected_chat_view: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(super) chat_history: TemplateChild<ChatHistory>,
        #[template_child]
        pub(super) settings_view: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(super) settings_title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) settings_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) profile_save_button: TemplateChild<gtk::Button>,
        pub(super) showing_profile: Cell<bool>,
        pub(super) showing_user_page: Cell<bool>,
        pub(super) user_page: OnceCell<ui::UserPage>,
        pub(super) profile_settings: OnceCell<ProfileSettings>,
        pub(super) general_settings: OnceCell<GeneralSettings>,
        pub(super) appearance_settings: OnceCell<AppearanceSettings>,
        pub(super) data_storage_settings: OnceCell<DataStorageSettings>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Content {
        const NAME: &'static str = "Content";
        type Type = super::Content;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Content {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<glib::Object>("selected-topic")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "chat" => {
                    let chat = value.get().unwrap();
                    obj.set_chat(chat);
                }
                "selected-topic" => {
                    let topic: Option<model::ForumTopic> = value.get().unwrap();
                    obj.set_selected_topic(topic.as_ref());
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.chat().to_value(),
                "selected-topic" => obj.selected_topic().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let content = self.obj().downgrade();
            self.profile_save_button.connect_clicked(move |_| {
                let Some(content) = content.upgrade() else {
                    return;
                };
                if let Some(profile) = content.imp().profile_settings.get() {
                    profile.save_form();
                }
            });

            let obj = self.obj();

            obj.imp().chat_history.connect_topic_deleted(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.set_selected_topic(None);
                }
            ));

            obj.imp().chat_history.connect_topic_selected(clone!(
                #[weak]
                obj,
                move |_, topic| {
                    obj.set_selected_topic(topic.as_ref());
                }
            ));

            obj.imp().chat_history.connect_thread_requested(clone!(
                #[weak]
                obj,
                move |_, chat_id, message_id| {
                    obj.open_thread(chat_id, message_id);
                }
            ));

            obj.imp().chat_history.connect_thread_closed(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.close_thread();
                }
            ));

            let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
            for property in ["view-as-topics", "is-forum"] {
                chat_signal_group.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            obj.handle_view_mode_changed();
                        }
                    ),
                );
            }
            self.chat_signal_group.set(chat_signal_group).unwrap();
        }
    }

    impl WidgetImpl for Content {}
    impl BinImpl for Content {}
}

glib::wrapper! {
    pub(crate) struct Content(ObjectSubclass<imp::Content>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Content {
    fn default() -> Self {
        Self::new()
    }
}

impl Content {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn handle_paste_action(&self) {
        let showing_topic_list = self.chat().is_some_and(|chat| chat.shows_topics())
            && matches!(&*self.imp().selection.borrow(), HistorySelection::Main);
        if showing_topic_list {
            return;
        }
        self.imp().chat_history.handle_paste_action();
    }

    pub(crate) fn begin_chat_search(&self) -> bool {
        let imp = self.imp();
        let chat_history: gtk::Widget = imp.chat_history.clone().upcast();
        if imp.stack.visible_child().as_ref() == Some(&chat_history) {
            imp.chat_history.begin_search();
            true
        } else {
            false
        }
    }

    pub(crate) fn search_older_result(&self) {
        let imp = self.imp();
        let chat_history: gtk::Widget = imp.chat_history.clone().upcast();
        if imp.stack.visible_child().as_ref() == Some(&chat_history) {
            imp.chat_history.search_older();
        }
    }

    pub(crate) fn search_newer_result(&self) {
        let imp = self.imp();
        let chat_history: gtk::Widget = imp.chat_history.clone().upcast();
        if imp.stack.visible_child().as_ref() == Some(&chat_history) {
            imp.chat_history.search_newer();
        }
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn jump_to_message_in_chat(&self, chat_id: i64, message_id: i64) {
        self.hide_settings_page();
        self.imp()
            .chat_history
            .jump_to_message_in_chat(chat_id, message_id);
    }

    pub(crate) fn reveal_message_in_chat(&self, chat_id: i64, message_id: i64) {
        self.hide_settings_page();
        self.imp()
            .chat_history
            .reveal_message_in_chat(chat_id, message_id);
    }

    pub(crate) fn set_chat_open(&self, open: bool) {
        self.imp().chat_history.set_chat_open(open);
    }

    pub(crate) fn show_user_page(&self, user: &model::User) {
        let imp = self.imp();
        imp.showing_profile.set(false);
        imp.profile_save_button.set_visible(false);

        let weak = self.downgrade();
        let user_page = imp.user_page.get_or_init(|| {
            let user_page = ui::UserPage::new();
            user_page.connect_back_requested(move |_| {
                if let Some(content) = weak.upgrade() {
                    content.hide_user_page();
                }
            });
            imp.stack.add_named(&user_page, Some("user"));
            user_page
        });

        imp.showing_user_page.set(true);
        user_page.set_user(Some(user));
        imp.stack.set_visible_child(user_page);
    }

    pub(crate) fn hide_user_page(&self) {
        if self.imp().showing_user_page.replace(false) {
            self.route_chat_view();
        }
    }

    pub(crate) fn show_profile_settings(&self, session: &model::ClientStateSession) {
        let imp = self.imp();
        imp.showing_user_page.set(false);
        let weak = self.downgrade();
        let settings = imp.profile_settings.get_or_init(|| {
            let settings = ProfileSettings::new(session);
            let weak = weak.clone();
            settings.connect_local("dirty-changed", true, move |values| {
                let dirty = values[1].get::<bool>().unwrap();
                if let Some(content) = weak.upgrade() {
                    if content.imp().showing_profile.get() {
                        content.imp().profile_save_button.set_visible(dirty);
                    }
                }
                None
            });
            imp.settings_stack.add_named(&settings, Some("profile"));
            settings
        });

        imp.settings_stack.set_visible_child(settings);
        imp.settings_title_label.set_label(&gettext("Profile"));
        imp.stack.set_visible_child(&*imp.settings_view);
        imp.showing_profile.set(true);
        imp.profile_save_button.set_visible(settings.is_dirty());
        settings.refresh();
    }

    fn hide_profile_save_button(&self) {
        let imp = self.imp();
        imp.showing_profile.set(false);
        imp.showing_user_page.set(false);
        imp.profile_save_button.set_visible(false);
    }

    pub(crate) fn show_general_settings(&self) {
        self.hide_profile_save_button();
        let imp = self.imp();
        let settings = imp.general_settings.get_or_init(|| {
            let settings = GeneralSettings::new();
            imp.settings_stack.add_named(&settings, Some("general"));
            settings
        });

        imp.settings_stack.set_visible_child(settings);
        imp.settings_title_label.set_label(&gettext("General"));
        imp.stack.set_visible_child(&*imp.settings_view);
    }

    pub(crate) fn show_appearance_settings(&self) {
        self.hide_profile_save_button();
        let imp = self.imp();
        let settings = imp.appearance_settings.get_or_init(|| {
            let settings = AppearanceSettings::new();
            imp.settings_stack.add_named(&settings, Some("appearance"));
            settings
        });

        imp.settings_stack.set_visible_child(settings);
        imp.settings_title_label.set_label(&gettext("Appearance"));
        imp.stack.set_visible_child(&*imp.settings_view);
    }

    pub(crate) fn show_data_storage_settings(&self, session: &model::ClientStateSession) {
        self.hide_profile_save_button();
        let imp = self.imp();
        let settings = imp.data_storage_settings.get_or_init(|| {
            let settings = DataStorageSettings::new(session);
            imp.settings_stack
                .add_named(&settings, Some("data-storage"));
            settings
        });

        imp.settings_stack.set_visible_child(settings);
        imp.settings_title_label
            .set_label(&gettext("Data and Storage"));
        imp.stack.set_visible_child(&*imp.settings_view);
        settings.refresh_cache_size();
    }

    pub(crate) fn hide_settings_page(&self) {
        self.hide_profile_save_button();
        self.route_chat_view();
    }

    pub(crate) fn selected_topic(&self) -> Option<model::ForumTopic> {
        match &*self.imp().selection.borrow() {
            HistorySelection::Topic(topic) => Some(topic.clone()),
            _ => None,
        }
    }

    fn selection(&self) -> HistorySelection {
        self.imp().selection.borrow().clone()
    }

    fn invalidate_pending_thread_open(&self) {
        self.imp()
            .thread_open_generation
            .set(self.imp().thread_open_generation.get().wrapping_add(1));
    }

    pub(crate) fn set_selected_topic(&self, topic: Option<&model::ForumTopic>) {
        let imp = self.imp();
        let current = self.selected_topic();
        if current.as_ref() == topic {
            return;
        }

        self.invalidate_pending_thread_open();
        match topic {
            Some(topic) => {
                imp.selection
                    .replace(HistorySelection::Topic(topic.clone()));
            }
            None => {
                imp.selection.replace(HistorySelection::Main);
            }
        }
        self.refresh_context();
        self.route_chat_view();
        self.notify("selected-topic");
    }

    fn open_thread(&self, chat_id: i64, message_id: i64) {
        if matches!(self.selection(), HistorySelection::Thread(_)) {
            return;
        }
        let Some(selected_chat) = self.chat() else {
            return;
        };
        let session = selected_chat.session_();
        let Some(root_chat) = session.try_chat(chat_id) else {
            log::warn!("Cannot open thread in unknown chat {chat_id}");
            return;
        };
        let thread = model::MessageThread::new(&root_chat, message_id);
        let generation = self.imp().thread_open_generation.get().wrapping_add(1);
        self.imp().thread_open_generation.set(generation);
        let obj = self.clone();

        utils::spawn(async move {
            match thread.resolve().await {
                Ok(()) => {
                    let imp = obj.imp();
                    if imp.thread_open_generation.get() != generation
                        || obj
                            .chat()
                            .as_ref()
                            .is_none_or(|chat| chat.id() != root_chat.id())
                    {
                        return;
                    }
                    imp.selection.replace(HistorySelection::Thread(thread));
                    obj.notify("selected-topic");
                    obj.refresh_context();
                    obj.route_chat_view();
                }
                Err(err) => {
                    if obj.imp().thread_open_generation.get() != generation {
                        return;
                    }
                    log::warn!("Failed to open message thread: {err:?}");
                    utils::show_toast(&obj, gettext("Couldn't open comments"));
                }
            }
        });
    }

    pub(crate) fn close_thread(&self) {
        self.invalidate_pending_thread_open();
        if matches!(self.selection(), HistorySelection::Thread(_)) {
            self.imp().selection.replace(HistorySelection::Main);
            self.refresh_context();
            self.route_chat_view();
        }
    }

    fn refresh_context(&self) {
        let imp = self.imp();
        let context = match self.selection() {
            HistorySelection::Thread(thread) => {
                let context = model::ChatHistoryContext::for_thread(&thread);
                if context.is_none() {
                    log::warn!(
                        "Cannot create history context for unresolved thread {}",
                        thread.root_message_id()
                    );
                }
                context
            }
            HistorySelection::Topic(topic) => self
                .chat()
                .map(|chat| model::ChatHistoryContext::for_topic(&chat, &topic)),
            HistorySelection::Main => self
                .chat()
                .map(|chat| model::ChatHistoryContext::for_chat(&chat)),
        };

        imp.chat_history.set_context(context.as_ref());
    }

    fn handle_view_mode_changed(&self) {
        if self.chat().is_none() {
            return;
        }

        let showing_topics = self.chat().is_some_and(|chat| chat.shows_topics());
        if !showing_topics && self.selected_topic().is_some() {
            self.set_selected_topic(None);
        } else {
            self.refresh_context();
        }
        self.route_chat_view();
    }

    fn route_chat_view(&self) {
        let imp = self.imp();
        imp.showing_user_page.set(false);
        let Some(chat) = self.chat() else {
            imp.stack.set_visible_child(&*imp.unselected_chat_view);
            return;
        };

        if !matches!(&*imp.selection.borrow(), HistorySelection::Main) {
            imp.stack.set_visible_child(&*imp.chat_history);
        } else if chat.shows_topics() {
            imp.stack.set_visible_child(&*imp.unselected_chat_view);
        } else {
            imp.stack.set_visible_child(&*imp.chat_history);
        }
    }

    fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            if self.imp().showing_user_page.get() {
                self.hide_user_page();
            }
            return;
        }

        let imp = self.imp();
        self.invalidate_pending_thread_open();
        let selection = self.selection();
        let keep_selection = match (&selection, chat) {
            (HistorySelection::Main, _) => true,
            (HistorySelection::Topic(topic), Some(chat)) => chat.id() == topic.chat_().id(),
            (HistorySelection::Thread(thread), Some(chat)) => thread
                .root_chat()
                .is_some_and(|root_chat| chat.id() == root_chat.id()),
            _ => false,
        };
        if !keep_selection {
            imp.selection.replace(HistorySelection::Main);
            if matches!(selection, HistorySelection::Topic(_)) {
                self.notify("selected-topic");
            }
        }
        imp.chat.set(chat);
        imp.chat_signal_group.get().unwrap().set_target(chat);

        self.refresh_context();
        self.notify("chat");
        self.route_chat_view();
    }
}
