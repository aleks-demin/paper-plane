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

use super::BoxedChatIds;
use crate::i18n::gettext_f;
use crate::model;
use crate::types::ChatId;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/chat_folder/dialog.ui")]
    pub(crate) struct ChatFolderDialog {
        pub(super) session: OnceCell<model::ClientStateSession>,
        pub(super) folder: RefCell<Option<model::ChatFolder>>,
        pub(super) base_rules: RefCell<Option<tdlib::types::ChatFolder>>,
        pub(super) icon: RefCell<Option<String>>,
        pub(super) included_chat_ids: RefCell<Vec<ChatId>>,
        pub(super) excluded_chat_ids: RefCell<Vec<ChatId>>,
        pub(super) saving: Cell<bool>,
        pub(super) load_generation: Cell<u32>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub(super) editor_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub(super) save_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) name_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) icon_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) included_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) excluded_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) contacts_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) non_contacts_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) bots_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) groups_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) channels_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) muted_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) read_switch: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) archived_switch: TemplateChild<adw::SwitchRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatFolderDialog {
        const NAME: &'static str = "PaplChatFolderDialog";
        type Type = super::ChatFolderDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatFolderDialog {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::ClientStateSession>("session")
                        .construct_only()
                        .build(),
                    glib::ParamSpecObject::builder::<model::ChatFolder>("folder")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "session" => self.session.set(value.get().unwrap()).unwrap(),
                "folder" => {
                    let folder = value.get::<Option<model::ChatFolder>>().unwrap();
                    self.folder.replace(folder);
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "session" => self.obj().session().to_value(),
                "folder" => self.obj().folder().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().load();
        }
    }

    impl WidgetImpl for ChatFolderDialog {}
    impl AdwDialogImpl for ChatFolderDialog {}

    #[gtk::template_callbacks]
    impl ChatFolderDialog {
        #[template_callback]
        fn on_cancel_clicked(&self) {
            self.obj().close();
        }

        #[template_callback]
        fn on_save_clicked(&self) {
            self.obj().save();
        }

        #[template_callback]
        fn on_retry_clicked(&self) {
            self.obj().load();
        }

        #[template_callback]
        fn on_name_changed(&self) {
            self.obj().update_save_button();
        }

        #[template_callback]
        fn on_icon_row_activated(&self) {
            self.obj().open_icon_picker();
        }

        #[template_callback]
        fn on_included_row_activated(&self) {
            self.obj().open_chat_picker(false);
        }

        #[template_callback]
        fn on_excluded_row_activated(&self) {
            self.obj().open_chat_picker(true);
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatFolderDialog(ObjectSubclass<imp::ChatFolderDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChatFolderDialog {
    pub(crate) fn new(
        session: &model::ClientStateSession,
        folder: Option<&model::ChatFolder>,
    ) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("folder", folder)
            .build()
    }

    fn session(&self) -> model::ClientStateSession {
        self.imp().session.get().unwrap().clone()
    }

    pub(crate) fn folder(&self) -> Option<model::ChatFolder> {
        self.imp().folder.borrow().clone()
    }

    fn load(&self) {
        let imp = self.imp();
        let generation = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(generation);
        imp.stack.set_visible_child_name("loading");

        let title = self
            .folder()
            .map(|folder| gettext_f("Edit “{name}”", &[("name", &folder.title())]))
            .unwrap_or_else(|| gettext("New Folder"));
        imp.editor_page.set_title(&title);
        self.set_title(&title);

        let folder = self.folder();
        let session = self.session();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = match folder {
                    Some(folder) => folder.fetch_rules().await,
                    None => Ok(tdlib::types::ChatFolder {
                        color_id: -1,
                        ..Default::default()
                    }),
                };

                if obj.imp().load_generation.get() != generation {
                    return;
                }

                match result {
                    Ok(rules) => {
                        let _ = session;
                        obj.apply_rules(rules);
                    }
                    Err(e) => {
                        log::warn!("Failed to load chat folder: {:?}", e);
                        obj.imp().stack.set_visible_child_name("error");
                        obj.update_save_button();
                    }
                }
            }
        ));
    }

    fn apply_rules(&self, rules: tdlib::types::ChatFolder) {
        let imp = self.imp();

        imp.name_row.set_text(&rules.name.text.text);
        *imp.icon.borrow_mut() = rules.icon.as_ref().map(|icon| icon.name.clone());
        *imp.included_chat_ids.borrow_mut() = rules.included_chat_ids.clone();
        *imp.excluded_chat_ids.borrow_mut() = rules.excluded_chat_ids.clone();

        imp.contacts_switch.set_active(rules.include_contacts);
        imp.non_contacts_switch
            .set_active(rules.include_non_contacts);
        imp.bots_switch.set_active(rules.include_bots);
        imp.groups_switch.set_active(rules.include_groups);
        imp.channels_switch.set_active(rules.include_channels);
        imp.muted_switch.set_active(rules.exclude_muted);
        imp.read_switch.set_active(rules.exclude_read);
        imp.archived_switch.set_active(rules.exclude_archived);

        *imp.base_rules.borrow_mut() = Some(rules);

        self.update_icon_row();
        self.update_chat_rows();
        imp.stack.set_visible_child_name("form");
        self.update_save_button();
    }

    fn update_save_button(&self) {
        let imp = self.imp();
        let title = imp.name_row.text();
        let title = title.trim();
        let valid = !title.is_empty()
            && title.chars().count() <= 12
            && imp.base_rules.borrow().is_some()
            && !imp.saving.get()
            && imp.stack.visible_child_name().as_deref() == Some("form");

        imp.save_button.set_sensitive(valid);
    }

    fn update_icon_row(&self) {
        let subtitle = self
            .imp()
            .icon
            .borrow()
            .clone()
            .map(|icon| gettext(icon.as_str()))
            .unwrap_or_else(|| gettext("Default"));
        self.imp().icon_row.set_subtitle(&subtitle);
    }

    fn update_chat_rows(&self) {
        let imp = self.imp();
        let included = imp.included_chat_ids.borrow().len();
        let excluded = imp.excluded_chat_ids.borrow().len();

        imp.included_row.set_subtitle(&chat_count_text(included));
        imp.excluded_row.set_subtitle(&chat_count_text(excluded));
    }

    fn open_chat_picker(&self, excluded: bool) {
        let session = self.session();
        let chat_ids = if excluded {
            self.imp().excluded_chat_ids.borrow().clone()
        } else {
            self.imp().included_chat_ids.borrow().clone()
        };

        let picker = ui::ChatFolderChatPicker::new(&session, &chat_ids);
        let title = if excluded {
            gettext("Excluded Chats")
        } else {
            gettext("Included Chats")
        };
        let page = adw::NavigationPage::with_tag(&picker, &title, "chat-picker");

        picker.connect_done(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            page,
            move |_, ids: &BoxedChatIds| {
                obj.finish_chat_picker(excluded, ids.0.clone());
                obj.imp().navigation_view.pop_to_page(&page);
            }
        ));

        self.imp().navigation_view.push(&page);
    }

    fn finish_chat_picker(&self, excluded: bool, mut ids: Vec<ChatId>) {
        let imp = self.imp();
        ids.sort_unstable();
        ids.dedup();

        if excluded {
            *imp.excluded_chat_ids.borrow_mut() = ids.clone();
            imp.included_chat_ids
                .borrow_mut()
                .retain(|id| !ids.contains(id));
        } else {
            *imp.included_chat_ids.borrow_mut() = ids.clone();
            imp.excluded_chat_ids
                .borrow_mut()
                .retain(|id| !ids.contains(id));
        }

        self.update_chat_rows();
        self.update_save_button();
    }

    fn open_icon_picker(&self) {
        let picker = ui::ChatFolderIconPicker::new(self.imp().icon.borrow().as_deref());
        let page = adw::NavigationPage::with_tag(&picker, &gettext("Choose Icon"), "icon-picker");

        picker.connect_icon_selected(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            page,
            move |_, name: &glib::GString| {
                let icon = if name.is_empty() {
                    None
                } else {
                    Some(name.to_string())
                };
                obj.imp().icon.replace(icon);
                obj.update_icon_row();
                obj.imp().navigation_view.pop_to_page(&page);
            }
        ));

        self.imp().navigation_view.push(&page);
    }

    fn build_rules(&self) -> Option<tdlib::types::ChatFolder> {
        let imp = self.imp();
        let mut rules = imp.base_rules.borrow().clone()?;
        let title = imp.name_row.text().trim().to_string();

        if title != rules.name.text.text {
            rules.name = model::ChatFolder::plain_name(&title);
        }

        let icon = imp.icon.borrow().clone();
        if rules.icon.as_ref().map(|icon| icon.name.clone()) != icon {
            rules.icon = icon.map(|name| tdlib::types::ChatFolderIcon { name });
        }

        rules.include_contacts = imp.contacts_switch.is_active();
        rules.include_non_contacts = imp.non_contacts_switch.is_active();
        rules.include_bots = imp.bots_switch.is_active();
        rules.include_groups = imp.groups_switch.is_active();
        rules.include_channels = imp.channels_switch.is_active();
        rules.exclude_muted = imp.muted_switch.is_active();
        rules.exclude_read = imp.read_switch.is_active();
        rules.exclude_archived = imp.archived_switch.is_active();

        let excluded = imp.excluded_chat_ids.borrow().clone();
        rules.excluded_chat_ids = excluded.clone();
        rules.pinned_chat_ids.retain(|id| !excluded.contains(id));

        let pinned = rules.pinned_chat_ids.clone();
        rules.included_chat_ids = imp
            .included_chat_ids
            .borrow()
            .iter()
            .copied()
            .filter(|id| !excluded.contains(id) && !pinned.contains(id))
            .collect();

        Some(rules)
    }

    fn save(&self) {
        let imp = self.imp();
        if imp.saving.get() {
            return;
        }
        let Some(rules) = self.build_rules() else {
            return;
        };

        imp.saving.set(true);
        self.update_save_button();

        let session = self.session();
        let folder = self.folder();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = match folder {
                    Some(folder) => folder.save_rules(rules).await,
                    None => model::ChatFolder::create(&session, rules).await,
                };

                obj.imp().saving.set(false);

                match result {
                    Ok(()) => {
                        obj.close();
                    }
                    Err(e) => {
                        utils::show_toast(
                            &*obj.imp().save_button,
                            gettext_f("Failed to save folder: {error}", &[("error", &e.message)]),
                        );
                        obj.update_save_button();
                    }
                }
            }
        ));
    }
}

fn chat_count_text(count: usize) -> String {
    if count == 0 {
        gettext("None")
    } else {
        gettext_f("{count} chats", &[("count", &count.to_string())])
    }
}
