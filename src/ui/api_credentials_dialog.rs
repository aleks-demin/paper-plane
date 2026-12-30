use std::cell::Cell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/api_credentials_dialog.ui")]
    pub(crate) struct ApiCredentialsDialog {
        pub(super) loaded: Cell<bool>,
        pub(super) saving: Cell<bool>,
        #[template_child]
        pub(super) api_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub(super) api_id_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) api_hash_row: TemplateChild<adw::PasswordEntryRow>,
        #[template_child]
        pub(super) save_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) reset_row: TemplateChild<adw::ActionRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ApiCredentialsDialog {
        const NAME: &'static str = "PaplApiCredentialsDialog";
        type Type = super::ApiCredentialsDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ApiCredentialsDialog {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("saved").build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup();
        }
    }

    impl WidgetImpl for ApiCredentialsDialog {}
    impl AdwDialogImpl for ApiCredentialsDialog {}

    #[gtk::template_callbacks]
    impl ApiCredentialsDialog {
        #[template_callback]
        fn on_cancel_clicked(&self) {
            self.obj().close();
        }

        #[template_callback]
        fn on_save_clicked(&self) {
            self.obj().save();
        }

        #[template_callback]
        fn on_entry_changed(&self) {
            self.obj().update_save_button();
        }

        #[template_callback]
        fn on_get_credentials_activated(&self) {
            utils::open_uri("https://my.telegram.org/");
        }

        #[template_callback]
        fn on_reset_activated(&self) {
            self.obj().reset();
        }
    }
}

glib::wrapper! {
    pub(crate) struct ApiCredentialsDialog(ObjectSubclass<imp::ApiCredentialsDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ApiCredentialsDialog {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn connect_saved<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("saved", true, move |values| {
            let obj: &Self = values[0].get().unwrap();
            f(obj);

            None
        })
    }

    fn setup(&self) {
        let imp = self.imp();

        imp.api_id_row.set_sensitive(false);
        imp.api_hash_row.set_sensitive(false);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match model::ApiCredentials::load_default().await {
                    Some(credentials) => {
                        obj.imp().api_id_row.set_text(&credentials.id.to_string());
                        obj.imp().api_hash_row.set_text(&credentials.hash);
                        obj.imp()
                            .api_group
                            .set_description(Some(&gettext("Using custom credentials")));
                        obj.imp().reset_row.set_visible(true);
                    }
                    None => {
                        obj.imp()
                            .api_group
                            .set_description(Some(&gettext("Using built-in credentials")));
                    }
                }

                let imp = obj.imp();
                imp.api_id_row.set_sensitive(true);
                imp.api_hash_row.set_sensitive(true);
                imp.loaded.set(true);
                obj.update_save_button();
            }
        ));
    }

    fn update_save_button(&self) {
        let imp = self.imp();

        let id_valid = imp
            .api_id_row
            .text()
            .trim()
            .parse::<i32>()
            .is_ok_and(|id| id > 0);
        let hash_valid = !imp.api_hash_row.text().trim().is_empty();

        imp.save_button
            .set_sensitive(imp.loaded.get() && !imp.saving.get() && id_valid && hash_valid);
    }

    fn set_saving(&self, saving: bool) {
        let imp = self.imp();

        imp.saving.set(saving);
        imp.api_id_row.set_sensitive(!saving);
        imp.api_hash_row.set_sensitive(!saving);
        imp.reset_row.set_sensitive(!saving);
        self.update_save_button();
    }

    fn save(&self) {
        let imp = self.imp();
        if imp.saving.get() || !imp.loaded.get() {
            return;
        }

        let Ok(id) = imp.api_id_row.text().trim().parse::<i32>() else {
            return;
        };
        let hash = imp.api_hash_row.text().trim().to_owned();

        if id <= 0 || hash.is_empty() {
            return;
        }

        self.set_saving(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match model::ApiCredentials::store_default(id, hash).await {
                    Ok(()) => {
                        obj.emit_by_name::<()>("saved", &[]);
                        obj.close();
                    }
                    Err(e) => {
                        obj.set_saving(false);
                        utils::show_toast(
                            &*obj.imp().save_button,
                            gettext_f(
                                "Failed to save API credentials: {error}",
                                &[("error", &e.to_string())],
                            ),
                        );
                    }
                }
            }
        ));
    }

    fn reset(&self) {
        let imp = self.imp();
        if imp.saving.get() {
            return;
        }

        self.set_saving(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match model::ApiCredentials::clear_default().await {
                    Ok(()) => {
                        obj.emit_by_name::<()>("saved", &[]);
                        obj.close();
                    }
                    Err(e) => {
                        obj.set_saving(false);
                        utils::show_toast(
                            &*obj.imp().save_button,
                            gettext_f(
                                "Failed to remove API credentials: {error}",
                                &[("error", &e.to_string())],
                            ),
                        );
                    }
                }
            }
        ));
    }
}
