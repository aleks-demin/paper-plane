use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::model;
use crate::utils;

#[derive(Debug)]
struct TopicToggle {
    topic: model::ForumTopic,
    toggle: adw::Toggle,
    name_handler: glib::SignalHandlerId,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/forum_topics/topic_bar.ui")]
    pub(crate) struct ForumTopicBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) selected_topic: glib::WeakRef<model::ForumTopic>,
        pub(super) list: RefCell<Option<model::ForumTopicList>>,
        pub(super) list_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) toggles: RefCell<Vec<TopicToggle>>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) syncing: Cell<bool>,
        pub(super) load_generation: Cell<u64>,
        pub(super) refreshing: Cell<bool>,
        pub(super) pending_refresh: Cell<bool>,
        pub(super) loading_more: Cell<bool>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) toggle_group: TemplateChild<adw::ToggleGroup>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicBar {
        const NAME: &'static str = "PaplForumTopicBar";
        type Type = super::ForumTopicBar;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ForumTopicBar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<model::ForumTopic>("selected-topic")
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
            obj.set_visible(false);

            self.toggle_group.connect_notify_local(
                Some("active-name"),
                clone!(
                    #[weak]
                    obj,
                    move |toggle_group, _| {
                        obj.handle_active_name_changed(toggle_group);
                    }
                ),
            );

            let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
            for property in ["is-forum", "view-as-topics"] {
                chat_signal_group.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            obj.handle_chat_mode_changed();
                        }
                    ),
                );
            }
            self.chat_signal_group.set(chat_signal_group).unwrap();

            let adj = self.scrolled_window.hadjustment();
            adj.connect_value_changed(clone!(
                #[weak]
                obj,
                move |adj| {
                    obj.maybe_load_more(adj);
                }
            ));
        }

        fn dispose(&self) {
            let obj = self.obj();
            obj.disconnect_list();
            obj.clear_toggles();
            utils::unparent_children(&*obj);
        }
    }

    impl WidgetImpl for ForumTopicBar {}
    impl BinImpl for ForumTopicBar {}

    #[gtk::template_callbacks]
    impl ForumTopicBar {
        #[template_callback]
        fn on_scroll_vertical(
            &self,
            _dx: f64,
            dy: f64,
            _scroll: gtk::EventControllerScroll,
        ) -> glib::Propagation {
            let adj = self.scrolled_window.hadjustment();
            adj.set_value(adj.value() + dy * 25.0);

            glib::Propagation::Proceed
        }
    }
}

