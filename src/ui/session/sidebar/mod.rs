mod appearance_settings;
mod avatar;
mod chat_folder;
mod chat_list;
mod contacts;
mod data_storage_settings;
mod forum_topics;
mod general_settings;
mod mini_thumbnail;
mod profile_settings;
mod row;
mod search;
mod selection;
mod settings;
mod tab_bar;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::closure;
use glib::subclass::Signal;
use glib::Properties;
use gtk::glib;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::appearance_settings::AppearanceSettings;
pub(crate) use self::avatar::Avatar;
pub(crate) use self::chat_folder::Bar as ChatFolderBar;
pub(crate) use self::chat_list::ChatList;
pub(crate) use self::contacts::Contacts;
pub(crate) use self::data_storage_settings::DataStorageSettings;
pub(crate) use self::forum_topics::ForumTopics;
pub(crate) use self::general_settings::GeneralSettings;
pub(crate) use self::mini_thumbnail::MiniThumbnail;
pub(crate) use self::profile_settings::ProfileSettings;
pub(crate) use self::row::Row;
pub(crate) use self::search::ItemRow as SearchItemRow;
pub(crate) use self::search::Row as SearchRow;
pub(crate) use self::search::Search;
pub(crate) use self::search::Section as SearchSection;
pub(crate) use self::search::SectionRow as SearchSectionRow;
pub(crate) use self::search::SectionType as SearchSectionType;
pub(crate) use self::selection::Selection;
pub(crate) use self::settings::Settings;
pub(crate) use self::settings::SettingsOption;
pub(crate) use self::tab_bar::TabBar;
use crate::i18n::gettext_f;
use crate::model;
use crate::types::ChatFolderId;
use crate::ui;
use crate::utils;

