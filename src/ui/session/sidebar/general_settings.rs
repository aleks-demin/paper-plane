use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::config;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/general_settings.ui")]
    pub(crate) struct GeneralSettings {
        #[template_child]
        pub(super) run_in_background_switch: TemplateChild<gtk::Switch>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GeneralSettings {
        const NAME: &'static str = "PaplGeneralSettings";
        type Type = super::GeneralSettings;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for GeneralSettings {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_bindings();
        }
    }

    impl WidgetImpl for GeneralSettings {}
    impl BinImpl for GeneralSettings {}

    #[gtk::template_callbacks]
    impl GeneralSettings {
        #[template_callback]
        fn on_api_credentials_row_activated(&self) {
            self.obj().open_api_credentials_dialog();
        }
    }
}

glib::wrapper! {
    pub(crate) struct GeneralSettings(ObjectSubclass<imp::GeneralSettings>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl GeneralSettings {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn setup_bindings(&self) {
        let settings = gio::Settings::new(config::APP_ID);
        settings
            .bind(
                "run-in-background",
                &*self.imp().run_in_background_switch,
                "active",
            )
            .build();
    }

    fn open_api_credentials_dialog(&self) {
        let window = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok());
        let dialog = ui::ApiCredentialsDialog::new();

        dialog.connect_saved(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                let client_manager_view = utils::ancestor::<_, ui::ClientManagerView>(&obj);
                client_manager_view.restart_active_auth_client();
                utils::show_toast(&obj, gettext("API credentials updated"));
            }
        ));

        dialog.present(window.as_ref());
    }
}
