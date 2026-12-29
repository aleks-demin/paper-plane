use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::expressions;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/forum_topics.ui")]
    pub(crate) struct ForumTopics {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) selected_topic: glib::WeakRef<model::ForumTopic>,
        pub(super) list: RefCell<Option<model::ForumTopicList>>,
        pub(super) list_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) load_generation: Cell<u64>,
        pub(super) refreshing: Cell<bool>,
        pub(super) pending_refresh: Cell<bool>,
        pub(super) post_update_scheduled: Cell<bool>,
        pub(super) loading_more: Cell<bool>,
        #[template_child]
        pub(super) window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) new_topic_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) empty_new_topic_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopics {
        const NAME: &'static str = "PaplForumTopics";
        type Type = super::ForumTopics;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("forumtopics");

            klass.install_action("forum-topics.new-topic", None, |widget, _, _| {
                widget.new_topic();
            });
            klass.install_action("forum-topics.retry", None, |widget, _, _| {
                widget.reload_topics(true);
            });
            klass.install_action("forum-topics.view-info", None, |widget, _, _| {
                widget.open_info_dialog();
            });
            klass.install_action("forum-topics.view-as-messages", None, |widget, _, _| {
                widget.view_as_messages();
            });
            klass.install_action_async(
                "forum-topics.leave-chat",
                None,
                |widget, _, _| async move {
                    widget.show_leave_chat_dialog().await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[gtk::template_callbacks]
    impl ForumTopics {
        #[template_callback]
        fn list_activate(&self, position: u32) {
            let obj = &*self.obj();
            let Some(list) = self.list.borrow().clone() else {
                return;
            };
            let Some(topic) = list
                .item(position)
                .and_then(|item| item.downcast::<model::ForumTopic>().ok())
            else {
                return;
            };
            obj.set_selected_topic(Some(&topic));
            obj.emit_by_name::<()>("topic-activated", &[&topic]);
        }
    }

    impl ObjectImpl for ForumTopics {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![glib::subclass::Signal::builder("topic-activated")
                    .param_types([model::ForumTopic::static_type()])
                    .build()]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<glib::Object>("selected-topic")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => {
                    let chat = value.get().unwrap();
                    self.obj().set_chat(chat);
                }
                "selected-topic" => {
                    let topic = value.get().unwrap();
                    self.obj().set_selected_topic(topic);
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                "selected-topic" => self.obj().selected_topic().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            expressions::chat_display_name(&super::ForumTopics::this_expression("chat")).bind(
                &*self.window_title,
                "title",
                Some(&*obj),
            );

            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(|_, item| {
                let list_item = item.downcast_ref::<gtk::ListItem>().unwrap();
                list_item.set_child(Some(&ui::SidebarRow::new()));
            });
            factory.connect_bind(|_, item| {
                let list_item = item.downcast_ref::<gtk::ListItem>().unwrap();
                if let Some(row) = list_item.child().and_downcast::<ui::SidebarRow>() {
                    row.set_item(list_item.item().as_ref());
                }
            });
            self.list_view.set_factory(Some(&factory));

            let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
            for property in ["permissions", "is-forum", "view-as-topics"] {
                chat_signal_group.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            obj.update_new_topic_buttons();
                            obj.ensure_list();
                        }
                    ),
                );
            }
            self.chat_signal_group.set(chat_signal_group).unwrap();

            let adj = self.scrolled_window.vadjustment();
            adj.connect_value_changed(clone!(
                #[weak]
                obj,
                move |adj| {
                    obj.maybe_load_more(adj);
                }
            ));
        }

        fn dispose(&self) {
            self.obj().disconnect_list();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for ForumTopics {}
    impl BinImpl for ForumTopics {}
}

glib::wrapper! {
    pub(crate) struct ForumTopics(ObjectSubclass<imp::ForumTopics>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ForumTopics {
    fn default() -> Self {
        Self::new()
    }
}

impl ForumTopics {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }

        let imp = self.imp();
        self.disconnect_list();
        let generation = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(generation);
        imp.refreshing.set(false);
        imp.pending_refresh.set(false);
        imp.post_update_scheduled.set(false);
        imp.loading_more.set(false);
        imp.list.replace(None);

        imp.chat.set(chat);
        imp.chat_signal_group.get().unwrap().set_target(chat);

        self.update_new_topic_buttons();
        let can_leave = chat.is_some_and(|chat| match chat.chat_type() {
            model::ChatType::BasicGroup(data) => {
                data.status().0 != tdlib::enums::ChatMemberStatus::Left
            }
            model::ChatType::Supergroup(data) => {
                data.status().0 != tdlib::enums::ChatMemberStatus::Left
            }
            _ => false,
        });
        self.action_set_enabled("forum-topics.leave-chat", can_leave);

        if let Some(chat) = chat.filter(|chat| chat.is_forum() && chat.shows_topics()) {
            self.setup_list(chat);
        } else {
            imp.list_view.set_model(None::<&gtk::SingleSelection>);
            imp.stack.set_visible_child_name("empty");
        }

        self.notify("chat");
    }

    pub(crate) fn selected_topic(&self) -> Option<model::ForumTopic> {
        self.imp().selected_topic.upgrade()
    }

    pub(crate) fn set_selected_topic(&self, topic: Option<&model::ForumTopic>) {
        if self.selected_topic().as_ref() == topic {
            return;
        }
        self.imp().selected_topic.set(topic);
        self.update_selection_position();
        self.notify("selected-topic");
    }

    pub(crate) fn connect_topic_activated<F: Fn(&Self, model::ForumTopic) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("topic-activated", true, move |values| {
            let obj = values[0].get().unwrap();
            let topic = values[1].get().unwrap();
            f(obj, topic);
            None
        })
    }

    pub(crate) fn refresh(&self) {
        if self.imp().list.borrow().is_none() {
            if let Some(chat) = self
                .chat()
                .filter(|chat| chat.is_forum() && chat.shows_topics())
            {
                self.setup_list(&chat);
            }
            return;
        }
        self.reload_topics(false);
    }

    /// Sets up the topic list if the current chat is shown as a list of topics
    /// and no list was set up yet.
    ///
    /// An existing list is kept, so its content doesn't have to be loaded again
    /// when the view mode of the chat changes back and forth.
    fn ensure_list(&self) {
        if self.imp().list.borrow().is_some() {
            return;
        }
        if let Some(chat) = self
            .chat()
            .filter(|chat| chat.is_forum() && chat.shows_topics())
        {
            self.setup_list(&chat);
        }
    }

    fn setup_list(&self, chat: &model::Chat) {
        let imp = self.imp();
        self.disconnect_list();
        let Some(list) = chat.forum_topic_list() else {
            return;
        };
        let handler = list.connect_items_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| {
                obj.update_list_state();
                obj.schedule_post_list_update();
            }
        ));
        imp.list_handler.replace(Some(handler));
        let selection = gtk::SingleSelection::new(Some(list.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        imp.list_view.set_model(Some(&selection));
        imp.list.replace(Some(list));
        imp.scrolled_window.vadjustment().set_value(0.0);
        self.reload_topics(true);
    }

    fn disconnect_list(&self) {
        let imp = self.imp();
        if let Some(handler) = imp.list_handler.borrow_mut().take() {
            if let Some(list) = imp.list.borrow().clone() {
                list.disconnect(handler);
            }
        }
    }

    fn update_list_state(&self) {
        let imp = self.imp();
        let Some(list) = imp.list.borrow().clone() else {
            return;
        };
        if list.loading() {
            return;
        }
        if list.n_items() == 0 {
            imp.stack.set_visible_child_name("empty");
        } else {
            imp.stack.set_visible_child_name("list");
        }
        self.update_new_topic_buttons();
    }

    fn update_new_topic_buttons(&self) {
        let can_create = self.chat().is_some_and(|chat| chat.can_create_topics());
        self.imp().new_topic_button.set_visible(can_create);
        self.imp().empty_new_topic_button.set_visible(can_create);
        self.action_set_enabled("forum-topics.new-topic", can_create);
    }

    fn update_selection_position(&self) {
        let Some(selection) = self
            .imp()
            .list_view
            .model()
            .and_downcast::<gtk::SingleSelection>()
        else {
            return;
        };
        let Some(list) = self.imp().list.borrow().clone() else {
            return;
        };

        let selected_topic = self.selected_topic();
        let position = selected_topic.as_ref().and_then(|selected| {
            (0..list.n_items()).find(|position| {
                list.item(*position)
                    .and_downcast_ref::<model::ForumTopic>()
                    .is_some_and(|topic| {
                        topic.id() == selected.id() && topic.chat_().id() == selected.chat_().id()
                    })
            })
        });

        let current = selection.selected();
        let target = position.unwrap_or(gtk::INVALID_LIST_POSITION);
        if current != target {
            selection.set_selected(target);
        }
    }

    fn schedule_post_list_update(&self) {
        let imp = self.imp();
        if imp.post_update_scheduled.replace(true) {
            return;
        }
        glib::idle_add_local_once(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                obj.imp().post_update_scheduled.set(false);
                obj.update_selection_position();
            }
        ));
    }

    fn reload_topics(&self, initial: bool) {
        let imp = self.imp();
        let Some(list) = imp.list.borrow().clone() else {
            return;
        };

        if imp.refreshing.get() {
            imp.pending_refresh.set(true);
            return;
        }
        imp.refreshing.set(true);

        let generation = imp.load_generation.get();

        if initial || list.n_items() == 0 {
            imp.stack.set_visible_child_name("loading");
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = list.refresh().await;

                let imp = obj.imp();
                if imp.load_generation.get() != generation {
                    return;
                }
                imp.refreshing.set(false);

                match result {
                    Ok(()) => {
                        obj.update_list_state();
                        obj.schedule_post_list_update();
                    }
                    Err(err) => {
                        log::warn!("Failed to load forum topics: {err:?}");
                        if list.n_items() == 0 {
                            imp.stack.set_visible_child_name("error");
                        } else {
                            utils::show_toast(
                                &obj,
                                gettext_f(
                                    "Failed to load topics: {error}",
                                    &[("error", &err.message)],
                                ),
                            );
                        }
                    }
                }

                if imp.pending_refresh.replace(false) {
                    obj.reload_topics(false);
                }
            }
        ));
    }

    fn maybe_load_more(&self, adj: &gtk::Adjustment) {
        let imp = self.imp();
        let Some(list) = imp.list.borrow().clone() else {
            return;
        };
        if imp.loading_more.get() || list.loading() || !list.has_more() {
            return;
        }
        if adj.value() + adj.page_size() * 2.0 < adj.upper() {
            return;
        }

        imp.loading_more.set(true);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = list.load_more().await;
                obj.imp().loading_more.set(false);
                match result {
                    Ok(()) => {
                        obj.update_list_state();
                        obj.schedule_post_list_update();
                    }
                    Err(err) => {
                        log::warn!("Failed to load more forum topics: {err:?}");
                    }
                }
            }
        ));
    }

    fn new_topic(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let dialog = ui::ForumTopicDialog::new(&chat, None);
        dialog.connect_created(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, topic_id| {
                obj.handle_topic_created(topic_id);
            }
        ));
        let parent = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok());
        dialog.present(parent.as_ref());
    }

    fn handle_topic_created(&self, topic_id: i32) {
        let Some(chat) = self.chat() else {
            return;
        };
        let Some(list) = self.imp().list.borrow().clone() else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match chat.get_forum_topic(topic_id).await {
                    Ok(td_topic) => {
                        let topic = list.upsert_topic(td_topic);
                        obj.set_selected_topic(Some(&topic));
                        obj.emit_by_name::<()>("topic-activated", &[&topic]);
                    }
                    Err(err) => {
                        log::warn!("Failed to fetch created topic: {err:?}");
                        obj.refresh();
                    }
                }
            }
        ));
    }

    fn open_info_dialog(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let parent = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok());
        ui::ChatInfoWindow::new(&parent, &chat).present();
    }

    fn view_as_messages(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        utils::spawn(async move {
            if let Err(err) =
                tdlib::functions::toggle_chat_view_as_topics(chat_id, false, client_id).await
            {
                log::warn!("Failed to switch to view as messages: {err:?}");
            }
        });
    }

    async fn show_leave_chat_dialog(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Leave chat?")),
            Some(&gettext("Do you want to leave this chat?")),
        );
        dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
        dialog.set_default_response(Some("no"));
        dialog.set_close_response("no");
        dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

        let Some(parent) = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
        else {
            return;
        };

        if dialog.choose_future(Some(&parent)).await == "yes" {
            match tdlib::functions::leave_chat(chat.id(), chat.session_().client_().id()).await {
                Ok(_) => {
                    utils::ancestor::<_, ui::Session>(self).unselect_chat();
                }
                Err(err) => log::warn!("Failed to leave chat: {err:?}"),
            }
        }
    }
}