#[derive(Debug)]
struct ChatStackPage {
    widget: gtk::ScrolledWindow,
    chat_list: model::ChatList,
    handlers: Vec<glib::SignalHandlerId>,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::Sidebar)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/mod.ui")]
    pub(crate) struct Sidebar {
        #[property(get, set)]
        pub(super) compact: Cell<bool>,
        #[property(get, set, nullable)]
        pub(super) selected_chat: glib::WeakRef<model::Chat>,
        #[property(get, set, nullable)]
        pub(super) selected_topic: glib::WeakRef<model::ForumTopic>,
        #[property(get, set = Self::set_session, explicit_notify)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) row_menu: OnceCell<gtk::PopoverMenu>,
        pub(super) topic_row_menu: OnceCell<gtk::PopoverMenu>,
        pub(super) selected_chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) chat_stack_pages: RefCell<HashMap<String, ChatStackPage>>,
        pub(super) chat_folder_list_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) archive_list_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) chat_stack_sync_pending: Cell<bool>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub(super) main_stack: TemplateChild<adw::ViewStack>,
        #[template_child]
        pub(super) tab_bar: TemplateChild<TabBar>,
        #[template_child]
        pub(super) contacts: TemplateChild<Contacts>,
        #[template_child]
        pub(super) main_view: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(super) forum_topics: TemplateChild<ForumTopics>,
        #[template_child]
        pub(super) search: TemplateChild<Search>,
        #[template_child]
        pub(super) settings: TemplateChild<Settings>,
        #[template_child]
        pub(super) title_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) archive_unread_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) folder_bar: TemplateChild<ui::SidebarChatFolderBar>,
        #[template_child]
        pub(super) chat_stack: TemplateChild<adw::ViewStack>,
        #[template_child]
        pub(super) archive_chat_list: TemplateChild<ChatList>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sidebar {
        const NAME: &'static str = "PaplSidebar";
        type Type = super::Sidebar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action("sidebar.start-search", None, move |widget, _, _| {
                widget.begin_chats_search();
            });

            klass.install_action("sidebar.show-archived-chats", None, move |widget, _, _| {
                widget.show_archived_chats();
            });

            klass.install_action(
                "sidebar.show-profile-settings",
                None,
                move |widget, _, _| {
                    widget.show_profile_settings();
                },
            );

            klass.install_action(
                "sidebar.show-general-settings",
                None,
                move |widget, _, _| {
                    widget.show_general_settings();
                },
            );

            klass.install_action(
                "sidebar.show-appearance-settings",
                None,
                move |widget, _, _| {
                    widget.show_appearance_settings();
                },
            );

            klass.install_action(
                "sidebar.show-data-storage-settings",
                None,
                move |widget, _, _| {
                    widget.show_data_storage_settings();
                },
            );

            klass.install_action("sidebar.new-chat-folder", None, move |widget, _, _| {
                widget.new_chat_folder();
            });

            klass.install_action("sidebar.edit-chat-folder", None, move |widget, _, _| {
                widget.edit_chat_folder();
            });

            klass.install_action(
                "sidebar.move-chat-folder-left",
                None,
                move |widget, _, _| {
                    widget.move_chat_folder(-1);
                },
            );

            klass.install_action(
                "sidebar.move-chat-folder-right",
                None,
                move |widget, _, _| {
                    widget.move_chat_folder(1);
                },
            );

            klass.install_action("sidebar.delete-chat-folder", None, move |widget, _, _| {
                widget.delete_chat_folder();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[gtk::template_callbacks]
    impl Sidebar {
        fn set_session(&self, session: Option<&model::ClientStateSession>) {
            let obj = &*self.obj();
            if obj.session().as_ref() == session {
                return;
            }

            if let Some(old_session) = obj.session() {
                if let Some(handler) = self.archive_list_handler.borrow_mut().take() {
                    old_session.archive_chat_list().disconnect(handler);
                }

                let old_folder_list = old_session.chat_folder_list();
                for handler in self.chat_folder_list_handlers.borrow_mut().drain(..) {
                    old_folder_list.disconnect(handler);
                }
            }

            if let Some(session) = session {
                let archive_chat_list = session.archive_chat_list();
                let handler = archive_chat_list.connect_items_changed(clone!(
                    #[weak]
                    obj,
                    move |chat_list, _, _, _| {
                        if chat_list.n_items() == 0 {
                            obj.imp().navigation_view.pop_to_tag("home");
                        }
                    }
                ));
                self.archive_list_handler.replace(Some(handler));

                let folder_list = session.chat_folder_list();
                let items_handler = folder_list.connect_items_changed(clone!(
                    #[weak]
                    obj,
                    move |_, _, _, _| {
                        obj.schedule_chat_stack_sync();
                    }
                ));
                let position_handler = folder_list.connect_notify_local(
                    Some("main-chat-list-position"),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            obj.schedule_chat_stack_sync();
                        }
                    ),
                );
                self.chat_folder_list_handlers
                    .replace(vec![items_handler, position_handler]);
            }

            self.session.set(session);
            obj.notify_session();
            obj.schedule_chat_stack_sync();
        }

        #[template_callback]
        fn close_search(&self) {
            self.navigation_view.pop_to_tag("home");
            self.obj().update_forum_topics_page();
        }
    }

    impl ObjectImpl for Sidebar {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("contact-activated")
                        .param_types([i64::static_type()])
                        .build(),
                    Signal::builder("chat-activated")
                        .param_types([model::Chat::static_type()])
                        .build(),
                    Signal::builder("settings-page-requested")
                        .param_types([glib::GString::static_type()])
                        .build(),
                    Signal::builder("settings-page-dismissed").build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            self.main_stack.set_visible_child_name("chats");
            self.tab_bar.bind_stack(&self.main_stack);
            self.folder_bar.bind_stack(&self.chat_stack);

            let selected_chat_signal_group = glib::SignalGroup::new::<model::Chat>();
            for property in ["is-forum", "view-as-topics"] {
                selected_chat_signal_group.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            obj.update_forum_topics_page();
                        }
                    ),
                );
            }
            self.selected_chat_signal_group
                .set(selected_chat_signal_group)
                .unwrap();

            obj.connect_notify_local(
                Some("selected-chat"),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| {
                        obj.update_forum_topics_page();
                    }
                ),
            );

            self.forum_topics.connect_topic_activated(clone!(
                #[weak]
                obj,
                move |_, _| {
                    obj.activate_action("navigation.push", Some(&"content".to_variant()))
                        .unwrap();
                }
            ));

            self.archive_chat_list.connect_chat_activated(clone!(
                #[weak]
                obj,
                move |_, chat| {
                    obj.handle_chat_activated(&chat);
                }
            ));

            self.main_stack.connect_notify_local(
                Some("visible-child-name"),
                clone!(
                    #[weak]
                    obj,
                    move |stack, _| {
                        if stack.visible_child_name().as_deref() == Some("settings") {
                            if !obj.compact() {
                                obj.show_general_settings();
                            }
                        } else {
                            obj.emit_by_name::<()>("settings-page-dismissed", &[]);
                        }
                    }
                ),
            );

            let sidebar = self.obj().downgrade();
            self.obj().connect_compact_notify(move |_| {
                let Some(sidebar) = sidebar.upgrade() else {
                    return;
                };

                if !sidebar.compact()
                    && sidebar.imp().main_stack.visible_child_name().as_deref() == Some("settings")
                    && sidebar.imp().settings.selected_option().is_none()
                {
                    sidebar.show_general_settings();
                }
            });

            self.contacts.connect_contact_activated(clone!(
                #[weak]
                obj,
                move |_, user_id| {
                    obj.show_chats();
                    obj.emit_by_name::<()>("contact-activated", &[&user_id]);
                }
            ));

            self.chat_stack.connect_notify_local(
                Some("visible-child-name"),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| {
                        obj.update_folder_actions();
                    }
                ),
            );

            let session_expr = Self::Type::this_expression("session");

            session_expr
                .chain_property::<model::ClientStateSession>("chat-folder-list")
                .chain_property::<model::ChatFolderList>("has-folders")
                .bind(&self.folder_bar.get(), "visible", Some(obj));

            let archive_chat_list_expr =
                session_expr.chain_property::<model::ClientStateSession>("archive-chat-list");

            let archive_chat_list_unread_count_expr =
                archive_chat_list_expr.chain_property::<model::ChatList>("unread-chat-count");

            archive_chat_list_expr
                .chain_property::<model::ChatList>("len")
                .chain_closure::<String>(closure!(|_: Self::Type, len: u32| {
                    if len > 0 {
                        "archive-button"
                    } else {
                        "chats-label"
                    }
                }))
                .bind(&self.title_stack.get(), "visible-child-name", Some(obj));

            archive_chat_list_unread_count_expr.bind(
                &self.archive_unread_label.get(),
                "label",
                Some(obj),
            );
            archive_chat_list_unread_count_expr.bind(
                &self.archive_unread_label.get(),
                "visible",
                Some(obj),
            );
        }

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for Sidebar {
        fn direction_changed(&self, previous_direction: gtk::TextDirection) {
            let obj = self.obj();

            if obj.direction() == previous_direction {
                return;
            }

            if let Some(menu) = self.row_menu.get() {
                menu.set_halign(if obj.direction() == gtk::TextDirection::Rtl {
                    gtk::Align::End
                } else {
                    gtk::Align::Start
                });
            }

            if let Some(menu) = self.topic_row_menu.get() {
                menu.set_halign(if obj.direction() == gtk::TextDirection::Rtl {
                    gtk::Align::End
                } else {
                    gtk::Align::Start
                });
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct Sidebar(ObjectSubclass<imp::Sidebar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Sidebar {
    pub(crate) fn row_menu(&self) -> &gtk::PopoverMenu {
        self.imp().row_menu.get_or_init(|| {
            let menu =
                gtk::Builder::from_resource("/app/drey/paper-plane/ui/session/sidebar/row_menu.ui")
                    .object::<gtk::PopoverMenu>("menu")
                    .unwrap();

            menu.set_halign(if self.direction() == gtk::TextDirection::Rtl {
                gtk::Align::End
            } else {
                gtk::Align::Start
            });

            menu
        })
    }

    pub(crate) fn topic_row_menu(&self) -> &gtk::PopoverMenu {
        self.imp().topic_row_menu.get_or_init(|| {
            let menu = gtk::Builder::from_resource(
                "/app/drey/paper-plane/ui/session/content/forum_topics/row_menu.ui",
            )
            .object::<gtk::PopoverMenu>("menu")
            .unwrap();

            menu.set_halign(if self.direction() == gtk::TextDirection::Rtl {
                gtk::Align::End
            } else {
                gtk::Align::Start
            });

            menu
        })
    }

    pub(crate) fn show_chats(&self) {
        self.imp().main_stack.set_visible_child_name("chats");
    }

    pub(crate) fn connect_contact_activated<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("contact-activated", true, move |values| {
            let obj = values[0].get().unwrap();
            let user_id = values[1].get().unwrap();
            f(obj, user_id);
            None
        })
    }

    pub(crate) fn connect_chat_activated<F: Fn(&Self, model::Chat) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("chat-activated", true, move |values| {
            let obj = values[0].get().unwrap();
            let chat = values[1].get().unwrap();
            f(obj, chat);
            None
        })
    }

    pub(crate) fn connect_settings_page_requested<F: Fn(&Self, &str) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("settings-page-requested", true, move |values| {
            let obj = values[0].get().unwrap();
            let page = values[1].get::<glib::GString>().unwrap();
            f(obj, page.as_str());
            None
        })
    }

    pub(crate) fn connect_settings_page_dismissed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("settings-page-dismissed", true, move |values| {
            let obj = values[0].get().unwrap();
            f(obj);
            None
        })
    }

    pub(crate) fn show_profile_settings(&self) {
        self.imp()
            .settings
            .set_selected_option(SettingsOption::Profile);
        self.emit_by_name::<()>(
            "settings-page-requested",
            &[&glib::GString::from("profile-settings")],
        );
    }

    pub(crate) fn show_general_settings(&self) {
        self.imp()
            .settings
            .set_selected_option(SettingsOption::General);
        self.emit_by_name::<()>(
            "settings-page-requested",
            &[&glib::GString::from("general-settings")],
        );
    }

    pub(crate) fn show_appearance_settings(&self) {
        self.imp()
            .settings
            .set_selected_option(SettingsOption::Appearance);
        self.emit_by_name::<()>(
            "settings-page-requested",
            &[&glib::GString::from("appearance-settings")],
        );
    }

    pub(crate) fn show_data_storage_settings(&self) {
        self.imp()
            .settings
            .set_selected_option(SettingsOption::DataStorage);
        self.emit_by_name::<()>(
            "settings-page-requested",
            &[&glib::GString::from("data-storage-settings")],
        );
    }

    pub(crate) fn clear_selected_settings_option(&self) {
        self.imp().settings.clear_selected_option();
    }

    pub(crate) fn begin_chats_search(&self) {
        let imp = self.imp();
        imp.search.reset();
        imp.search.grab_focus();
        imp.navigation_view.push_by_tag("search");
    }

    pub(crate) fn show_archived_chats(&self) {
        self.imp().navigation_view.push_by_tag("archived-chats");
    }

    fn page_in_stack(&self, tag: &str) -> bool {
        let stack = self.imp().navigation_view.navigation_stack();
        for position in 0..stack.n_items() {
            if let Some(page) = stack.item(position).and_downcast::<adw::NavigationPage>() {
                if page.tag().as_deref() == Some(tag) {
                    return true;
                }
            }
        }
        false
    }

    fn handle_chat_activated(&self, chat: &model::Chat) {
        self.emit_by_name::<()>("chat-activated", &[chat]);
        if chat.is_forum() && chat.shows_topics() {
            self.update_forum_topics_page();
        }
    }

    fn update_forum_topics_page(&self) {
        let imp = self.imp();
        let chat = self.selected_chat();
        imp.selected_chat_signal_group
            .get()
            .unwrap()
            .set_target(chat.as_ref());

        if chat
            .as_ref()
            .is_some_and(|chat| chat.is_forum() && chat.shows_topics())
        {
            if !self.page_in_stack("forum-topics") {
                imp.navigation_view.push_by_tag("forum-topics");
            }
        } else if imp.navigation_view.visible_page_tag().as_deref() == Some("forum-topics") {
            imp.navigation_view.pop_to_tag("home");
        }
    }

    pub(crate) fn handle_topic_deleted(&self, topic: &model::ForumTopic) {
        if self.selected_topic().is_some_and(|selected| {
            selected.id() == topic.id() && selected.chat_().id() == topic.chat_().id()
        }) {
            self.set_selected_topic(Option::<model::ForumTopic>::None);
        }
    }

    fn schedule_chat_stack_sync(&self) {
        let imp = self.imp();
        if imp.chat_stack_sync_pending.replace(true) {
            return;
        }

        glib::idle_add_local_once(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                obj.imp().chat_stack_sync_pending.set(false);
                obj.sync_chat_stack();
            }
        ));
    }

    fn sync_chat_stack(&self) {
        let imp = self.imp();
        let active_before = self.active_chat_list();

        let old_pages: Vec<ChatStackPage> = imp
            .chat_stack_pages
            .borrow_mut()
            .drain()
            .map(|(_, page)| page)
            .collect();

        for page in old_pages {
            for handler in page.handlers {
                page.chat_list.disconnect(handler);
            }
            imp.chat_stack.remove(&page.widget);
        }

        let Some(session) = self.session() else {
            self.update_folder_actions();
            return;
        };

        let folder_list = session.chat_folder_list();
        let mut desired_lists = Vec::new();
        for position in 0..folder_list.n_items() {
            if let Some(chat_list) = folder_list.item(position).and_downcast::<model::ChatList>() {
                desired_lists.push(chat_list);
            }
        }

        let mut pages = HashMap::new();
        let mut active_name = None;
        let mut main_name = None;

        for chat_list in desired_lists {
            let (name, title, icon) = chat_list_page_info(&chat_list);

            let sidebar_chat_list: ui::SidebarChatList = glib::Object::builder()
                .property("chat-list", &chat_list)
                .build();
            self.bind_property("selected-chat", &sidebar_chat_list, "selected-chat")
                .flags(glib::BindingFlags::SYNC_CREATE | glib::BindingFlags::BIDIRECTIONAL)
                .build();
            self.bind_property("compact", &sidebar_chat_list, "compact")
                .flags(glib::BindingFlags::SYNC_CREATE)
                .build();
            sidebar_chat_list.connect_chat_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, chat| {
                    obj.handle_chat_activated(&chat);
                }
            ));

            let scrolled = gtk::ScrolledWindow::builder()
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&sidebar_chat_list)
                .build();

            let page = imp
                .chat_stack
                .add_titled_with_icon(&scrolled, Some(&name), &title, &icon);
            update_view_stack_page(&chat_list, &page);

            let mut handlers = Vec::new();
            for property in [
                "title",
                "icon",
                "unread-chat-count",
                "unread-unmuted-chat-count",
            ] {
                let handler = chat_list.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak(rename_to = page)]
                        page,
                        move |chat_list, _| {
                            update_view_stack_page(chat_list, &page);
                        }
                    ),
                );
                handlers.push(handler);
            }

            if active_before.as_ref() == Some(&chat_list) {
                active_name = Some(name.clone());
            }
            if matches!(chat_list.list_type().0, tdlib::enums::ChatList::Main) {
                main_name = Some(name.clone());
            }

            pages.insert(
                name,
                ChatStackPage {
                    widget: scrolled,
                    chat_list,
                    handlers,
                },
            );
        }

        *imp.chat_stack_pages.borrow_mut() = pages;

        let target = active_name
            .or(main_name)
            .or_else(|| imp.chat_stack_pages.borrow().keys().next().cloned());
        if let Some(target) = target {
            imp.chat_stack.set_visible_child_name(&target);
        }

        self.update_folder_actions();
    }

    fn active_chat_list(&self) -> Option<model::ChatList> {
        let imp = self.imp();
        let name = imp.chat_stack.visible_child_name()?;
        imp.chat_stack_pages
            .borrow()
            .get(name.as_str())
            .map(|page| page.chat_list.clone())
    }

    fn active_chat_folder_id(&self) -> Option<ChatFolderId> {
        self.active_chat_list()
            .and_then(|chat_list| chat_list.list_type().chat_folder_id())
    }

    fn active_chat_folder(&self) -> Option<model::ChatFolder> {
        let id = self.active_chat_folder_id()?;
        self.session()?.chat_folder_list().folder(id)
    }

    fn update_folder_actions(&self) {
        let folder_id = self.active_chat_folder_id();
        let is_folder = folder_id.is_some();

        self.action_set_enabled("sidebar.edit-chat-folder", is_folder);
        self.action_set_enabled("sidebar.delete-chat-folder", is_folder);

        let (can_left, can_right) = match (folder_id, self.session()) {
            (Some(id), Some(session)) => {
                let folder_list = session.chat_folder_list();
                (
                    folder_list.can_move_folder(id, -1),
                    folder_list.can_move_folder(id, 1),
                )
            }
            _ => (false, false),
        };

        self.action_set_enabled("sidebar.move-chat-folder-left", can_left);
        self.action_set_enabled("sidebar.move-chat-folder-right", can_right);
    }

    fn present_folder_dialog(&self, dialog: &ui::ChatFolderDialog) {
        let parent = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok());
        dialog.present(parent.as_ref());
    }

    fn new_chat_folder(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let dialog = ui::ChatFolderDialog::new(&session, None);
        self.present_folder_dialog(&dialog);
    }

    fn edit_chat_folder(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let Some(folder) = self.active_chat_folder() else {
            return;
        };
        let dialog = ui::ChatFolderDialog::new(&session, Some(&folder));
        self.present_folder_dialog(&dialog);
    }

    fn move_chat_folder(&self, delta: i32) {
        let Some(session) = self.session() else {
            return;
        };
        let Some(folder_id) = self.active_chat_folder_id() else {
            return;
        };

        let folder_list = session.chat_folder_list();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = folder_list.move_folder(folder_id, delta).await {
                    utils::show_toast(
                        &obj,
                        gettext_f("Failed to move folder: {error}", &[("error", &e.message)]),
                    );
                }
            }
        ));
    }

    fn delete_chat_folder(&self) {
        let Some(folder) = self.active_chat_folder() else {
            return;
        };
        let window = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok());

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let leave_chat_ids = match folder.fetch_chats_to_leave().await {
                    Ok(ids) => ids,
                    Err(e) => {
                        utils::show_toast(
                            &obj,
                            gettext_f(
                                "Failed to prepare folder deletion: {error}",
                                &[("error", &e.message)],
                            ),
                        );
                        return;
                    }
                };

                let body = if leave_chat_ids.is_empty() {
                    gettext_f("“{name}” will be deleted.", &[("name", &folder.title())])
                } else {
                    gettext_f(
                        "“{name}” will be deleted. Chats that are not in another folder will no longer appear in any chat list.",
                        &[("name", &folder.title())],
                    )
                };

                let dialog = adw::AlertDialog::builder()
                    .heading(gettext("Delete Folder?"))
                    .body(body)
                    .build();
                dialog.add_responses(&[
                    ("cancel", &gettext("_Cancel")),
                    ("delete", &gettext("_Delete")),
                ]);
                dialog.set_default_response(Some("cancel"));
                dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);

                let Some(window) = window else {
                    return;
                };
                if dialog.choose_future(Some(&window)).await != "delete" {
                    return;
                }

                if let Err(e) = folder.delete(leave_chat_ids).await {
                    utils::show_toast(
                        &obj,
                        gettext_f("Failed to delete folder: {error}", &[("error", &e.message)]),
                    );
                }
            }
        ));
    }
}

fn chat_list_page_info(chat_list: &model::ChatList) -> (String, String, String) {
    match chat_list.list_type().0 {
        tdlib::enums::ChatList::Main => (
            "main".to_string(),
            gettext("All Chats"),
            "all-chats-symbolic".to_string(),
        ),
        tdlib::enums::ChatList::Folder(data) => (
            format!("folder-{}", data.chat_folder_id),
            chat_list.title(),
            ui::folder_icon_name(&chat_list.icon()).to_string(),
        ),
        _ => (
            "unknown".to_string(),
            String::new(),
            "folder-symbolic".to_string(),
        ),
    }
}

fn update_view_stack_page(chat_list: &model::ChatList, page: &adw::ViewStackPage) {
    let (_, title, icon) = chat_list_page_info(chat_list);
    page.set_title(Some(&title));
    page.set_icon_name(Some(&icon));

    let unread_count = chat_list.unread_chat_count().max(0) as u32;
    page.set_badge_number(unread_count);
    page.set_needs_attention(chat_list.unread_unmuted_chat_count() > 0);
}
