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

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/mod.ui")]
    pub(crate) struct Content {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) selected_topic: RefCell<Option<model::ForumTopic>>,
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
            && self.imp().selected_topic.borrow().is_none();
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
        self.imp().selected_topic.borrow().clone()
    }

    pub(crate) fn set_selected_topic(&self, topic: Option<&model::ForumTopic>) {
        let imp = self.imp();
        if imp.selected_topic.borrow().as_ref() == topic {
            return;
        }

        imp.selected_topic.replace(topic.cloned());
        if self.chat().is_some() {
            imp.chat_history.set_topic(topic);
        }
        self.route_chat_view();
        self.notify("selected-topic");
    }

    fn handle_view_mode_changed(&self) {
        if self.chat().is_none() {
            return;
        }

        let showing_topics = self.chat().is_some_and(|chat| chat.shows_topics());
        if !showing_topics && self.selected_topic().is_some() {
            self.set_selected_topic(None);
        }
        self.imp().chat_history.refresh_for_view_mode();
        self.route_chat_view();
    }

    fn route_chat_view(&self) {
        let imp = self.imp();
        imp.showing_user_page.set(false);
        let Some(chat) = self.chat() else {
            imp.stack.set_visible_child(&*imp.unselected_chat_view);
            return;
        };

        if imp.selected_topic.borrow().is_some() {
            imp.stack.set_visible_child(&*imp.chat_history);
        } else if chat.shows_topics() {
            imp.stack.set_visible_child(&*imp.unselected_chat_view);
        } else {
            imp.chat_history.set_topic(None);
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
        let keep_topic = match (chat, imp.selected_topic.borrow().as_ref()) {
            (Some(chat), Some(topic)) => chat.id() == topic.chat_().id(),
            _ => false,
        };
        if !keep_topic && imp.selected_topic.borrow().is_some() {
            imp.selected_topic.replace(None);
            imp.chat_history.set_topic(None);
            self.notify("selected-topic");
        }
        imp.chat.set(chat);
        imp.chat_signal_group.get().unwrap().set_target(chat);

        self.notify("chat");
        self.route_chat_view();
    }
}
