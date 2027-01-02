use std::cell::Cell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::autostart;
use crate::i18n::gettext_f;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/general_settings.ui")]
    pub(crate) struct GeneralSettings {
        pub(super) settings: utils::PaperPlaneSettings,
        pub(super) updating_switches: Cell<bool>,
        pub(super) requesting: Cell<bool>,
        #[template_child]
        pub(super) run_in_background_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) start_on_login_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) start_on_login_switch: TemplateChild<gtk::Switch>,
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
            self.obj().setup_settings();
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

    fn setup_settings(&self) {
        let imp = self.imp();
        let supported = autostart::is_supported();

        imp.start_on_login_row.set_visible(supported);
        imp.start_on_login_switch.set_sensitive(supported);

        self.set_switches(
            imp.settings.boolean("run-in-background"),
            imp.settings.boolean("start-on-login"),
        );

        imp.run_in_background_switch.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.on_run_in_background_toggled();
            }
        ));

        imp.start_on_login_switch.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.on_start_on_login_toggled();
            }
        ));
    }

    fn set_switches(&self, run_in_background: bool, start_on_login: bool) {
        let imp = self.imp();

        imp.updating_switches.set(true);
        imp.run_in_background_switch.set_active(run_in_background);
        imp.start_on_login_switch.set_active(start_on_login);
        imp.updating_switches.set(false);
    }

    fn revert_background_switches(&self) {
        let imp = self.imp();
        self.set_switches(
            imp.settings.boolean("run-in-background"),
            imp.settings.boolean("start-on-login"),
        );
    }

    fn on_run_in_background_toggled(&self) {
        let imp = self.imp();
        if imp.updating_switches.get() || imp.requesting.get() {
            return;
        }

        let run_in_background = imp.run_in_background_switch.is_active();
        let start_on_login = run_in_background && imp.start_on_login_switch.is_active();
        self.apply_background_settings(run_in_background, start_on_login);
    }

    fn on_start_on_login_toggled(&self) {
        let imp = self.imp();
        if imp.updating_switches.get() || imp.requesting.get() {
            return;
        }

        let start_on_login = imp.start_on_login_switch.is_active();
        let run_in_background = if start_on_login {
            true
        } else {
            imp.run_in_background_switch.is_active()
        };
        self.apply_background_settings(run_in_background, start_on_login);
    }

    fn apply_background_settings(&self, run_in_background: bool, start_on_login: bool) {
        let imp = self.imp();
        if imp.requesting.get() {
            return;
        }

        imp.requesting.set(true);
        imp.run_in_background_switch.set_sensitive(false);
        imp.start_on_login_switch.set_sensitive(false);
        self.set_switches(run_in_background, start_on_login);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = autostart::request_background(start_on_login).await;
                let imp = obj.imp();

                imp.requesting.set(false);
                imp.run_in_background_switch.set_sensitive(true);
                imp.start_on_login_switch
                    .set_sensitive(autostart::is_supported());

                let status = match result {
                    Ok(status) => status,
                    Err(err) => {
                        log::warn!("Failed to update background settings: {err}");
                        obj.revert_background_switches();
                        utils::show_toast(
                            &obj,
                            gettext_f(
                                "Failed to update background settings: {error}",
                                &[("error", &err.to_string())],
                            ),
                        );
                        return;
                    }
                };

                if run_in_background && !status.run_in_background {
                    log::warn!("Running in the background was not allowed by the portal");
                    obj.revert_background_switches();
                    utils::show_toast(&obj, gettext("Running in the background was not allowed"));
                    return;
                }

                if start_on_login && !status.auto_start {
                    log::warn!("Starting on login was not allowed by the portal");
                    obj.revert_background_switches();
                    utils::show_toast(&obj, gettext("Starting on login was not allowed"));
                    return;
                }

                let effective_run_in_background = run_in_background && status.run_in_background;
                let effective_start_on_login = start_on_login && status.auto_start;

                if let Err(err) = imp
                    .settings
                    .set_boolean("run-in-background", effective_run_in_background)
                {
                    log::warn!("Failed to save 'run-in-background': {err}");
                }
                if let Err(err) = imp
                    .settings
                    .set_boolean("start-on-login", effective_start_on_login)
                {
                    log::warn!("Failed to save 'start-on-login': {err}");
                }

                obj.set_switches(effective_run_in_background, effective_start_on_login);
            }
        ));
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
