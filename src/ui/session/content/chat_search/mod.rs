mod row;

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::CompositeTemplate;

pub(crate) use self::row::ChatSearchResultRow;
use crate::model;
use crate::types::MessageId;
use crate::utils;

/// The number of messages requested per search page.
const PAGE_SIZE: i32 = 30;

/// The distance from the bottom, in pixels, at which the next page is loaded.
const LOAD_MORE_THRESHOLD: f64 = 300.0;

/// The search results state handed over to the chat history when a result is
/// selected, so that the search can continue as an in-chat navigation bar.
pub(crate) struct ChatSearchNavigationSnapshot {
    pub(crate) query: String,
    pub(crate) message_ids: Vec<MessageId>,
    pub(crate) current_index: usize,
    pub(crate) next_cursor: Option<String>,
    pub(crate) total_count: i32,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/chat_search/mod.ui")]
    pub(crate) struct ChatSearchResults {
        pub(super) context: RefCell<Option<model::ChatHistoryContext>>,
        /// Incremented whenever a new search starts or the results are reset,
        /// so that results of superseded requests are discarded.
        pub(super) generation: Cell<u64>,
        pub(super) current_query: RefCell<String>,
        pub(super) next_cursor: RefCell<Option<String>>,
        pub(super) loading_more: Cell<bool>,
        pub(super) result_ids: RefCell<HashSet<MessageId>>,
        pub(super) result_order: RefCell<Vec<MessageId>>,
        pub(super) total_count: Cell<i32>,
        pub(super) has_results: Cell<bool>,
        pub(super) loading: Cell<bool>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) initial_status: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) list_box: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub(super) load_more_spinner: TemplateChild<gtk::Spinner>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatSearchResults {
        const NAME: &'static str = "PaplChatSearchResults";
        type Type = super::ChatSearchResults;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("chatsearchresults");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatSearchResults {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("message-activated")
                        .param_types([i64::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("results-changed")
                        .param_types([bool::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("loading-changed")
                        .param_types([bool::static_type()])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup();
        }
    }

    impl WidgetImpl for ChatSearchResults {}
    impl BinImpl for ChatSearchResults {}
}

glib::wrapper! {
    pub(crate) struct ChatSearchResults(ObjectSubclass<imp::ChatSearchResults>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChatSearchResults {
    pub(crate) fn connect_message_activated<F>(&self, f: F) -> glib::SignalHandlerId
    where
        F: Fn(&Self, MessageId) + 'static,
    {
        self.connect_local("message-activated", true, move |values| {
            let obj = values[0].get().unwrap();
            let message_id = values[1].get::<i64>().unwrap();
            f(obj, message_id);
            None
        })
    }

    pub(crate) fn connect_results_changed<F>(&self, f: F) -> glib::SignalHandlerId
    where
        F: Fn(&Self, bool) + 'static,
    {
        self.connect_local("results-changed", true, move |values| {
            let obj = values[0].get().unwrap();
            let has_results = values[1].get::<bool>().unwrap();
            f(obj, has_results);
            None
        })
    }

    fn set_has_results(&self, has_results: bool) {
        let imp = self.imp();
        if imp.has_results.replace(has_results) == has_results {
            return;
        }
        self.emit_by_name::<()>("results-changed", &[&has_results]);
    }

    pub(crate) fn connect_loading_changed<F>(&self, f: F) -> glib::SignalHandlerId
    where
        F: Fn(&Self, bool) + 'static,
    {
        self.connect_local("loading-changed", true, move |values| {
            let obj = values[0].get().unwrap();
            let loading = values[1].get::<bool>().unwrap();
            f(obj, loading);
            None
        })
    }

    fn set_loading(&self, loading: bool) {
        let imp = self.imp();
        if imp.loading.replace(loading) == loading {
            return;
        }
        self.emit_by_name::<()>("loading-changed", &[&loading]);
    }

    /// Sets the context to search in and clears previous results.
    pub(crate) fn set_context(&self, context: &model::ChatHistoryContext) {
        let imp = self.imp();
        imp.context.replace(Some(context.clone()));

        if context.is_thread() {
            imp.initial_status
                .set_description(Some(&gettext("Search all messages in this discussion.")));
        } else if context.forum_topic().is_some() {
            imp.initial_status
                .set_description(Some(&gettext("Search all messages in this topic.")));
        } else {
            imp.initial_status
                .set_description(Some(&gettext("Search all messages in this chat.")));
        }

        self.reset();
    }

    /// Clears results and ongoing requests, showing the initial state.
    pub(crate) fn reset(&self) {
        let imp = self.imp();
        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        imp.current_query.replace(String::new());
        imp.next_cursor.replace(None);
        imp.loading_more.set(false);
        imp.load_more_spinner.set_visible(false);
        imp.result_ids.borrow_mut().clear();
        imp.result_order.borrow_mut().clear();
        imp.list_box.remove_all();
        imp.scrolled_window.vadjustment().set_value(0.0);
        imp.stack.set_visible_child_name("initial");
        self.set_loading(false);
        self.set_has_results(false);
    }

    /// Starts searching for the given query. An empty query shows the initial
    /// state.
    pub(crate) fn start_query(&self, query: &str) {
        let query = query.trim();
        if query.is_empty() {
            let imp = self.imp();
            if !imp.current_query.borrow().is_empty()
                || imp.stack.visible_child_name().as_deref() != Some("initial")
            {
                self.reset();
            }
            return;
        }

        let imp = self.imp();
        if query == imp.current_query.borrow().as_str() {
            return;
        }

        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        imp.current_query.replace(query.to_string());
        imp.next_cursor.replace(None);
        imp.total_count.set(0);
        imp.loading_more.set(false);
        imp.load_more_spinner.set_visible(false);
        imp.result_ids.borrow_mut().clear();
        imp.result_order.borrow_mut().clear();
        imp.list_box.remove_all();
        imp.scrolled_window.vadjustment().set_value(0.0);
        imp.stack.set_visible_child_name("loading");
        self.set_has_results(false);
        self.set_loading(true);

        self.request_page(None, query.to_string(), false);
    }

    /// Returns the current results state with the given message selected.
    pub(crate) fn navigation_snapshot(
        &self,
        message_id: MessageId,
    ) -> Option<ChatSearchNavigationSnapshot> {
        let imp = self.imp();
        let message_ids = imp.result_order.borrow();
        let current_index = message_ids.iter().position(|&id| id == message_id)?;

        Some(ChatSearchNavigationSnapshot {
            query: imp.current_query.borrow().clone(),
            message_ids: message_ids.clone(),
            current_index,
            next_cursor: imp.next_cursor.borrow().clone(),
            total_count: imp.total_count.get(),
        })
    }

    fn setup(&self) {
        let imp = self.imp();

        imp.list_box.connect_row_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, row| {
                let Some(child) = row
                    .child()
                    .and_then(|w| w.downcast::<ChatSearchResultRow>().ok())
                else {
                    return;
                };

                let message_id = child.message().id();
                obj.emit_by_name::<()>("message-activated", &[&message_id]);
            }
        ));

        imp.scrolled_window
            .vadjustment()
            .connect_value_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |adj| {
                    if adj.value() + adj.page_size() >= adj.upper() - LOAD_MORE_THRESHOLD {
                        obj.load_more();
                    }
                }
            ));
    }

    fn load_more(&self) {
        let imp = self.imp();
        if imp.stack.visible_child_name().as_deref() != Some("results")
            || imp.loading_more.get()
            || imp.current_query.borrow().is_empty()
        {
            return;
        }

        let Some(cursor) = imp.next_cursor.borrow().clone() else {
            return;
        };

        let query = imp.current_query.borrow().clone();
        self.request_page(Some(cursor), query, true);
    }

    fn request_page(&self, from_cursor: Option<String>, query: String, append: bool) {
        let imp = self.imp();
        let Some(context) = imp.context.borrow().clone() else {
            return;
        };
        let generation = imp.generation.get();

        if append {
            imp.loading_more.set(true);
            imp.load_more_spinner.set_visible(true);
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = context
                    .search_messages(&query, from_cursor.as_deref(), PAGE_SIZE)
                    .await;

                let imp = obj.imp();
                if imp.generation.get() != generation {
                    return;
                }

                if !append {
                    obj.set_loading(false);
                }

                if append {
                    imp.loading_more.set(false);
                    imp.load_more_spinner.set_visible(false);
                }

                match result {
                    Ok(page) => obj.apply_page(page, &query, append),
                    Err(error) => {
                        log::warn!("Failed to search messages: {error:?}");
                        if append {
                            utils::show_toast(&obj, gettext("Couldn't load more messages"));
                        } else {
                            obj.reset();
                            utils::show_toast(&obj, gettext("Couldn't search messages"));
                        }
                    }
                }
            }
        ));
    }

    fn apply_page(&self, page: model::MessageSearchPage, query: &str, append: bool) {
        let imp = self.imp();
        let mut added = false;

        for message in page.messages {
            let message_id = message.id();
            if !imp.result_ids.borrow_mut().insert(message_id) {
                continue;
            }

            imp.result_order.borrow_mut().push(message_id);
            let row = ChatSearchResultRow::new(&message, query);
            imp.list_box.append(&row);
            added = true;
        }

        imp.next_cursor.replace(page.next_cursor);
        if page.total_count > 0 || imp.total_count.get() == 0 {
            imp.total_count.set(page.total_count);
        }

        if !append {
            if added {
                imp.stack.set_visible_child_name("results");
                imp.scrolled_window.vadjustment().set_value(0.0);
                self.set_has_results(true);
            } else {
                imp.stack.set_visible_child_name("initial");
                self.set_has_results(false);
            }
        }

        if added {
            // TDLib may return fewer messages than requested. If the results
            // don't fill the dropdown, scrolling alone can't request the next
            // page, so fill it proactively.
            glib::idle_add_local_once(clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    let adj = obj.imp().scrolled_window.vadjustment();
                    if adj.value() + adj.page_size() >= adj.upper() - LOAD_MORE_THRESHOLD {
                        obj.load_more();
                    }
                }
            ));
        }
    }
}
