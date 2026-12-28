use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::config;
use crate::model;
use crate::utils;

/// The number of bytes in a megabyte.
const MIB: u64 = 1024 * 1024;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::DataStorageSettings)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/data_storage_settings.ui")]
    pub(crate) struct DataStorageSettings {
        #[property(get, set, nullable)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[template_child]
        pub(super) auto_download_media_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_photos_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_videos_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_videos_max_size_spin: TemplateChild<adw::SpinRow>,
        #[template_child]
        pub(super) auto_download_files_switch: TemplateChild<gtk::Switch>,
        #[template_child]
        pub(super) auto_download_files_max_size_spin: TemplateChild<adw::SpinRow>,
        #[template_child]
        pub(super) cache_size_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DataStorageSettings {
        const NAME: &'static str = "PaplDataStorageSettings";
        type Type = super::DataStorageSettings;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action_async(
                "data-storage.clear-cache",
                None,
                |widget, _, _| async move {
                    widget.clear_cache().await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for DataStorageSettings {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_bindings();
        }
    }

    impl WidgetImpl for DataStorageSettings {}
    impl BinImpl for DataStorageSettings {}
}

glib::wrapper! {
    pub(crate) struct DataStorageSettings(ObjectSubclass<imp::DataStorageSettings>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl DataStorageSettings {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        glib::Object::builder()
            .property("session", session)
            .build()
    }

    fn setup_bindings(&self) {
        let imp = self.imp();

        // Media download settings handling
        let settings = gio::Settings::new(config::APP_ID);
        settings
            .bind(
                "auto-download-media",
                &*imp.auto_download_media_switch,
                "active",
            )
            .build();
        settings
            .bind(
                "auto-download-photos",
                &*imp.auto_download_photos_switch,
                "active",
            )
            .build();
        settings
            .bind(
                "auto-download-videos",
                &*imp.auto_download_videos_switch,
                "active",
            )
            .build();
        settings
            .bind(
                "auto-download-files",
                &*imp.auto_download_files_switch,
                "active",
            )
            .build();

        // The maximum sizes are stored in bytes but shown in megabytes.
        // The adjustments are created in code because this version of the
        // blueprint compiler cannot declare them inside templates.
        for (spin, default_mb) in [
            (&*imp.auto_download_videos_max_size_spin, 15.0),
            (&*imp.auto_download_files_max_size_spin, 3.0),
        ] {
            let adjustment = gtk::Adjustment::new(default_mb, 1.0, 2048.0, 1.0, 10.0, 0.0);
            spin.set_property("adjustment", &adjustment);
        }

        imp.auto_download_videos_max_size_spin
            .set_value(settings.uint("auto-download-videos-max-size") as f64 / MIB as f64);
        imp.auto_download_videos_max_size_spin.connect_notify_local(
            Some("value"),
            clone!(
                #[weak]
                settings,
                move |spin, _| {
                    settings
                        .set_uint(
                            "auto-download-videos-max-size",
                            (spin.value() * MIB as f64) as u32,
                        )
                        .unwrap();
                }
            ),
        );

        imp.auto_download_files_max_size_spin
            .set_value(settings.uint("auto-download-files-max-size") as f64 / MIB as f64);
        imp.auto_download_files_max_size_spin.connect_notify_local(
            Some("value"),
            clone!(
                #[weak]
                settings,
                move |spin, _| {
                    settings
                        .set_uint(
                            "auto-download-files-max-size",
                            (spin.value() * MIB as f64) as u32,
                        )
                        .unwrap();
                }
            ),
        );

        // Make the media rows insensitive when auto-downloading is disabled and
        // the maximum size rows also depend on their content type switches.
        {
            let media_switch = (*imp.auto_download_media_switch).clone();
            let photos_switch = (*imp.auto_download_photos_switch).clone();
            let videos_switch = (*imp.auto_download_videos_switch).clone();
            let files_switch = (*imp.auto_download_files_switch).clone();
            let videos_spin = (*imp.auto_download_videos_max_size_spin).clone();
            let files_spin = (*imp.auto_download_files_max_size_spin).clone();

            // The closure needs its own copies of the widgets because the
            // originals are used to connect and trigger it below.
            let update_media_sensitivity = {
                let media_switch = media_switch.clone();
                let photos_switch = photos_switch.clone();
                let videos_switch = videos_switch.clone();
                let files_switch = files_switch.clone();
                let videos_spin = videos_spin.clone();
                let files_spin = files_spin.clone();

                move |_: &gtk::Switch| {
                    let master = media_switch.is_active();

                    photos_switch.set_sensitive(master);
                    videos_switch.set_sensitive(master);
                    files_switch.set_sensitive(master);
                    videos_spin.set_sensitive(master && videos_switch.is_active());
                    files_spin.set_sensitive(master && files_switch.is_active());
                }
            };

            // Set the initial sensitivity of the media rows.
            update_media_sensitivity(&media_switch);

            media_switch.connect_active_notify(update_media_sensitivity.clone());
            videos_switch.connect_active_notify(update_media_sensitivity.clone());
            files_switch.connect_active_notify(update_media_sensitivity);
        }
    }

    pub(crate) fn refresh_cache_size(&self) {
        self.sync_size_limits();

        if let Some(session) = self.session() {
            let client_id = session.client_().id();

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    match tdlib::functions::get_storage_statistics(0, client_id).await {
                        Ok(tdlib::enums::StorageStatistics::StorageStatistics(data)) => {
                            let size = glib::format_size(data.size as u64);
                            obj.imp().cache_size_label.set_label(&size);
                        }
                        Err(e) => {
                            log::warn!("Error getting the storage statistics: {e:?}");
                        }
                    }
                }
            ));
        }
    }

    fn sync_size_limits(&self) {
        let settings = gio::Settings::new(config::APP_ID);
        let imp = self.imp();

        imp.auto_download_videos_max_size_spin
            .set_value(settings.uint("auto-download-videos-max-size") as f64 / MIB as f64);
        imp.auto_download_files_max_size_spin
            .set_value(settings.uint("auto-download-files-max-size") as f64 / MIB as f64);
    }

    async fn clear_cache(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let client_id = session.client_().id();

        match tdlib::functions::optimize_storage(
            0,
            0,
            0,
            0,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            false,
            0,
            client_id,
        )
        .await
        {
            Ok(tdlib::enums::StorageStatistics::StorageStatistics(data)) => {
                let size = glib::format_size(data.size as u64);
                self.imp().cache_size_label.set_label(&size);

                utils::show_toast(self, gettext("Cache cleared"));
            }
            Err(e) => {
                log::warn!("Error optimizing the storage: {e:?}");
            }
        }
    }
}
