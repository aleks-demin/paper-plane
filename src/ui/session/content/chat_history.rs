use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use futures::Future;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use super::chat_search::ChatSearchNavigationSnapshot;
use crate::expressions;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// The number of messages requested per page.
const PAGE_SIZE: i32 = 50;

/// The number of messages to aim for when initially filling the chat history.
const INITIAL_MESSAGES: usize = 50;

/// The maximum number of local requests made for the initial fill.
const MAX_INITIAL_REQUESTS: usize = 6;

/// The number of messages requested per chat search page while navigating
/// between results.
const SEARCH_PAGE_SIZE: i32 = 30;

/// The delay, in milliseconds, before the viewed messages are sent to TDLib.
/// Messages are accumulated in the meantime, so that scrolling doesn't issue
/// a TDLib request on every change of the visible messages.
const VIEW_MESSAGES_DELAY_MS: u64 = 150;

/// A position in the chat history that can be restored later, e.g. when
/// walking the jump history back with the scroll-down button.
#[derive(Debug)]
enum HistoryPosition {
    /// The history was anchored at the newest message of the chat.
    Newest,
    /// The history was anchored at a message, e.g. an unread block.
    Message {
        id: crate::types::MessageId,
        is_unread_anchor: bool,
    },
}

/// The active search navigation in the chat history.
#[derive(Debug)]
struct ChatSearchNavigation {
    query: String,
    /// Matching message ids in search result order, i.e. newest first.
    message_ids: Vec<crate::types::MessageId>,
    current_index: usize,
    next_cursor: Option<String>,
    total_count: i32,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/chat_history.ui")]
    pub(crate) struct ChatHistory {
        pub(super) context: RefCell<Option<model::ChatHistoryContext>>,
        pub(super) model: RefCell<Option<model::ChatHistoryModel>>,
        pub(super) context_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) supergroup_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) topic_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) sponsored_list: RefCell<Option<gio::ListStore>>,
        pub(super) jump_stack: RefCell<Vec<super::HistoryPosition>>,
        /// Whether the message the history is anchored at was seen in the
        /// viewport since the history was installed. See the scroll handler
        /// for how this is used to invalidate the jump history.
        pub(super) jump_anchor_seen: Cell<bool>,
        /// Counter incremented for each history fill request, so that a
        /// superseded asynchronous fill doesn't install its model over a newer
        /// one.
        pub(super) fill_generation: Cell<u64>,
        /// A message of another chat to jump to once its chat is selected,
        /// as `(chat_id, message_id)`. Used when jumping to a replied message
        /// that belongs to another chat.
        pub(super) pending_jump: Cell<(i64, i64)>,
        pub(super) is_auto_scrolling: Cell<bool>,
        pub(super) is_loading_messages: Cell<bool>,
        pub(super) sticky: Cell<bool>,
        /// The message to highlight after jumping from search, or `0`.
        pub(super) highlighted_message_id: Cell<i64>,
        pub(super) highlight_source: RefCell<Option<glib::SourceId>>,
        /// The target of an in-flight search jump, applied once the history
        /// around it has been installed.
        pub(super) pending_highlight: Cell<i64>,
        pub(super) search_active: Cell<bool>,
        pub(super) search_results_available: Cell<bool>,
        pub(super) search_loading_results: Cell<bool>,
        pub(super) search_debounce_source: RefCell<Option<glib::SourceId>>,
        pub(super) search_navigation: RefCell<Option<ChatSearchNavigation>>,
        pub(super) search_navigation_generation: Cell<u64>,
        pub(super) search_loading_older: Cell<bool>,
        pub(super) viewed_message_ids: RefCell<HashSet<i64>>,
        pub(super) viewed_message_ids_changed: Cell<bool>,
        pub(super) view_messages_scheduled: Cell<bool>,
        pub(super) gap_handler: RefCell<
            Option<(
                glib::WeakRef<model::ChatHistoryModel>,
                glib::SignalHandlerId,
            )>,
        >,
        #[template_child]
        pub(super) header_bar: TemplateChild<adw::HeaderBar>,
        #[template_child]
        pub(super) title_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) topic_icon: TemplateChild<ui::Avatar>,
        #[template_child]
        pub(super) topic_title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) topic_subtitle_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) unread_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
        #[template_child]
        pub(super) chat_action_bar: TemplateChild<ui::ChatActionBar>,
        #[template_child]
        pub(super) topic_bar: TemplateChild<ui::ForumTopicBar>,
        #[template_child]
        pub(super) back_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) search_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) menu_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub(super) search_entry: TemplateChild<gtk::Entry>,
        #[template_child]
        pub(super) search_clear_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) search_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) search_loading_spinner: TemplateChild<gtk::Spinner>,
        #[template_child]
        pub(super) search_results_backdrop: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) search_results: TemplateChild<ui::ChatSearchResults>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatHistory {
        const NAME: &'static str = "PaplChatHistory";
        type Type = super::ChatHistory;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action("chat-history.view-info", None, move |widget, _, _| {
                widget.open_info_dialog();
            });
            klass.install_action("chat-history.scroll-down", None, move |widget, _, _| {
                widget.handle_scroll_down();
            });
            klass.install_action("chat-history.search", None, move |widget, _, _| {
                widget.begin_search();
            });
            klass.install_action("chat-history.search-close", None, move |widget, _, _| {
                widget.close_search();
            });
            klass.install_action("chat-history.search-older", None, move |widget, _, _| {
                widget.navigate_search_older();
            });
            klass.install_action("chat-history.search-newer", None, move |widget, _, _| {
                widget.navigate_search_newer();
            });
            klass.install_action(
                "chat-history.reply",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    let message_id = variant.and_then(|v| v.get()).unwrap();
                    widget.imp().chat_action_bar.reply_to_message_id(message_id);
                },
            );
            klass.install_action(
                "chat-history.edit",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    let message_id = variant.and_then(|v| v.get()).unwrap();
                    widget.imp().chat_action_bar.edit_message_id(message_id);
                },
            );
            klass.install_action(
                "chat-history.jump-to-message",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    let message_id = variant.and_then(|v| v.get()).unwrap();
                    widget.jump_to_message(message_id);
                },
            );
            klass.install_action(
                "chat-history.open-thread",
                Some(glib::VariantTy::INT64),
                move |widget, _, variant| {
                    let message_id = variant.and_then(|v| v.get()).unwrap();
                    widget.open_thread(message_id);
                },
            );
            klass.install_action("chat-history.close-thread", None, move |widget, _, _| {
                widget.emit_by_name::<()>("thread-closed", &[]);
            });
            klass.install_action_async(
                "chat-history.leave-chat",
                None,
                |widget, _, _| async move {
                    widget.show_leave_chat_dialog().await;
                },
            );
            klass.install_action("chat-history.edit-topic", None, |widget, _, _| {
                if let Some(topic) = widget.topic() {
                    super::super::forum_topics::show_edit_dialog(
                        widget.parent_window().as_ref(),
                        &topic,
                    );
                }
            });
            klass.install_action("chat-history.close-topic", None, |widget, _, _| {
                if let Some(topic) = widget.topic() {
                    super::super::forum_topics::toggle_closed(&topic, true);
                }
            });
            klass.install_action("chat-history.reopen-topic", None, |widget, _, _| {
                if let Some(topic) = widget.topic() {
                    super::super::forum_topics::toggle_closed(&topic, false);
                }
            });
            klass.install_action("chat-history.pin-topic", None, |widget, _, _| {
                if let Some(topic) = widget.topic() {
                    super::super::forum_topics::toggle_pinned(&topic, true);
                }
            });
            klass.install_action("chat-history.unpin-topic", None, |widget, _, _| {
                if let Some(topic) = widget.topic() {
                    super::super::forum_topics::toggle_pinned(&topic, false);
                }
            });
            klass.install_action_async(
                "chat-history.delete-topic",
                None,
                |widget, _, _| async move {
                    widget.delete_topic().await;
                },
            );
            klass.install_action("chat-history.view-as-topics", None, |widget, _, _| {
                if let Some(chat) = widget.chat() {
                    let chat_id = chat.id();
                    let client_id = chat.session_().client_().id();
                    crate::utils::spawn(async move {
                        if let Err(err) =
                            tdlib::functions::toggle_chat_view_as_topics(chat_id, true, client_id)
                                .await
                        {
                            log::warn!("Failed to switch to view as topics: {err:?}");
                        }
                    });
                }
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatHistory {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("topic-deleted").build(),
                    glib::subclass::Signal::builder("topic-selected")
                        .param_types([model::ForumTopic::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("thread-requested")
                        .param_types([i64::static_type(), i64::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("thread-closed").build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::ChatHistoryContext>("context")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .read_only()
                        .build(),
                    glib::ParamSpecObject::builder::<model::ForumTopic>("topic")
                        .read_only()
                        .build(),
                    glib::ParamSpecObject::builder::<model::MessageThread>("thread")
                        .read_only()
                        .build(),
                    glib::ParamSpecBoolean::builder("sticky")
                        .read_only()
                        .build(),
                    glib::ParamSpecInt64::builder("highlighted-message-id")
                        .read_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "context" => {
                    let context = value.get().unwrap();
                    obj.set_context(context);
                }
                "sticky" => obj.set_sticky(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "context" => obj.context().to_value(),
                "chat" => obj.chat().to_value(),
                "topic" => obj.topic().to_value(),
                "thread" => obj.thread().to_value(),
                "sticky" => obj.sticky().to_value(),
                "highlighted-message-id" => obj.highlighted_message_id().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.setup_expressions();
            obj.setup_signal_groups();
            obj.action_set_enabled("chat-history.search", false);
            obj.action_set_enabled("chat-history.search-older", false);
            obj.action_set_enabled("chat-history.search-newer", false);
            obj.action_set_enabled("chat-history.search-close", false);

            self.search_entry.connect_changed(clone!(
                #[weak]
                obj,
                move |_| obj.schedule_search()
            ));
            self.search_entry.connect_activate(clone!(
                #[weak]
                obj,
                move |_| obj.show_search_results()
            ));
            self.search_clear_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| obj.clear_search_entry()
            ));
            let entry_click = gtk::GestureClick::new();
            entry_click.set_propagation_phase(gtk::PropagationPhase::Capture);
            entry_click.connect_released(clone!(
                #[weak]
                obj,
                move |_, _, _, _| {
                    if obj.imp().search_active.get() && !obj.imp().search_results.is_visible() {
                        obj.show_search_results();
                    }
                }
            ));
            self.search_entry.add_controller(entry_click);

            let backdrop_click = gtk::GestureClick::new();
            backdrop_click.connect_pressed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| obj.hide_search_results()
            ));
            self.search_results_backdrop.add_controller(backdrop_click);

            let chat_click = gtk::GestureClick::new();
            chat_click.set_propagation_phase(gtk::PropagationPhase::Capture);
            chat_click.connect_pressed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| obj.hide_search_results()
            ));
            self.scrolled_window.add_controller(chat_click);

            self.search_results.connect_message_activated(clone!(
                #[weak]
                obj,
                move |results, message_id| {
                    if let Some(snapshot) = results.navigation_snapshot(message_id) {
                        obj.start_search_navigation(snapshot);
                    }
                    obj.hide_search_results();
                    obj.reveal_message(message_id);
                    obj.imp().search_entry.grab_focus();
                }
            ));
            self.search_results.connect_results_changed(clone!(
                #[weak]
                obj,
                move |_, has_results| {
                    obj.imp().search_results_available.set(has_results);
                    if has_results && obj.imp().search_active.get() {
                        obj.show_search_results();
                    } else if !has_results {
                        obj.hide_search_results();
                    }
                }
            ));
            self.search_results.connect_loading_changed(clone!(
                #[weak]
                obj,
                move |_, loading| {
                    obj.imp().search_loading_results.set(loading);
                    obj.update_search_entry_ui();
                }
            ));

            let key_controller = gtk::EventControllerKey::new();
            key_controller.set_propagation_phase(gtk::PropagationPhase::Capture);
            key_controller.connect_key_pressed(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, key, _, _| {
                    if key == gtk::gdk::Key::Escape && obj.imp().search_active.get() {
                        if obj.imp().search_results.is_visible() {
                            obj.hide_search_results();
                        } else {
                            obj.close_search();
                        }
                        glib::Propagation::Stop
                    } else {
                        glib::Propagation::Proceed
                    }
                }
            ));
            obj.add_controller(key_controller);

            self.topic_bar.connect_notify_local(
                Some("selected-topic"),
                clone!(
                    #[weak]
                    obj,
                    move |topic_bar, _| {
                        let selected = topic_bar.selected_topic();
                        if obj.topic() == selected {
                            return;
                        }
                        obj.emit_by_name::<()>("topic-selected", &[&selected]);
                    }
                ),
            );

            let adj = self.list_view.vadjustment().unwrap();
            adj.connect_value_changed(clone!(
                #[weak]
                obj,
                move |adj| {
                    obj.schedule_view_messages();

                    let imp = obj.imp();

                    if imp.is_loading_messages.get() {
                        return;
                    }

                    if imp.is_auto_scrolling.get() {
                        if adj.value() + adj.page_size() >= adj.upper() {
                            imp.is_auto_scrolling.set(false);
                            obj.set_sticky(true);
                        }
                    } else {
                        obj.set_sticky(adj.value() + adj.page_size() >= adj.upper());

                        // The jump history is only valid while the message the
                        // history is anchored at is visible. Once the user scrolls
                        // it out of the viewport, the jump history is abandoned.
                        // The anchor is not necessarily visible right after a jump
                        // or a restore, so the history is only abandoned once it
                        // was visible and disappeared again.
                        if !imp.jump_stack.borrow().is_empty() {
                            let anchor = imp
                                .model
                                .borrow()
                                .as_ref()
                                .map(|m| m.anchor())
                                .unwrap_or_default();

                            if anchor != 0 {
                                if imp.viewed_message_ids.borrow().contains(&anchor) {
                                    imp.jump_anchor_seen.set(true);
                                } else if imp.jump_anchor_seen.get() {
                                    log::debug!(
                                        "Clearing jump stack, message {anchor} is no longer visible"
                                    );
                                    imp.jump_anchor_seen.set(false);
                                    imp.jump_stack.borrow_mut().clear();
                                }
                            }
                        }

                        obj.maybe_load_more();
                    }
                }
            ));

            adj.connect_upper_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    if obj.sticky() || obj.imp().is_auto_scrolling.get() {
                        obj.scroll_down();
                    }
                }
            ));
        }

        fn dispose(&self) {
            let obj = self.obj();

            if let Some((model, handler)) = obj.imp().gap_handler.borrow_mut().take() {
                if let Some(model) = model.upgrade() {
                    model.disconnect(handler);
                }
            }

            if let Some(context) = obj.context() {
                for chat in context.chats() {
                    perform_chat_action(&chat, tdlib::functions::close_chat);
                }
            }
        }
    }

    impl WidgetImpl for ChatHistory {}

    impl BinImpl for ChatHistory {}
}

