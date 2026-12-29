use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;
use gtk::CompositeTemplate;

use super::BoxedChatIds;
use crate::model;
use crate::types::ChatId;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/chat_folder/chat_picker.ui")]
    pub(crate) struct ChatFolderChatPicker {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) selected_chat_ids: RefCell<HashSet<ChatId>>,
        pub(super) rows: RefCell<Vec<(ChatId, adw::ActionRow, gtk::Image)>>,
        pub(super) search_generation: Cell<u32>,
        #[template_child]
        pub(super) search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) list_box: TemplateChild<gtk::ListBox>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatFolderChatPicker {
        const NAME: &'static str = "PaplChatFolderChatPicker";
        type Type = super::ChatFolderChatPicker;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatFolderChatPicker {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("done")
                    .param_types([BoxedChatIds::static_type()])
                    .build()]
            })
        }

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for ChatFolderChatPicker {}

    #[gtk::template_callbacks]
    impl ChatFolderChatPicker {
        #[template_callback]
        fn on_search_changed(&self) {
            self.obj().start_search();
        }

        #[template_callback]
        fn on_row_activated(&self, row: &gtk::ListBoxRow) {
            let index = row.index();
            if index < 0 {
                return;
            }

            let chat_id = {
                let rows = self.rows.borrow();
                let Some((chat_id, _, _)) = rows.get(index as usize) else {
                    return;
                };
                *chat_id
            };

            let now_selected = {
                let mut selected = self.selected_chat_ids.borrow_mut();
                if selected.remove(&chat_id) {
                    false
                } else {
                    selected.insert(chat_id);
                    true
                }
            };

            if let Some((_, _, checkmark)) = self.rows.borrow().get(index as usize) {
                checkmark.set_visible(now_selected);
            }
        }

        #[template_callback]
        fn on_done_clicked(&self) {
            let ids: Vec<ChatId> = self.selected_chat_ids.borrow().iter().copied().collect();
            self.obj().emit_by_name::<()>("done", &[&BoxedChatIds(ids)]);
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatFolderChatPicker(ObjectSubclass<imp::ChatFolderChatPicker>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChatFolderChatPicker {
    pub(crate) fn new(session: &model::ClientStateSession, selected_chat_ids: &[ChatId]) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().session.set(Some(session));
        obj.imp()
            .selected_chat_ids
            .borrow_mut()
            .extend(selected_chat_ids.iter().copied());
        obj.start_search();
        obj
    }

    pub(crate) fn connect_done<F: Fn(&Self, &BoxedChatIds) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("done", true, move |values| {
            let obj = values[0].get().unwrap();
            let ids = values[1].get::<BoxedChatIds>().unwrap();
            f(obj, &ids);
            None
        })
    }

    fn start_search(&self) {
        let imp = self.imp();
        let generation = imp.search_generation.get().wrapping_add(1);
        imp.search_generation.set(generation);

        let query = imp.search_entry.text().to_string();
        let Some(session) = imp.session.upgrade() else {
            return;
        };

        if imp.rows.borrow().is_empty() {
            imp.stack.set_visible_child_name("loading");
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                const MAX_RESULTS: usize = 50;

                let client_id = session.client_().id();
                let mut chat_ids: Vec<ChatId> = Vec::new();

                if query.is_empty() {
                    chat_ids = session
                        .chats()
                        .into_iter()
                        .take(MAX_RESULTS)
                        .map(|chat| chat.id())
                        .collect();
                } else {
                    match tdlib::functions::search_chats(
                        query.clone(),
                        MAX_RESULTS as i32,
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::Chats::Chats(data)) => chat_ids.extend(data.chat_ids),
                        Err(e) => log::warn!("Error searching chats: {:?}", e),
                    }

                    if chat_ids.len() < MAX_RESULTS {
                        match tdlib::functions::search_chats_on_server(
                            query.clone(),
                            (MAX_RESULTS - chat_ids.len()) as i32,
                            client_id,
                        )
                        .await
                        {
                            Ok(tdlib::enums::Chats::Chats(data)) => {
                                for id in data.chat_ids {
                                    if !chat_ids.contains(&id) {
                                        chat_ids.push(id);
                                    }
                                }
                            }
                            Err(e) => log::warn!("Error searching chats on server: {:?}", e),
                        }
                    }

                    // Also include known chats whose titles match, so the picker
                    // remains usable even when TDLib returns chats not yet loaded.
                    let query = query.to_lowercase();
                    for chat in session.chats() {
                        if chat_ids.len() >= MAX_RESULTS {
                            break;
                        }
                        if chat.title().to_lowercase().contains(&query)
                            && !chat_ids.contains(&chat.id())
                        {
                            chat_ids.push(chat.id());
                        }
                    }
                }

                if obj.imp().search_generation.get() != generation {
                    return;
                }

                obj.populate_rows(&session, &chat_ids);
            }
        ));
    }

    fn populate_rows(&self, session: &model::ClientStateSession, chat_ids: &[ChatId]) {
        let imp = self.imp();
        imp.list_box.remove_all();
        imp.rows.borrow_mut().clear();

        let selected = imp.selected_chat_ids.borrow();
        let mut rows = imp.rows.borrow_mut();

        for chat_id in chat_ids {
            let Some(chat) = session.try_chat(*chat_id) else {
                continue;
            };

            let row = adw::ActionRow::builder()
                .title(chat.title())
                .activatable(true)
                .build();

            let avatar: ui::Avatar = glib::Object::builder()
                .property("item", &chat)
                .property("size", 32)
                .build();
            row.add_prefix(&avatar);

            let checkmark = gtk::Image::builder()
                .icon_name("object-select-symbolic")
                .visible(selected.contains(chat_id))
                .build();
            checkmark.add_css_class("accent");
            row.add_suffix(&checkmark);

            imp.list_box.append(&row);
            rows.push((*chat_id, row, checkmark));
        }

        if rows.is_empty() {
            imp.stack.set_visible_child_name("empty");
        } else {
            imp.stack.set_visible_child_name("results");
        }
    }
}
