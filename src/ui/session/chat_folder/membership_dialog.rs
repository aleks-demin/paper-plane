use std::cell::Cell;
use std::cell::OnceCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/chat_folder/membership_dialog.ui")]
    pub(crate) struct ChatFolderMembershipDialog {
        pub(super) chat: OnceCell<model::Chat>,
        pub(super) updating: Cell<bool>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) folders_group: TemplateChild<adw::PreferencesGroup>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatFolderMembershipDialog {
        const NAME: &'static str = "PaplChatFolderMembershipDialog";
        type Type = super::ChatFolderMembershipDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatFolderMembershipDialog {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Chat>("chat")
                    .construct_only()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.chat.set(value.get().unwrap()).unwrap(),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup();
        }
    }

    impl WidgetImpl for ChatFolderMembershipDialog {}
    impl AdwDialogImpl for ChatFolderMembershipDialog {}

    #[gtk::template_callbacks]
    impl ChatFolderMembershipDialog {
        #[template_callback]
        fn on_close_clicked(&self) {
            self.obj().close();
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatFolderMembershipDialog(ObjectSubclass<imp::ChatFolderMembershipDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChatFolderMembershipDialog {
    pub(crate) fn new(chat: &model::Chat) -> Self {
        glib::Object::builder().property("chat", chat).build()
    }

    fn chat(&self) -> model::Chat {
        self.imp().chat.get().unwrap().clone()
    }

    fn setup(&self) {
        let imp = self.imp();
        let chat = self.chat();
        let folders = chat.session_().chat_folder_list().folders();

        if folders.is_empty() {
            imp.stack.set_visible_child_name("empty");
            return;
        }

        let chat_folder_ids = chat.chat_folder_ids();
        for folder in folders {
            let row = adw::SwitchRow::builder()
                .title(folder.title())
                .active(chat_folder_ids.contains(&folder.id()))
                .build();

            let icon = gtk::Image::builder()
                .icon_name(ui::folder_icon_name(&folder.icon()))
                .build();
            row.add_prefix(&icon);
            imp.folders_group.add(&row);

            row.connect_active_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |row| {
                    obj.on_folder_toggled(&folder, row);
                }
            ));
        }

        imp.stack.set_visible_child_name("folders");
    }

    fn on_folder_toggled(&self, folder: &model::ChatFolder, row: &adw::SwitchRow) {
        let imp = self.imp();
        if imp.updating.get() {
            return;
        }

        let desired = row.is_active();
        let chat = self.chat();
        let chat_id = chat.id();
        let folder = folder.clone();
        let row = row.clone();
        row.set_sensitive(false);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result: Result<(), String> = if desired {
                    match folder.can_add_chat(chat_id).await {
                        Ok(true) => folder.add_chat(chat_id).await.map_err(|e| e.message),
                        Ok(false) => Err(gettext("This chat can’t be added to this folder.")),
                        Err(e) => Err(e.message),
                    }
                } else {
                    folder.remove_chat(chat_id).await.map_err(|e| e.message)
                };

                match result {
                    Ok(()) => {
                        chat.set_in_chat_folder(folder.id(), desired);
                        obj.set_row_active(&row, desired);
                    }
                    Err(error) => {
                        obj.set_row_active(&row, !desired);
                        utils::show_toast(
                            &row,
                            gettext_f("Failed to update folder: {error}", &[("error", &error)]),
                        );
                    }
                }
                row.set_sensitive(true);
            }
        ));
    }

    fn set_row_active(&self, row: &adw::SwitchRow, active: bool) {
        let imp = self.imp();
        imp.updating.set(true);
        row.set_active(active);
        imp.updating.set(false);
    }
}
