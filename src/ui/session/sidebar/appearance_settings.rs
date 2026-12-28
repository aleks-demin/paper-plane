use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::config;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/appearance_settings.ui")]
    pub(crate) struct AppearanceSettings {
        #[template_child]
        pub(super) follow_system_colors_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) dark_theme_switch: TemplateChild<gtk::Switch>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AppearanceSettings {
        const NAME: &'static str = "PaplAppearanceSettings";
        type Type = super::AppearanceSettings;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for AppearanceSettings {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_bindings();
        }
    }

    impl WidgetImpl for AppearanceSettings {}
    impl BinImpl for AppearanceSettings {}
}

glib::wrapper! {
    pub(crate) struct AppearanceSettings(ObjectSubclass<imp::AppearanceSettings>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl AppearanceSettings {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn setup_bindings(&self) {
        let imp = self.imp();

        // If the system supports color schemes, load the 'Follow system colors'
        // switch state, otherwise make that switch insensitive.
        let style_manager = adw::StyleManager::default();
        if style_manager.system_supports_color_schemes() {
            let settings = gio::Settings::new(config::APP_ID);
            let follow_system_colors = settings.string("color-scheme") == "default";
            imp.follow_system_colors_switch
                .set_active(follow_system_colors);
        } else {
            imp.follow_system_colors_switch.set_sensitive(false);
        }

        // 'Follow system colors' switch state handling
        imp.follow_system_colors_switch
            .connect_active_notify(|switch| {
                let style_manager = adw::StyleManager::default();
                let settings = gio::Settings::new(config::APP_ID);
                if switch.is_active() {
                    // Prefer light theme unless the system prefers dark colors
                    style_manager.set_color_scheme(adw::ColorScheme::PreferLight);
                    settings.set_string("color-scheme", "default").unwrap();
                } else {
                    // Set default state for the dark theme switch
                    style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
                    settings.set_string("color-scheme", "light").unwrap();
                }
            });

        // 'Dark theme' switch state handling
        let follow_system_colors_switch = &*imp.follow_system_colors_switch;
        imp.dark_theme_switch.connect_active_notify(clone!(
            #[weak]
            follow_system_colors_switch,
            move |switch| {
                if !follow_system_colors_switch.is_active() {
                    let style_manager = adw::StyleManager::default();
                    let settings = gio::Settings::new(config::APP_ID);
                    if switch.is_active() {
                        // Dark mode
                        style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
                        settings.set_string("color-scheme", "dark").unwrap();
                    } else {
                        // Light mode
                        style_manager.set_color_scheme(adw::ColorScheme::ForceLight);
                        settings.set_string("color-scheme", "light").unwrap();
                    }
                }
            }
        ));

        // Make the 'Dark theme' switch insensitive if the 'Follow system colors'
        // switch is active
        imp.follow_system_colors_switch
            .bind_property("active", &*imp.dark_theme_switch, "sensitive")
            .flags(glib::BindingFlags::SYNC_CREATE | glib::BindingFlags::INVERT_BOOLEAN)
            .build();

        // Have the 'Dark theme' switch state always updated with the dark state
        style_manager
            .bind_property("dark", &*imp.dark_theme_switch, "active")
            .flags(glib::BindingFlags::SYNC_CREATE)
            .build();
    }
}