glib::wrapper! {
    pub(crate) struct ChatHistory(ObjectSubclass<imp::ChatHistory>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatHistory {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn setup_expressions(&self) {
        let chat_expression = Self::this_expression("chat");

        // Chat title
        expressions::chat_display_name(&chat_expression).bind(
            &*self.imp().window_title,
            "title",
            Some(self),
        );
    }

    pub(crate) fn highlighted_message_id(&self) -> i64 {
        self.imp().highlighted_message_id.get()
    }

    pub(crate) fn begin_search(&self) {
        self.open_search(None);
    }

    /// Activates the in-chat search and searches for the given query, e.g. a
    /// hashtag clicked in a message.
    pub(crate) fn search_for(&self, query: &str) {
        self.open_search(Some(query));
    }

    fn open_search(&self, query: Option<&str>) {
        let Some(context) = self.context() else {
            return;
        };
        if self.imp().model.borrow().is_none() {
            return;
        }

        let imp = self.imp();
        if imp.search_active.get() {
            if let Some(query) = query {
                imp.search_entry.set_text(query);
                self.cancel_search_debounce();
                self.on_search_changed();
            } else {
                let query = imp.search_entry.text().to_string();
                imp.search_results.start_query(&query);
            }
            self.show_search_results();
            imp.search_entry.grab_focus();
            return;
        }

        let query = query.unwrap_or_default();
        imp.search_active.set(true);
        imp.search_results.set_context(&context);
        self.clear_search_navigation();
        imp.search_entry.set_text(query);
        self.cancel_search_debounce();
        imp.search_results.start_query(query);
        self.update_search_navigation_ui();
        imp.search_entry.grab_focus();
    }

    fn schedule_search(&self) {
        let imp = self.imp();
        if !imp.search_active.get() {
            return;
        }
        self.update_search_entry_ui();
        self.cancel_search_debounce();

        let source_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(150),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().search_debounce_source.replace(None);
                    obj.on_search_changed();
                }
            ),
        );
        imp.search_debounce_source.replace(Some(source_id));
    }

    fn cancel_search_debounce(&self) {
        if let Some(source_id) = self.imp().search_debounce_source.borrow_mut().take() {
            source_id.remove();
        }
    }

    fn clear_search_entry(&self) {
        let imp = self.imp();
        imp.search_entry.set_text("");
        self.cancel_search_debounce();
        self.on_search_changed();
        imp.search_entry.grab_focus();
    }

    fn update_search_entry_ui(&self) {
        let imp = self.imp();
        let active = imp.search_active.get();
        let loading =
            active && (imp.search_loading_results.get() || imp.search_loading_older.get());
        imp.search_loading_spinner.set_visible(loading);
        imp.search_clear_button
            .set_visible(active && !loading && !imp.search_entry.text().is_empty());
    }

    fn on_search_changed(&self) {
        let imp = self.imp();
        if !imp.search_active.get() {
            return;
        }

        let query = imp.search_entry.text().trim().to_string();
        let clear_navigation = imp
            .search_navigation
            .borrow()
            .as_ref()
            .is_some_and(|navigation| navigation.query != query);
        if clear_navigation {
            self.clear_search_navigation();
        }

        imp.search_results.start_query(&query);
        self.show_search_results();
    }

    fn show_search_results(&self) {
        let imp = self.imp();
        if !imp.search_active.get() || !imp.search_results_available.get() {
            return;
        }
        imp.search_results_backdrop.set_visible(true);
        imp.search_results.set_visible(true);
    }

    fn hide_search_results(&self) {
        let imp = self.imp();
        imp.search_results_backdrop.set_visible(false);
        imp.search_results.set_visible(false);
    }

    fn close_search(&self) {
        let imp = self.imp();
        imp.search_active.set(false);
        self.cancel_search_debounce();
        self.clear_search_navigation();
        self.hide_search_results();
        imp.search_entry.set_text("");
        imp.search_results.reset();
        imp.pending_highlight.set(0);
        self.clear_highlight();
        self.update_search_navigation_ui();
    }

    /// Clears transient search-related state, e.g. when the chat or topic
    /// changes.
    fn reset_search_state(&self) {
        self.action_set_enabled("chat-history.search", false);
        self.close_search();
    }

    fn start_search_navigation(&self, snapshot: ChatSearchNavigationSnapshot) {
        if snapshot.message_ids.is_empty() {
            self.clear_search_navigation();
            return;
        }

        let imp = self.imp();
        let generation = imp.search_navigation_generation.get().wrapping_add(1);
        imp.search_navigation_generation.set(generation);
        imp.search_loading_older.set(false);
        self.clear_highlight();

        let current_index = snapshot
            .current_index
            .min(snapshot.message_ids.len().saturating_sub(1));
        imp.search_navigation.replace(Some(ChatSearchNavigation {
            query: snapshot.query,
            message_ids: snapshot.message_ids,
            current_index,
            next_cursor: snapshot.next_cursor,
            total_count: snapshot.total_count,
        }));
        self.update_search_navigation_ui();
    }

    fn clear_search_navigation(&self) {
        let imp = self.imp();
        let had_navigation = imp.search_navigation.borrow_mut().take().is_some();
        if had_navigation {
            let generation = imp.search_navigation_generation.get().wrapping_add(1);
            imp.search_navigation_generation.set(generation);
            imp.search_loading_older.set(false);
            imp.pending_highlight.set(0);
            self.clear_highlight();
        }
        self.update_search_navigation_ui();
    }

    fn update_search_navigation_ui(&self) {
        let imp = self.imp();
        if !imp.search_active.get() {
            imp.title_stack.set_visible_child_name(
                if self.topic().is_some() || self.thread().is_some() {
                    "topic"
                } else {
                    "chat"
                },
            );
            imp.search_button.set_visible(true);
            imp.menu_button.set_visible(true);
            imp.search_results_backdrop.set_visible(false);
            imp.search_results.set_visible(false);
            self.update_search_entry_ui();
            self.action_set_enabled("chat-history.search-older", false);
            self.action_set_enabled("chat-history.search-newer", false);
            self.action_set_enabled("chat-history.search-close", false);
            return;
        }

        imp.title_stack.set_visible_child_name("search");
        imp.search_button.set_visible(false);
        imp.menu_button.set_visible(false);
        self.action_set_enabled("chat-history.search-close", true);

        let navigation = imp.search_navigation.borrow();
        let Some(navigation) = navigation.as_ref() else {
            imp.search_count_label.set_label("");
            self.update_search_entry_ui();
            self.action_set_enabled("chat-history.search-older", false);
            self.action_set_enabled("chat-history.search-newer", false);
            return;
        };

        let current = navigation.current_index + 1;
        let current_text = current.to_string();
        if navigation.total_count > 0 {
            let total = navigation
                .total_count
                .max(navigation.message_ids.len() as i32);
            let total_text = total.to_string();
            let count_text = gettext_f(
                "{current} of {total}",
                &[("current", &current_text), ("total", &total_text)],
            );
            imp.search_count_label.set_label(&count_text);
        } else {
            imp.search_count_label.set_label(&current_text);
        }

        let loading_older = imp.search_loading_older.get();
        let has_older = navigation.current_index + 1 < navigation.message_ids.len()
            || navigation.next_cursor.is_some();
        let has_newer = navigation.current_index > 0;
        self.action_set_enabled("chat-history.search-older", has_older && !loading_older);
        self.action_set_enabled("chat-history.search-newer", has_newer && !loading_older);
        self.update_search_entry_ui();
    }

    pub(crate) fn search_older(&self) {
        self.navigate_search_older();
    }

    pub(crate) fn search_newer(&self) {
        self.navigate_search_newer();
    }

    fn navigate_search_older(&self) {
        let imp = self.imp();
        if imp.search_loading_older.get() || imp.search_navigation.borrow().is_none() {
            return;
        }
        self.hide_search_results();
        imp.search_entry.grab_focus();

        let immediate_next = {
            let navigation = imp.search_navigation.borrow();
            navigation.as_ref().and_then(|navigation| {
                (navigation.current_index + 1 < navigation.message_ids.len())
                    .then_some(navigation.current_index + 1)
            })
        };
        if let Some(index) = immediate_next {
            self.move_search_to_index(index);
            return;
        }

        let Some((query, cursor, generation)) = ({
            let navigation = imp.search_navigation.borrow();
            navigation.as_ref().and_then(|navigation| {
                navigation.next_cursor.clone().map(|cursor| {
                    (
                        navigation.query.clone(),
                        cursor,
                        imp.search_navigation_generation.get(),
                    )
                })
            })
        }) else {
            return;
        };

        let Some(context) = self.context() else {
            return;
        };

        imp.search_loading_older.set(true);
        self.update_search_navigation_ui();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = context
                    .search_messages(&query, Some(cursor.as_str()), SEARCH_PAGE_SIZE)
                    .await;

                let imp = obj.imp();
                if imp.search_navigation_generation.get() != generation {
                    return;
                }
                imp.search_loading_older.set(false);

                match result {
                    Ok(page) => obj.apply_search_older_page(page),
                    Err(error) => {
                        log::warn!("Failed to load more search results: {error:?}");
                        obj.update_search_navigation_ui();
                        utils::show_toast(&obj, gettext("Couldn't load more search results"));
                    }
                }
            }
        ));
    }

    fn apply_search_older_page(&self, page: model::MessageSearchPage) {
        let model::MessageSearchPage {
            messages,
            next_cursor,
            total_count,
        } = page;
        let imp = self.imp();

        let target = {
            let mut navigation = imp.search_navigation.borrow_mut();
            let Some(navigation) = navigation.as_mut() else {
                return;
            };

            for message in messages {
                let message_id = message.id();
                if navigation.message_ids.contains(&message_id) {
                    continue;
                }
                navigation.message_ids.push(message_id);
            }

            navigation.next_cursor = next_cursor;
            if total_count > 0 {
                navigation.total_count = total_count;
            }

            let next_index = navigation.current_index + 1;
            if next_index < navigation.message_ids.len() {
                navigation.current_index = next_index;
                Some(navigation.message_ids[next_index])
            } else {
                None
            }
        };

        self.update_search_navigation_ui();
        if let Some(message_id) = target {
            self.reveal_message(message_id);
        }
    }

    fn navigate_search_newer(&self) {
        let imp = self.imp();
        if imp.search_loading_older.get() || imp.search_navigation.borrow().is_none() {
            return;
        }
        self.hide_search_results();
        imp.search_entry.grab_focus();

        let previous_index = {
            let navigation = imp.search_navigation.borrow();
            navigation
                .as_ref()
                .and_then(|navigation| navigation.current_index.checked_sub(1))
        };
        if let Some(index) = previous_index {
            self.move_search_to_index(index);
        }
    }

    fn move_search_to_index(&self, index: usize) {
        let imp = self.imp();
        let target = {
            let mut navigation = imp.search_navigation.borrow_mut();
            let Some(navigation) = navigation.as_mut() else {
                return;
            };
            if index >= navigation.message_ids.len() {
                return;
            }
            navigation.current_index = index;
            navigation.message_ids[index]
        };

        self.update_search_navigation_ui();
        self.reveal_message(target);
    }

    fn highlight_message(&self, message_id: i64) {
        const HIGHLIGHT_DURATION_MS: u64 = 2500;

        let imp = self.imp();
        if let Some(source_id) = imp.highlight_source.borrow_mut().take() {
            source_id.remove();
        }

        imp.highlighted_message_id.set(message_id);
        self.notify("highlighted-message-id");

        if message_id == 0 {
            return;
        }

        let source_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(HIGHLIGHT_DURATION_MS),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    let imp = obj.imp();
                    imp.highlight_source.replace(None);
                    imp.highlighted_message_id.set(0);
                    obj.notify("highlighted-message-id");
                }
            ),
        );
        imp.highlight_source.replace(Some(source_id));
    }

    fn clear_highlight(&self) {
        let imp = self.imp();
        if let Some(source_id) = imp.highlight_source.borrow_mut().take() {
            source_id.remove();
        }
        if imp.highlighted_message_id.get() != 0 {
            imp.highlighted_message_id.set(0);
            self.notify("highlighted-message-id");
        }
    }

    fn open_info_dialog(&self) {
        let Some(context) = self.context() else {
            return;
        };
        let chat = context.header_chat();

        if let Some(user) = chat.chat_type().user() {
            if let Some(session) = self
                .ancestor(ui::Session::static_type())
                .and_downcast::<ui::Session>()
            {
                session.show_user_page(&user);
            }
            return;
        }

        ui::ChatInfoWindow::new(&self.parent_window(), &chat).present();
    }

    async fn show_leave_chat_dialog(&self) {
        let Some(context) = self.context().filter(|context| !context.is_thread()) else {
            return;
        };
        let chat = context.chat();
        let dialog = adw::AlertDialog::new(
            Some(&gettext("Leave chat?")),
            Some(&gettext("Do you want to leave this chat?")),
        );
        dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
        dialog.set_default_response(Some("no"));
        dialog.set_close_response("no");
        dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

        if dialog
            .choose_future(Some(&self.parent_window().unwrap()))
            .await
            == "yes"
        {
            match tdlib::functions::leave_chat(chat.id(), chat.session_().client_().id()).await {
                Ok(_) => {
                    // Unselect recently left chat
                    utils::ancestor::<_, ui::Session>(self).unselect_chat();
                }
                Err(e) => log::warn!("Failed to leave chat: {:?}", e),
            }
        }
    }

    fn parent_window(&self) -> Option<gtk::Window> {
        self.root()?.downcast().ok()
    }

    pub(crate) fn remove_sponsored_message(&self, sponsored_message: &model::SponsoredMessage) {
        let imp = self.imp();
        let sponsored_list = imp.sponsored_list.borrow();
        let Some(list) = sponsored_list.as_ref() else {
            return;
        };

        for i in 0..list.n_items() {
            if list.item(i).as_ref() == Some(sponsored_message.upcast_ref::<glib::Object>()) {
                list.remove(i);
                break;
            }
        }
    }

    pub(crate) fn remove_all_sponsored_messages(&self) {
        let imp = self.imp();
        let sponsored_list = imp.sponsored_list.borrow();
        let Some(list) = sponsored_list.as_ref() else {
            return;
        };

        while list.n_items() > 0 {
            list.remove(0);
        }
    }

    fn request_sponsored_message(&self, chat: &model::Chat, list: &gio::ListStore) {
        utils::spawn(clone!(
            #[weak]
            chat,
            #[weak]
            list,
            async move {
                match model::SponsoredMessage::request(&chat).await {
                    Ok(sponsored_message) => {
                        if let Some(sponsored_message) = sponsored_message {
                            list.append(&sponsored_message);
                        }
                    }
                    Err(e) => {
                        if e.code != 404 {
                            log::warn!("Failed to request a SponsoredMessage: {:?}", e);
                        }
                    }
                }
            }
        ));
    }

    pub(crate) fn add_to_viewed_message_ids(&self, message_id: i64) {
        let imp = self.imp();
        if imp.viewed_message_ids.borrow_mut().insert(message_id) {
            imp.viewed_message_ids_changed.set(true);
        }
    }

    pub(crate) fn remove_from_viewed_message_ids(&self, message_id: i64) {
        let imp = self.imp();
        if imp.viewed_message_ids.borrow_mut().remove(&message_id) {
            imp.viewed_message_ids_changed.set(true);
        }
    }

    fn clear_viewed_message_ids(&self) {
        let imp = self.imp();
        imp.viewed_message_ids.borrow_mut().clear();
        imp.viewed_message_ids_changed.set(false);
    }

    pub(crate) fn message_menu(&self, row: &ui::MessageRow) -> gtk::PopoverMenu {
        let menu =
            gtk::Builder::from_resource("/app/drey/paper-plane/ui/session/content/message_menu.ui")
                .object::<gtk::PopoverMenu>("menu")
                .unwrap();

        menu.set_halign(if self.direction() == gtk::TextDirection::Rtl {
            gtk::Align::End
        } else {
            gtk::Align::Start
        });
        menu.set_menu_model(Some(&Self::build_message_menu_model(row)));
        menu
    }

    fn build_message_menu_model(row: &ui::MessageRow) -> gio::Menu {
        let menu = gio::Menu::new();
        let section = gio::Menu::new();

        let append_item = |label: &str, action: &str, hide_when_disabled: bool| {
            let item = gio::MenuItem::new(Some(label), Some(action));
            if hide_when_disabled {
                item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
            }
            item
        };

        section.append_item(&append_item(
            &gettext("_React"),
            "message-row.react-menu",
            true,
        ));
        section.append_item(&append_item(&gettext("_Reply"), "message-row.reply", true));
        section.append_item(&append_item(&gettext("_Edit"), "message-row.edit", true));
        section.append_item(&append_item(
            &gettext("_Copy Text"),
            "message-row.copy-text",
            false,
        ));

        let is_document = row
            .message()
            .downcast_ref::<model::Message>()
            .is_some_and(|message| {
                matches!(
                    message.content().0,
                    tdlib::enums::MessageContent::MessageDocument(_)
                )
            });
        if is_document {
            section.append_item(&append_item(
                &gettext("_Save to Downloads"),
                "message-row.save-to-downloads",
                false,
            ));
            section.append_item(&append_item(
                &gettext("Save _As…"),
                "message-row.save-as",
                false,
            ));
        }

        section.append_item(&append_item(
            &gettext("Delete for Ever_yone"),
            "message-row.revoke-delete",
            true,
        ));
        section.append_item(&append_item(
            &gettext("_Delete for Me"),
            "message-row.delete",
            true,
        ));

        if let Some(sponsored_message) = row.message().downcast_ref::<model::SponsoredMessage>() {
            let submenu = gio::Menu::new();
            let mut seen = HashSet::new();
            let additional_info = sponsored_message.additional_info();

            let mut append_info = |text: String| {
                if text.is_empty() || !seen.insert(text.clone()) {
                    return;
                }
                let label = text.replace('_', "__");
                let item = gio::MenuItem::new(Some(&label), None);
                item.set_action_and_target_value(
                    Some("message-row.copy-sponsored-info"),
                    Some(&text.to_variant()),
                );
                submenu.append_item(&item);
            };

            append_info(sponsored_message.sponsor_label());
            append_info(additional_info);

            if submenu.n_items() > 0 {
                let submenu_item =
                    gio::MenuItem::new_submenu(Some(&gettext("_Advertiser Info")), &submenu);
                section.append_item(&submenu_item);
            }
        }

        section.append_item(&append_item(
            &gettext("_Report Sponsored Message"),
            "message-row.report",
            true,
        ));
        section.append_item(&append_item(&gettext("Open"), "message-row.open", true));

        menu.append_section(None, &section);
        menu
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().chat_action_bar.handle_paste_action();
    }

    pub(crate) fn context(&self) -> Option<model::ChatHistoryContext> {
        self.imp().context.borrow().clone()
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.context().map(|context| context.chat())
    }

    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.context().and_then(|context| context.forum_topic())
    }

    pub(crate) fn thread(&self) -> Option<model::MessageThread> {
        self.context().and_then(|context| context.thread())
    }

    fn open_thread(&self, message_id: i64) {
        let Some(context) = self.context() else {
            return;
        };
        let Some(message) = context.chat().message(message_id) else {
            return;
        };
        let root_chat = message.chat_();
        self.emit_by_name::<()>("thread-requested", &[&root_chat.id(), &message.id()]);
    }

    pub(crate) fn connect_thread_requested<F: Fn(&Self, i64, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("thread-requested", true, move |values| {
            let obj = values[0].get().unwrap();
            let chat_id = values[1].get::<i64>().unwrap();
            let message_id = values[2].get::<i64>().unwrap();
            f(&obj, chat_id, message_id);
            None
        })
    }

    pub(crate) fn connect_thread_closed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("thread-closed", true, move |values| {
            let obj = values[0].get().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn connect_topic_deleted<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("topic-deleted", true, move |values| {
            let obj = values[0].get().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn connect_topic_selected<F: Fn(&Self, Option<model::ForumTopic>) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("topic-selected", true, move |values| {
            let obj = values[0].get().unwrap();
            let topic = values[1].get::<Option<model::ForumTopic>>().unwrap();
            f(obj, topic);
            None
        })
    }

    fn setup_signal_groups(&self) {
        let imp = self.imp();

        let context_signal_group = glib::SignalGroup::new::<model::ChatHistoryContext>();
        let weak_obj = self.downgrade();
        context_signal_group.connect_local("state-changed", false, move |_: &[glib::Value]| {
            if let Some(obj) = weak_obj.upgrade() {
                obj.update_unread_count_label();
            }
            None
        });
        imp.context_signal_group.set(context_signal_group).unwrap();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        for property in ["title", "permissions", "is-forum", "view-as-topics"] {
            chat_signal_group.connect_notify_local(
                Some(property),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| {
                        obj.update_unread_count_label();
                        obj.update_topic_header();
                    }
                ),
            );
        }
        imp.chat_signal_group.set(chat_signal_group).unwrap();

        let supergroup_signal_group = glib::SignalGroup::new::<model::Supergroup>();
        supergroup_signal_group.connect_notify_local(
            Some("status"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_topic_actions();
                }
            ),
        );
        imp.supergroup_signal_group
            .set(supergroup_signal_group)
            .unwrap();

        let topic_signal_group = glib::SignalGroup::new::<model::ForumTopic>();
        for property in [
            "name",
            "icon-color",
            "icon-custom-emoji-id",
            "is-closed",
            "is-pinned",
            "is-created-by-me",
        ] {
            topic_signal_group.connect_notify_local(
                Some(property),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| {
                        obj.update_topic_header();
                    }
                ),
            );
        }
        imp.topic_signal_group.set(topic_signal_group).unwrap();
    }

    fn update_unread_count_label(&self) {
        let count = self
            .context()
            .map(|context| context.unread_count())
            .unwrap_or(0);

        let label = &self.imp().unread_count_label;
        if count > 0 {
            label.set_label(&count.to_string());
            label.set_visible(true);
        } else {
            label.set_label("");
            label.set_visible(false);
        }
    }

    fn update_topic_header(&self) {
        let imp = self.imp();

        if self.thread().is_some() {
            imp.title_stack.set_visible_child_name("topic");
            if let Some(root_chat) = self.context().map(|context| context.header_chat()) {
                imp.topic_icon.set_item(Some(root_chat.clone().upcast()));
                imp.topic_title_label.set_label(&gettext("Comments"));

                let subtitle = root_chat.title();
                imp.topic_subtitle_label.set_label(&subtitle);
                imp.topic_subtitle_label.set_visible(!subtitle.is_empty());
            }
        } else if let Some(topic) = self.topic() {
            imp.title_stack.set_visible_child_name("topic");
            imp.topic_icon.set_item(Some(topic.clone().upcast()));
            imp.topic_title_label.set_label(&topic.name());

            let mut subtitle = self.chat().map(|chat| chat.title()).unwrap_or_default();
            if topic.is_closed() {
                subtitle = if subtitle.is_empty() {
                    gettext("Closed")
                } else {
                    crate::i18n::gettext_f("{chat} · Closed", &[("chat", &subtitle)])
                };
            }
            imp.topic_subtitle_label.set_label(&subtitle);
            imp.topic_subtitle_label.set_visible(!subtitle.is_empty());
        } else {
            imp.title_stack.set_visible_child_name("chat");
            imp.topic_icon.set_item(None);
        }

        let has_thread = self.thread().is_some();
        imp.back_button.set_visible(has_thread);
        // In a thread the custom back button returns to the chat first. Hide
        // the header bar's navigation back button so there is only one back
        // button; once the thread is closed, the navigation back button
        // returns to the chat list in compact mode.
        imp.header_bar.set_show_back_button(!has_thread);

        self.update_unread_count_label();
        self.update_topic_actions();
    }

    fn update_topic_actions(&self) {
        let topic = self.topic();
        let has_topic = topic.is_some();
        let can_manage = topic.as_ref().is_some_and(|topic| topic.can_manage());
        let can_pin = topic.as_ref().is_some_and(|topic| topic.can_pin());
        let can_delete = topic.as_ref().is_some_and(|topic| topic.can_delete());
        let is_closed = topic.as_ref().is_some_and(|topic| topic.is_closed());
        let is_pinned = topic.as_ref().is_some_and(|topic| topic.is_pinned());

        self.action_set_enabled("chat-history.edit-topic", has_topic && can_manage);
        self.action_set_enabled(
            "chat-history.close-topic",
            has_topic && can_manage && !is_closed,
        );
        self.action_set_enabled(
            "chat-history.reopen-topic",
            has_topic && can_manage && is_closed,
        );
        self.action_set_enabled("chat-history.pin-topic", has_topic && can_pin && !is_pinned);
        self.action_set_enabled(
            "chat-history.unpin-topic",
            has_topic && can_pin && is_pinned,
        );
        self.action_set_enabled("chat-history.delete-topic", has_topic && can_delete);
        self.action_set_enabled(
            "chat-history.view-as-topics",
            self.context().is_some_and(|context| {
                context.is_chat() && context.chat().is_forum() && !context.chat().view_as_topics()
            }),
        );

        let can_leave = self
            .context()
            .filter(|context| !context.is_thread())
            .is_some_and(|context| match context.chat().chat_type() {
                model::ChatType::BasicGroup(data) => {
                    data.status().0 != tdlib::enums::ChatMemberStatus::Left
                }
                model::ChatType::Supergroup(data) => {
                    data.status().0 != tdlib::enums::ChatMemberStatus::Left
                }
                _ => false,
            });
        self.action_set_enabled("chat-history.leave-chat", can_leave);
    }

    async fn delete_topic(&self) {
        let Some(topic) = self.topic() else {
            return;
        };
        let parent = self.parent_window();
        if !super::forum_topics::confirm_and_delete_topic(parent.as_ref(), &topic).await {
            return;
        }
        self.emit_by_name::<()>("topic-deleted", &[]);
    }

    fn clear_history_model(&self) {
        let imp = self.imp();

        self.reset_search_state();
        self.action_set_enabled("chat-history.search", false);

        if let Some((model, handler)) = imp.gap_handler.borrow_mut().take() {
            if let Some(model) = model.upgrade() {
                model.disconnect(handler);
            }
        }

        let generation = imp.fill_generation.get().wrapping_add(1);
        imp.fill_generation.set(generation);
        imp.is_loading_messages.set(false);
        imp.list_view.set_model(None::<&gtk::NoSelection>);
        imp.model.replace(None);
        imp.jump_stack.borrow_mut().clear();
        self.clear_viewed_message_ids();
    }

    /// Opens or closes the chats of the current context in TDLib. While a
    /// chat is opened in TDLib, no notifications are created for it.
    pub(crate) fn set_chat_open(&self, open: bool) {
        if let Some(context) = self.context() {
            for chat in context.chats() {
                if open {
                    perform_chat_action(&chat, tdlib::functions::open_chat);
                } else {
                    perform_chat_action(&chat, tdlib::functions::close_chat);
                }
            }
        }
    }

    pub(crate) fn set_context(&self, context: Option<&model::ChatHistoryContext>) {
        let old_context = self.context();
        let same_context = match (&old_context, context) {
            (None, None) => true,
            (Some(old), Some(new)) => old.same_target(new),
            _ => false,
        };
        if same_context {
            return;
        }

        let imp = self.imp();
        self.reset_search_state();
        imp.jump_stack.borrow_mut().clear();
        imp.jump_anchor_seen.set(false);

        let old_chats = old_context
            .as_ref()
            .map(model::ChatHistoryContext::chats)
            .unwrap_or_default();
        let new_chats = context
            .map(model::ChatHistoryContext::chats)
            .unwrap_or_default();
        for chat in &old_chats {
            if !new_chats.iter().any(|new_chat| new_chat.id() == chat.id()) {
                perform_chat_action(chat, tdlib::functions::close_chat);
            }
        }
        for chat in &new_chats {
            if !old_chats.iter().any(|old_chat| old_chat.id() == chat.id()) {
                perform_chat_action(chat, tdlib::functions::open_chat);
            }
        }

        imp.context.replace(context.cloned());
        imp.context_signal_group.get().unwrap().set_target(context);

        let header_chat = context.map(|context| context.header_chat());
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(header_chat.as_ref());
        let supergroup = header_chat
            .as_ref()
            .and_then(|chat| chat.chat_type().supergroup().cloned());
        imp.supergroup_signal_group
            .get()
            .unwrap()
            .set_target(supergroup.as_ref());

        let topic = context.and_then(|context| context.forum_topic());
        imp.topic_signal_group
            .get()
            .unwrap()
            .set_target(topic.as_ref());
        let topic_bar_chat = context
            .filter(|context| !context.is_thread())
            .map(|context| context.chat());
        imp.topic_bar.set_chat(topic_bar_chat.as_ref());
        imp.topic_bar.set_selected_topic(topic.as_ref());

        if let Some(context) = context {
            log::debug!(
                "Opening context chat={} (unread_count = {}, anchor = {})",
                context.chat().id(),
                context.unread_count(),
                if context.unread_count() > 0 {
                    context.last_read_inbox_message_id()
                } else {
                    0
                },
            );

            let pending_jump = imp.pending_jump.take();
            let shows_topic_list = context.is_chat() && context.chat().shows_topics();
            if !shows_topic_list {
                let model = if pending_jump.0 == context.chat().id() && pending_jump.1 != 0 {
                    log::debug!(
                        "Opening chat {} at message {}",
                        context.chat().id(),
                        pending_jump.1
                    );
                    model::ChatHistoryModel::new_for_message(context, pending_jump.1)
                } else {
                    model::ChatHistoryModel::new(context)
                };
                self.set_history_model(&model);
            } else {
                if pending_jump.0 == context.chat().id() && pending_jump.1 != 0 {
                    log::debug!(
                        "Cannot jump directly to message {} in forum chat {}; showing topics",
                        pending_jump.1,
                        context.chat().id()
                    );
                }
                self.clear_history_model();
            }
        } else {
            self.clear_history_model();
        }

        self.update_topic_header();
        self.notify("context");
        self.notify("chat");
        self.notify("topic");
        self.notify("thread");
    }

    /// Creates the model shown by the list view, which wraps the chat history
    /// together with the sponsored messages, if needed.
    fn create_list_model(
        &self,
        context: &model::ChatHistoryContext,
        model: &model::ChatHistoryModel,
    ) -> gio::ListModel {
        let chat = context.chat();
        if context.supports_sponsored_messages() {
            let list = gio::ListStore::new::<gio::ListModel>();

            // We need to create a list here so that we can append the sponsored message
            // to the chat history in the GtkListView using a GtkFlattenListModel
            let sponsored_message_list = gio::ListStore::new::<model::SponsoredMessage>();
            self.imp()
                .sponsored_list
                .replace(Some(sponsored_message_list.clone()));
            list.append(&sponsored_message_list);
            self.request_sponsored_message(&chat, &sponsored_message_list);

            list.append(model);

            gtk::FlattenListModel::new(Some(list)).upcast()
        } else {
            self.imp().sponsored_list.replace(None);
            model.clone().upcast()
        }
    }

    /// The number of sponsored messages shown before the chat history in the
    /// list view.
    fn sponsored_message_count(&self) -> u32 {
        let imp = self.imp();

        let Some(selection) = imp.list_view.model() else {
            return 0;
        };
        let Some(no_selection) = selection.downcast_ref::<gtk::NoSelection>() else {
            return 0;
        };
        let Some(flatten_model) = no_selection.model().and_downcast::<gtk::FlattenListModel>()
        else {
            return 0;
        };

        let history_count = imp.model.borrow().as_ref().map_or(0, |m| m.n_items());

        flatten_model.n_items().saturating_sub(history_count)
    }

    /// Positions the viewport of the list view at the anchor of the chat
    /// history model.
    fn position_at_anchor(&self, model: &model::ChatHistoryModel) {
        let imp = self.imp();

        let anchor = model.anchor();
        let anchor_position = model.find_message_position(anchor);

        let Some(mut position) = anchor_position.or_else(|| model.nearest_position(anchor)) else {
            log::warn!("Anchor {anchor} and no loaded messages found in the history");
            return;
        };

        // Show the unread messages below the anchor instead of the anchor itself
        if model.is_unread_anchor() && anchor_position.is_some() {
            let unread_count = self
                .context()
                .map(|context| context.unread_count())
                .unwrap_or_default();
            position = position.saturating_sub(unread_count as u32);
        }

        position += self.sponsored_message_count();

        let adj = imp.list_view.vadjustment().unwrap();

        log::debug!(
            "Scrolling to anchor (anchor = {anchor}, position = {position}, n_items = {}, adj.value = {}, adj.upper = {}, adj.page_size = {})",
            model.n_items(),
            adj.value(),
            adj.upper(),
            adj.page_size(),
        );

        // The `FOCUS` flag makes GTK create the item at the target position
        // right away, even if it is far away from the viewport, and anchors
        // the viewport at it. Without it, `scroll_to` silently does nothing
        // for items that were not allocated yet.
        imp.list_view
            .scroll_to(position, gtk::ListScrollFlags::FOCUS, None);

        log::debug!(
            "Scrolled to anchor (adj.value = {}, adj.upper = {}, adj.page_size = {})",
            adj.value(),
            adj.upper(),
            adj.page_size(),
        );
    }

    /// Installs the prepared chat history model in the list view.
    fn install_history_model(
        &self,
        model: &model::ChatHistoryModel,
        list_view_model: gio::ListModel,
    ) {
        let imp = self.imp();

        log::debug!("Installing history model (n_items = {})", model.n_items());

        if let Some((old_model, handler)) = imp.gap_handler.borrow_mut().take() {
            if let Some(old_model) = old_model.upgrade() {
                old_model.disconnect(handler);
            }
        }

        // The anchor of the new history was not seen in the viewport yet.
        imp.jump_anchor_seen.set(false);

        // Rows of the previous history may still have been mapped while the
        // new one was loading. Discard their message IDs before installing the
        // new model so they are never reported as viewed in its context.
        self.clear_viewed_message_ids();

        let selection = gtk::NoSelection::new(Some(list_view_model));
        imp.list_view.set_model(Some(&selection));

        imp.model.replace(Some(model.clone()));
        self.action_set_enabled("chat-history.search", true);

        let widget = self.clone();
        let handler = model.connect_gap_detected(clone!(
            #[weak(rename_to = obj)]
            widget,
            move |_| {
                obj.maybe_load_more();
            }
        ));
        imp.gap_handler.replace(Some((model.downgrade(), handler)));
    }

    /// Installs the chat history model in the list view and fills it
    /// asynchronously.
    ///
    /// The messages of the new model are loaded and only then installed in
    /// the list view, so that the previously shown history stays visible
    /// until the new one is ready instead of showing an empty list, e.g.
    /// when jumping to another message or switching chats.
    ///
    /// If the model is anchored at the newest message, the history is filled
    /// from the newest end until the viewport can scroll, e.g. when opening
    /// a chat without unread messages or jumping to its newest message.
    /// Otherwise, a window of messages is loaded around the anchor and the
    /// viewport is positioned at it, e.g. when opening a chat with unread
    /// messages or jumping to a specific message.
    fn set_history_model(&self, model: &model::ChatHistoryModel) {
        let imp = self.imp();
        let context = model.context();

        // Claim the loading flag synchronously, so that the scroll handler
        // can't start a concurrent load before the initial fill below had
        // a chance to run.
        imp.is_loading_messages.set(true);
        self.clear_viewed_message_ids();

        // Invalidate any fill that is still in flight, so that it can't
        // install its model over this one.
        let generation = imp.fill_generation.get().wrapping_add(1);
        imp.fill_generation.set(generation);

        let list_view_model = self.create_list_model(&context, model);

        let widget = self.clone();
        let model_weak = model.downgrade();

        utils::spawn(clone!(
            #[strong(rename_to = obj)]
            widget,
            #[strong]
            model_weak,
            async move {
                let imp = obj.imp();

                if imp.fill_generation.get() != generation {
                    log::debug!("Discarding stale chat history fill");
                    return;
                }

                if let Some(model) = model_weak.upgrade() {
                    if model.is_unread_anchor() && !model.at_newest() && model.context().is_thread()
                    {
                        model.validate_thread_anchor().await;
                        if imp.fill_generation.get() != generation {
                            log::debug!("Discarding stale chat history fill");
                            return;
                        }
                    }
                }
                let start_at_newest = model_weak.upgrade().is_some_and(|m| m.at_newest());

                log::debug!(
                    "Filling chat history (anchor = {}, at_newest = {start_at_newest}, is_unread_anchor = {})",
                    model_weak
                        .upgrade()
                        .map(|m| m.anchor())
                        .unwrap_or_default(),
                    model_weak
                        .upgrade()
                        .map(|m| m.is_unread_anchor())
                        .unwrap_or(false),
                );

                let scrollbar = imp.scrolled_window.vscrollbar();
                let mut installed = false;

                if obj.context().is_some() {
                    if let Some(model) = model_weak.upgrade() {
                        // Load the messages before installing the model, so
                        // that the previously shown history stays visible
                        // until the new one is ready and the first paint of
                        // the new view isn't empty.
                        if start_at_newest {
                            log::debug!("Loading initial history messages (local only)");

                            let mut added = 0usize;
                            for _ in 0..MAX_INITIAL_REQUESTS {
                                match model
                                    .load_older_messages(
                                        PAGE_SIZE,
                                        model::FetchMode::LocalOnly,
                                        false,
                                    )
                                    .await
                                {
                                    Ok(model::LoadOutcome::Loaded(n)) => {
                                        added += n;
                                        log::debug!(
                                            "Loaded {n} local initial messages (added = {added}, n_items = {})",
                                            model.n_items(),
                                        );
                                        if added >= INITIAL_MESSAGES {
                                            break;
                                        }
                                    }
                                    Ok(outcome) => {
                                        log::debug!(
                                            "Stopped initial local history load ({outcome:?}, added = {added})"
                                        );
                                        break;
                                    }
                                    Err(model::ChatHistoryError::AlreadyLoading) => {
                                        log::debug!("Initial load already in flight, retrying");
                                        glib::timeout_future(std::time::Duration::from_millis(20))
                                            .await;
                                    }
                                    Err(model::ChatHistoryError::Tdlib(e)) => {
                                        log::warn!("Couldn't load initial history messages: {e:?}");
                                        break;
                                    }
                                }

                                if imp.fill_generation.get() != generation {
                                    log::debug!("Discarding stale chat history fill");
                                    return;
                                }
                            }
                        } else {
                            log::debug!("Loading messages around the anchor (local only)");

                            let outcome =
                                match model.load_around_anchor(model::FetchMode::LocalOnly).await {
                                    // Nothing was appended, so retrying the
                                    // anchored load can't duplicate rows.
                                    Ok(model::LoadOutcome::LocalExhausted) => {
                                        log::debug!(
                                            "Nothing cached around the anchor, loading from remote"
                                        );
                                        model
                                            .load_around_anchor(model::FetchMode::LocalThenRemote)
                                            .await
                                    }
                                    other => other,
                                };

                            match outcome {
                                Ok(outcome) => {
                                    log::debug!(
                                        "Loaded anchor window ({outcome:?}, n_items = {})",
                                        model.n_items(),
                                    );
                                }
                                Err(e) => {
                                    log::warn!("Couldn't load the messages around the anchor: {e}");
                                }
                            }
                        }

                        if imp.fill_generation.get() != generation {
                            log::debug!("Discarding stale chat history fill");
                            return;
                        }

                        scrollbar.set_visible(false);

                        obj.install_history_model(&model, list_view_model);
                        installed = true;

                        let adj = imp.list_view.vadjustment().unwrap();

                        if start_at_newest {
                            // The adjustment still holds the previous
                            // history's values until the next allocation,
                            // so reset it and give the list view a chance
                            // to allocate the new model before setting
                            // sticky, which scrolls down to the newest end.
                            adj.set_value(0.0);

                            glib::timeout_future(std::time::Duration::from_millis(20)).await;

                            if imp.fill_generation.get() != generation {
                                log::debug!("Discarding stale chat history fill");
                                return;
                            }

                            log::debug!(
                                "Setting sticky (adj.value = {}, adj.upper = {}, adj.page_size = {}, n_items = {})",
                                adj.value(),
                                adj.upper(),
                                adj.page_size(),
                                model.n_items(),
                            );
                            obj.set_sticky(true);
                        } else {
                            log::debug!("Anchor window loaded (n_items = {})", model.n_items(),);

                            // Position the viewport at the anchor right away,
                            // so that the first allocation with the new model
                            // already anchors at the target. The list view
                            // only gets its items allocated in the next frame
                            // though, and `scroll_to` may silently do nothing
                            // before that, so also retry in an idle
                            // afterwards.
                            obj.position_at_anchor(&model);

                            glib::idle_add_local_once(clone!(
                                #[weak]
                                obj,
                                #[weak]
                                model,
                                move || {
                                    if obj.imp().model.borrow().as_ref() == Some(&model) {
                                        obj.position_at_anchor(&model);
                                    } else {
                                        log::debug!("Not positioning at anchor, another history was installed");
                                    }
                                }
                            ));

                            obj.set_sticky(false);
                        }
                    }
                }

                if installed {
                    let pending_highlight = imp.pending_highlight.take();
                    if pending_highlight != 0 {
                        obj.highlight_message(pending_highlight);
                    }
                }

                imp.is_loading_messages.set(false);

                if installed {
                    if let Some(model) = model_weak.upgrade() {
                        model.mark_initial_fill_done();
                    }
                }

                log::debug!(
                    "Chat history fill done (n_items = {}), showing scrollbar",
                    model_weak.upgrade().map(|m| m.n_items()).unwrap_or(0),
                );
                scrollbar.set_visible(true);

                if obj.context().is_some() {
                    obj.view_messages();
                    if installed {
                        obj.maybe_load_more();
                    }
                }
            }
        ));
    }

    /// Shows the message with the specified id in the chat history, loading
    /// the messages around it instead of the whole history in between.
    fn jump_to_message(&self, message_id: i64) {
        self.jump_to_message_with_highlight(message_id, false);
    }

    /// Shows the message with the specified id and briefly highlights it, e.g.
    /// after it was selected in chat search.
    fn reveal_message(&self, message_id: i64) {
        self.jump_to_message_with_highlight(message_id, true);
    }

    fn jump_to_message_with_highlight(&self, message_id: i64, highlight: bool) {
        let Some(context) = self.context() else {
            return;
        };

        log::debug!("Jumping to message {message_id}");

        // Remember the position that is being jumped away from, so that the
        // scroll-down button can walk the jump history back.
        let imp = self.imp();
        imp.pending_highlight.set(0);

        if let Some(current_model) = imp.model.borrow().as_ref().cloned() {
            // A history that was re-anchored at an already loaded message
            // keeps its `at_newest` flag, so only treat it as the newest
            // position when it was never re-anchored.
            let position = if current_model.at_newest() && current_model.anchor() == 0 {
                HistoryPosition::Newest
            } else {
                HistoryPosition::Message {
                    id: current_model.anchor(),
                    is_unread_anchor: current_model.is_unread_anchor(),
                }
            };

            imp.jump_stack.borrow_mut().push(position);
            log::debug!(
                "Jump stack pushed (len = {})",
                imp.jump_stack.borrow().len()
            );

            // If the message is already loaded, the history doesn't need to
            // be reloaded around it: re-anchor at it and scroll to it. This
            // avoids a TDLib request, which is important because jumping
            // around frequently can hit Telegram rate limits otherwise.
            if current_model.find_message_position(message_id).is_some() {
                log::debug!("Jumped to an already loaded message");

                imp.jump_anchor_seen.set(false);
                current_model.set_anchor(message_id, false);
                self.position_at_anchor(&current_model);
                if highlight {
                    self.highlight_message(message_id);
                }
                return;
            }
        }

        if highlight {
            imp.pending_highlight.set(message_id);
        }

        let model = model::ChatHistoryModel::new_for_message(&context, message_id);

        self.set_history_model(&model);
    }

    /// Opens a link to a Telegram chat or message in the client, or falls
    /// back to the default URI handler for other links.
    pub(crate) fn open_telegram_link(&self, url: &str) {
        let Some(chat) = self.chat() else {
            utils::open_uri(url);
            return;
        };
        let session = chat.session_();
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
                            log::debug!("Failed to resolve Telegram link: {e:?}");
                            utils::open_uri(&url);
                            return;
                        }
                    };

                match link_type {
                    tdlib::enums::InternalLinkType::Message(_) => {
                        let info =
                            match tdlib::functions::get_message_link_info(url.clone(), client_id)
                                .await
                            {
                                Ok(tdlib::enums::MessageLinkInfo::MessageLinkInfo(info)) => info,
                                Err(e) => {
                                    log::debug!("Failed to resolve Telegram message link: {e:?}");
                                    utils::open_uri(&url);
                                    return;
                                }
                            };

                        if info.chat_id == 0 {
                            utils::open_uri(&url);
                            return;
                        }

                        if let Some(message) = info.message {
                            obj.jump_to_message_in_chat(info.chat_id, message.id);
                            return;
                        }

                        obj.open_chat_in_chat_history(&session, info.chat_id, &url)
                            .await;
                    }
                    tdlib::enums::InternalLinkType::PublicChat(data) => {
                        match tdlib::functions::search_public_chat(data.chat_username, client_id)
                            .await
                        {
                            Ok(tdlib::enums::Chat::Chat(chat)) => {
                                obj.open_chat_in_chat_history(&session, chat.id, &url).await;
                            }
                            Err(e) => {
                                log::debug!("Failed to resolve public chat link: {e:?}");
                                utils::open_uri(&url);
                            }
                        }
                    }
                    _ => utils::open_uri(&url),
                }
            }
        ));
    }

    async fn open_chat_in_chat_history(
        &self,
        session: &model::ClientStateSession,
        chat_id: i64,
        url: &str,
    ) {
        if session.try_chat(chat_id).is_none() {
            let client_id = session.client_().id();
            if let Err(e) = tdlib::functions::get_chat(chat_id, client_id).await {
                log::warn!("Failed to download chat {chat_id}: {e:?}");
                utils::open_uri(url);
                return;
            }
        }

        let Some(chat) = session.wait_for_chat(chat_id).await else {
            log::warn!("Chat {chat_id} is still not known after downloading it");
            utils::open_uri(url);
            return;
        };

        if self.chat().as_ref() == Some(&chat) {
            return;
        }
        if self.thread().is_some_and(|thread| {
            thread
                .root_chat()
                .is_some_and(|root_chat| root_chat.id() == chat.id())
        }) {
            self.emit_by_name::<()>("thread-closed", &[]);
            return;
        }

        let session_ui = utils::ancestor::<_, ui::Session>(self);
        session_ui.select_chat(chat.id());
    }

    /// Shows the message with the specified id of the chat with the specified
    /// id, selecting that chat if needed.
    pub(crate) fn jump_to_message_in_chat(&self, chat_id: i64, message_id: i64) {
        let Some(current_chat) = self.chat() else {
            return;
        };

        let session = current_chat.session_();

        if let Some(chat) = session.try_chat(chat_id) {
            self.jump_to_message_in_chat_now(&chat, message_id);
            return;
        }

        // The chat wasn't downloaded by TDLib yet, e.g. a public channel the
        // user isn't a member of. Download it: TDLib guarantees that the
        // `updateNewChat` for this chat is processed before `getChat` returns.
        let client_id = session.client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                if let Err(e) = tdlib::functions::get_chat(chat_id, client_id).await {
                    log::warn!("Failed to download chat {chat_id}: {:?}", e);
                    utils::show_toast(&obj, gettext("Can't open the chat of the replied message"));
                    return;
                }

                match session.wait_for_chat(chat_id).await {
                    Some(chat) => obj.jump_to_message_in_chat_now(&chat, message_id),
                    None => log::warn!("Chat {chat_id} is still not known after downloading it"),
                }
            }
        ));
    }

    /// Shows the message with the specified id of the specified chat,
    /// selecting the chat if needed.
    fn jump_to_message_in_chat_now(&self, chat: &model::Chat, message_id: i64) {
        if self.chat().as_ref() == Some(chat) {
            self.jump_to_message(message_id);
            return;
        }

        let imp = self.imp();

        // The chat is about to be switched. Ask the context switch to open
        // the history at the message instead of at its default position.
        imp.pending_jump.set((chat.id(), message_id));

        if self.thread().is_some_and(|thread| {
            thread
                .root_chat()
                .is_some_and(|root_chat| root_chat.id() == chat.id())
        }) {
            self.emit_by_name::<()>("thread-closed", &[]);
            return;
        }

        let session = utils::ancestor::<_, ui::Session>(self);
        session.select_chat(chat.id());
    }

    pub(crate) fn sticky(&self) -> bool {
        self.imp().sticky.get()
    }

    fn set_sticky(&self, sticky: bool) {
        if self.sticky() == sticky {
            return;
        }

        self.imp().sticky.set(sticky);
        self.notify("sticky");
    }

    fn scroll_down(&self) {
        let imp = self.imp();

        imp.is_auto_scrolling.set(true);

        imp.scrolled_window
            .emit_by_name::<bool>("scroll-child", &[&gtk::ScrollType::End, &false]);
    }

    /// Handles the scroll-down button press.
    ///
    /// Walks the jump history back: each press restores the position that the
    /// last jump was made from, until the history is exhausted. When it is
    /// empty, goes to the end of the conversation: re-opens the history at the
    /// newest message if the newest messages are not loaded anymore, e.g.
    /// after jumping to an old message. Otherwise, plain scrolling to the
    /// bottom is used.
    fn handle_scroll_down(&self) {
        let imp = self.imp();

        let position = imp.jump_stack.borrow_mut().pop();
        if let Some(position) = position {
            log::debug!("Restoring jump history position: {position:?}");

            self.restore_jump_position(position);
            return;
        }

        let Some(model) = imp.model.borrow().as_ref().cloned() else {
            self.scroll_down();
            return;
        };

        if !model.at_newest() {
            self.go_to_newest();
        } else {
            self.scroll_down();
        }
    }

    /// Loads messages when the viewport is near an edge that may have more
    /// messages, and schedules itself again after a successful page.
    fn maybe_load_more(&self) {
        let imp = self.imp();

        if imp.is_loading_messages.get() {
            return;
        }

        let Some(model) = imp.model.borrow().clone() else {
            return;
        };

        let adj = imp.list_view.vadjustment().unwrap();

        // In both flows the oldest loaded message is at the top and the
        // newest at the bottom: a small value means that the oldest loaded
        // message is visible, while a value close to the upper limit means
        // that the newest loaded message is visible.
        let near_oldest =
            adj.value() < adj.page_size() * 2.0 || adj.upper() <= adj.page_size() * 2.0;
        let near_newest = adj.value() + adj.page_size() * 2.0 >= adj.upper();

        let older = near_oldest && !model.reached_oldest();
        let newer = !older && near_newest && !model.at_newest();

        log::debug!(
            "maybe_load_more: near_oldest = {near_oldest} (load = {older}), near_newest = {near_newest} (load = {newer}), at_newest = {}, reached_oldest = {}, adj.value = {}, adj.upper = {}, adj.page_size = {}",
            model.at_newest(),
            model.reached_oldest(),
            adj.value(),
            adj.upper(),
            adj.page_size(),
        );

        if !older && !newer {
            return;
        }

        imp.is_loading_messages.set(true);

        let widget = self.clone();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            widget,
            #[weak]
            model,
            async move {
                let result = if older {
                    log::debug!("Loading older messages (limit = {PAGE_SIZE})");
                    model
                        .load_older_messages(PAGE_SIZE, model::FetchMode::LocalThenRemote, true)
                        .await
                } else {
                    log::debug!("Loading newer messages (limit = {PAGE_SIZE})");
                    model
                        .load_newer_messages(PAGE_SIZE, model::FetchMode::LocalThenRemote, true)
                        .await
                };

                obj.imp().is_loading_messages.set(false);

                match result {
                    Ok(model::LoadOutcome::Loaded(_)) | Ok(model::LoadOutcome::End) => {
                        let model_weak = model.downgrade();
                        glib::idle_add_local_once(clone!(
                            #[weak]
                            obj,
                            move || {
                                let current = obj.imp().model.borrow().clone();
                                if obj.context().is_some()
                                    && current.is_some()
                                    && current == model_weak.upgrade()
                                {
                                    obj.maybe_load_more();
                                }
                            }
                        ));
                    }
                    Ok(model::LoadOutcome::LocalExhausted) => {}
                    Err(model::ChatHistoryError::AlreadyLoading) => {
                        log::debug!("Load already in flight");
                    }
                    Err(model::ChatHistoryError::Tdlib(e)) => {
                        log::warn!("Couldn't load more chat messages: {:?}", e);
                    }
                }
            }
        ));
    }

    /// Re-opens the history at the position stored in the jump history.
    fn restore_jump_position(&self, position: HistoryPosition) {
        let Some(context) = self.context() else {
            return;
        };

        // If the position is a message that is already loaded and not an
        // unread anchor, the history doesn't need to be reloaded around it:
        // re-anchor at it and scroll to it. This avoids a TDLib request,
        // which is important because Telegram rate limits those requests
        // when they are issued frequently.
        if let HistoryPosition::Message {
            id,
            is_unread_anchor: false,
        } = &position
        {
            if let Some(current_model) = self.imp().model.borrow().as_ref().cloned() {
                if current_model.find_message_position(*id).is_some() {
                    log::debug!("Restored a position in the already loaded history");

                    self.imp().jump_anchor_seen.set(false);
                    current_model.set_anchor(*id, false);
                    self.position_at_anchor(&current_model);
                    return;
                }
            }
        }

        let model = match position {
            HistoryPosition::Newest => model::ChatHistoryModel::new_at_newest(&context),
            HistoryPosition::Message {
                id,
                is_unread_anchor,
            } => model::ChatHistoryModel::new_anchored(&context, id, is_unread_anchor),
        };

        self.set_history_model(&model);
    }

    /// Re-opens the history at the newest message of the chat, discarding
    /// the currently loaded window. Used when the newest messages are not
    /// loaded anymore, e.g. after jumping to an old message.
    fn go_to_newest(&self) {
        let Some(context) = self.context() else {
            return;
        };

        let model = model::ChatHistoryModel::new_at_newest(&context);

        self.set_history_model(&model);
    }

    /// Schedules a flush of the viewed messages with a short delay, so that
    /// at most one `viewMessages` request is sent per delay interval.
    pub(crate) fn schedule_view_messages(&self) {
        let imp = self.imp();

        if imp.view_messages_scheduled.get() {
            return;
        }
        imp.view_messages_scheduled.set(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                glib::timeout_future(std::time::Duration::from_millis(VIEW_MESSAGES_DELAY_MS))
                    .await;

                obj.imp().view_messages_scheduled.set(false);
                obj.view_messages();
            }
        ));
    }

    pub(crate) fn view_messages(&self) {
        let imp = self.imp();

        // The previously shown history may belong to another context while
        // the new model is still loading.
        if imp.is_loading_messages.get() {
            return;
        }

        if imp.viewed_message_ids_changed.get() {
            imp.viewed_message_ids_changed.set(false);

            let Some(context) = self.context() else {
                return;
            };
            let chat = context.chat();
            let chat_id = chat.id();
            let client_id = chat.session_().client_().id();
            let source = context.view_messages_source();
            let is_forum = chat.is_forum();
            let viewed_message_ids =
                Vec::from_iter(imp.viewed_message_ids.borrow().iter().copied());

            log::debug!(
                "Reporting {count} viewed messages to TDLib (chat_id = {chat_id}, source = {source:?})",
                count = viewed_message_ids.len(),
            );

            // TDLib requires all messages in a single viewMessages request to
            // belong to the same forum topic. In "View as Messages" mode the
            // history contains messages from several topics, so split them.
            let message_id_groups: Vec<Vec<i64>> = if is_forum {
                let mut groups_by_topic: HashMap<i32, Vec<i64>> = HashMap::new();
                let mut groups = Vec::new();
                for message_id in viewed_message_ids {
                    if let Some(topic_id) =
                        chat.message(message_id).map(|message| message.topic_id())
                    {
                        groups_by_topic
                            .entry(topic_id)
                            .or_default()
                            .push(message_id);
                    } else {
                        // The topic of a message that isn't cached is unknown.
                        // Send it on its own so it can't be mixed with another
                        // topic.
                        groups.push(vec![message_id]);
                    }
                }
                groups.extend(groups_by_topic.into_values());
                groups
            } else {
                vec![viewed_message_ids]
            };

            utils::spawn(async move {
                for message_ids in message_id_groups {
                    if let Err(err) = tdlib::functions::view_messages(
                        chat_id,
                        message_ids,
                        source.clone(),
                        true,
                        client_id,
                    )
                    .await
                    {
                        log::warn!(
                            "Failed to report viewed messages to TDLib (chat_id = {chat_id}): {err:?}"
                        );
                    }
                }
            });
        }
    }
}

fn perform_chat_action<F, Fut>(chat: &model::Chat, op: F)
where
    F: Fn(i64, i32) -> Fut + 'static,
    Fut: Future<Output = Result<(), tdlib::types::Error>>,
{
    utils::spawn(clone!(
        #[weak]
        chat,
        async move {
            op(chat.id(), chat.session_().client_().id()).await.unwrap();
        }
    ));
}