glib::wrapper! {
    pub(crate) struct ForumTopicBar(ObjectSubclass<imp::ForumTopicBar>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ForumTopicBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ForumTopicBar {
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
        let generation = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(generation);
        imp.refreshing.set(false);
        imp.pending_refresh.set(false);
        imp.loading_more.set(false);

        self.disconnect_list();
        imp.list.replace(None);
        self.clear_toggles();

        imp.chat.set(chat);
        imp.chat_signal_group.get().unwrap().set_target(chat);

        if let Some(chat) = chat {
            if chat.is_forum() {
                self.connect_list(chat);
                self.sync_toggles();
                if !chat.view_as_topics() {
                    self.reload_topics();
                }
            }
        }

        self.update_visibility();
        self.notify("chat");
    }

    fn handle_chat_mode_changed(&self) {
        let imp = self.imp();
        let Some(chat) = self.chat() else {
            self.update_visibility();
            return;
        };

        if !chat.is_forum() {
            self.disconnect_list();
            imp.list.replace(None);
            self.clear_toggles();
            self.update_visibility();
            return;
        }

        if imp.list.borrow().is_none() {
            self.connect_list(&chat);
        }
        self.sync_toggles();
        if !chat.view_as_topics() {
            self.reload_topics();
        }
        self.update_visibility();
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

    fn connect_list(&self, chat: &model::Chat) {
        let imp = self.imp();
        self.disconnect_list();
        let Some(list) = chat.forum_topic_list() else {
            return;
        };
        let handler = list.connect_items_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| {
                obj.sync_toggles();
                obj.update_visibility();
            }
        ));
        imp.list_handler.replace(Some(handler));
        imp.list.replace(Some(list));
    }

    fn disconnect_list(&self) {
        let imp = self.imp();
        if let Some(handler) = imp.list_handler.borrow_mut().take() {
            if let Some(list) = imp.list.borrow().clone() {
                list.disconnect(handler);
            }
        }
    }

    fn reload_topics(&self) {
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
                        obj.sync_toggles();
                        obj.update_visibility();
                    }
                    Err(err) => {
                        log::warn!("Failed to load forum topics: {err:?}");
                    }
                }

                if imp.pending_refresh.replace(false) {
                    obj.reload_topics();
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
        let generation = imp.load_generation.get();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = list.load_more().await;
                let imp = obj.imp();
                if imp.load_generation.get() != generation {
                    return;
                }
                imp.loading_more.set(false);
                match result {
                    Ok(()) => {
                        obj.sync_toggles();
                        obj.update_visibility();
                    }
                    Err(err) => {
                        log::warn!("Failed to load more forum topics: {err:?}");
                    }
                }
            }
        ));
    }

    fn sync_toggles(&self) {
        let imp = self.imp();
        imp.syncing.set(true);

        let topics: Vec<model::ForumTopic> = imp
            .list
            .borrow()
            .as_ref()
            .map(|list| {
                (0..list.n_items())
                    .filter_map(|position| list.item(position).and_downcast::<model::ForumTopic>())
                    .collect()
            })
            .unwrap_or_default();

        let current_ids: Vec<i32> = imp
            .toggles
            .borrow()
            .iter()
            .map(|toggle| toggle.topic.id())
            .collect();
        let desired_ids: Vec<i32> = topics.iter().map(|topic| topic.id()).collect();

        if !desired_ids.starts_with(&current_ids) {
            for entry in imp.toggles.borrow_mut().drain(..) {
                entry.topic.disconnect(entry.name_handler);
                imp.toggle_group.remove(&entry.toggle);
            }
        }

        let existing_len = imp.toggles.borrow().len();
        for topic in topics.into_iter().skip(existing_len) {
            let id = topic.id();
            let toggle = adw::Toggle::new();
            toggle.set_name(Some(&format!("topic-{id}")));
            toggle.set_label(Some(&topic.name()));
            imp.toggle_group.add(toggle.clone());
            let handler = topic.connect_notify_local(
                Some("name"),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |topic, _| {
                        obj.update_topic_title(topic.id());
                    }
                ),
            );
            imp.toggles.borrow_mut().push(TopicToggle {
                topic,
                toggle,
                name_handler: handler,
            });
        }

        // The selected topic is intentionally kept even if it is not among the
        // toggles (e.g. because the list was truncated to its first page), so
        // that the topic view isn't closed by a background refresh.

        imp.syncing.set(false);
        self.update_selection_position();
    }

    fn clear_toggles(&self) {
        let imp = self.imp();
        let was_syncing = imp.syncing.replace(true);
        for entry in imp.toggles.borrow_mut().drain(..) {
            entry.topic.disconnect(entry.name_handler);
            imp.toggle_group.remove(&entry.toggle);
        }
        imp.syncing.set(was_syncing);
    }

    fn update_topic_title(&self, topic_id: i32) {
        let imp = self.imp();
        if let Some(entry) = imp
            .toggles
            .borrow()
            .iter()
            .find(|entry| entry.topic.id() == topic_id)
        {
            entry.toggle.set_label(Some(&entry.topic.name()));
        }
    }

    fn update_selection_position(&self) {
        let imp = self.imp();
        let selected_topic = self.selected_topic();
        let target = match selected_topic {
            Some(selected) => imp
                .toggles
                .borrow()
                .iter()
                .find(|entry| entry.topic.id() == selected.id())
                .map(|entry| format!("topic-{}", entry.topic.id()))
                .unwrap_or_else(|| "all".to_string()),
            None => "all".to_string(),
        };

        if imp.toggle_group.active_name().as_deref() != Some(target.as_str()) {
            imp.syncing.set(true);
            imp.toggle_group.set_active_name(Some(&target));
            imp.syncing.set(false);
        }
    }

    fn handle_active_name_changed(&self, group: &adw::ToggleGroup) {
        let imp = self.imp();
        if imp.syncing.get() {
            return;
        }

        let topic = group.active_name().and_then(|name| {
            let id = name.strip_prefix("topic-")?.parse::<i32>().ok()?;
            imp.toggles
                .borrow()
                .iter()
                .find(|entry| entry.topic.id() == id)
                .map(|entry| entry.topic.clone())
        });
        self.set_selected_topic(topic.as_ref());
    }

    fn update_visibility(&self) {
        let visible = self
            .chat()
            .is_some_and(|chat| chat.is_forum() && !chat.view_as_topics())
            && self
                .imp()
                .list
                .borrow()
                .as_ref()
                .is_some_and(|list| list.n_items() > 0);
        self.set_visible(visible);
    }
}
