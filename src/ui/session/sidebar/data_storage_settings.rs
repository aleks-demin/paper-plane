use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::Properties;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::config;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// The number of bytes in a megabyte.
const MIB: u64 = 1024 * 1024;
/// The number of bytes in a gigabyte.
const GIB: u64 = 1024 * 1024 * 1024;
/// A value of 0 means that no cache size limit is applied.
const CACHE_SIZE_LIMIT_OPTIONS: [u64; 4] = [5 * GIB, 20 * GIB, 50 * GIB, 0];

fn cache_size_limit_label(bytes: u64) -> String {
    if bytes == 0 {
        gettext("No Limit")
    } else {
        let gib = bytes / GIB;
        gettext_f("{size} GB", &[("size", &gib.to_string())])
    }
}

fn cache_size_limit_index(bytes: u64) -> u32 {
    CACHE_SIZE_LIMIT_OPTIONS
        .iter()
        .position(|option| *option == bytes)
        .unwrap_or(CACHE_SIZE_LIMIT_OPTIONS.len() - 1) as u32
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum StorageCategory {
    Photos,
    Videos,
    Files,
    Audio,
    Stickers,
    Other,
}

impl StorageCategory {
    const ALL: [Self; 6] = [
        Self::Photos,
        Self::Videos,
        Self::Files,
        Self::Audio,
        Self::Stickers,
        Self::Other,
    ];

    fn index(self) -> usize {
        match self {
            Self::Photos => 0,
            Self::Videos => 1,
            Self::Files => 2,
            Self::Audio => 3,
            Self::Stickers => 4,
            Self::Other => 5,
        }
    }

    fn title(self) -> String {
        match self {
            Self::Photos => gettext("Photos"),
            Self::Videos => gettext("Videos"),
            Self::Files => gettext("Files"),
            Self::Audio => gettext("Audio"),
            Self::Stickers => gettext("Stickers"),
            Self::Other => gettext("Other"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CategoryUsage {
    category: StorageCategory,
    size: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct StorageUsage {
    categories: Vec<CategoryUsage>,
    total_size: u64,
}

#[derive(Debug)]
struct CategoryRow {
    category: StorageCategory,
    dot: ui::StorageCategoryDot,
}

fn category_for_file_type(file_type: &tdlib::enums::FileType) -> StorageCategory {
    use tdlib::enums::FileType;

    match file_type {
        FileType::Photo | FileType::PhotoStory => StorageCategory::Photos,
        FileType::Video | FileType::VideoNote | FileType::VideoStory | FileType::Animation => {
            StorageCategory::Videos
        }
        FileType::Document => StorageCategory::Files,
        FileType::Audio | FileType::VoiceNote | FileType::NotificationSound => {
            StorageCategory::Audio
        }
        FileType::Sticker => StorageCategory::Stickers,
        FileType::None
        | FileType::ProfilePhoto
        | FileType::Secret
        | FileType::SecretThumbnail
        | FileType::Secure
        | FileType::SelfDestructingPhoto
        | FileType::SelfDestructingVideo
        | FileType::SelfDestructingVideoNote
        | FileType::SelfDestructingVoiceNote
        | FileType::Thumbnail
        | FileType::Unknown
        | FileType::Wallpaper => StorageCategory::Other,
    }
}

fn all_file_types() -> Vec<tdlib::enums::FileType> {
    use tdlib::enums::FileType;

    // `FileType::None` is not a real file type and must never be sent to
    // optimizeStorage. TDLib indexes its internal per-type arrays with the
    // mapped type and would access them out of bounds for it.
    vec![
        FileType::Animation,
        FileType::Audio,
        FileType::Document,
        FileType::NotificationSound,
        FileType::Photo,
        FileType::PhotoStory,
        FileType::ProfilePhoto,
        FileType::Secret,
        FileType::SecretThumbnail,
        FileType::Secure,
        FileType::SelfDestructingPhoto,
        FileType::SelfDestructingVideo,
        FileType::SelfDestructingVideoNote,
        FileType::SelfDestructingVoiceNote,
        FileType::Sticker,
        FileType::Thumbnail,
        FileType::Unknown,
        FileType::Video,
        FileType::VideoNote,
        FileType::VideoStory,
        FileType::VoiceNote,
        FileType::Wallpaper,
    ]
}

fn file_types_for_categories(categories: &HashSet<StorageCategory>) -> Vec<tdlib::enums::FileType> {
    all_file_types()
        .into_iter()
        .filter(|file_type| categories.contains(&category_for_file_type(file_type)))
        .collect()
}

fn aggregate_storage_statistics(stats: &tdlib::types::StorageStatistics) -> StorageUsage {
    let mut sizes = [0u64; 6];

    for chat in &stats.by_chat {
        for entry in &chat.by_file_type {
            let category = category_for_file_type(&entry.file_type);
            let index = category.index();

            sizes[index] = sizes[index].saturating_add(entry.size.max(0) as u64);
        }
    }

    let mut total_size = 0u64;
    let mut categories = Vec::new();

    for category in StorageCategory::ALL {
        let size = sizes[category.index()];

        if size == 0 {
            continue;
        }

        total_size = total_size.saturating_add(size);
        categories.push(CategoryUsage { category, size });
    }

    StorageUsage {
        categories,
        total_size,
    }
}

/// Returns the categories and their fractions shown in the chart, along with
/// the size represented by them. With no selection, all categories are shown.
fn chart_distribution(
    usage: &StorageUsage,
    selected: &HashSet<StorageCategory>,
) -> (Vec<(StorageCategory, f64)>, u64) {
    let included: Vec<_> = usage
        .categories
        .iter()
        .filter(|entry| selected.is_empty() || selected.contains(&entry.category))
        .collect();
    let total = included
        .iter()
        .fold(0u64, |total, entry| total.saturating_add(entry.size));

    let slices = if total == 0 {
        Vec::new()
    } else {
        included
            .into_iter()
            .map(|entry| (entry.category, entry.size as f64 / total as f64))
            .collect()
    };

    (slices, total)
}

fn storage_category_color_token(
    category: StorageCategory,
    style_manager: &adw::StyleManager,
) -> &'static str {
    match (style_manager.is_dark(), style_manager.is_high_contrast()) {
        (false, false) => match category {
            StorageCategory::Photos => "blue_3",
            StorageCategory::Videos => "purple_3",
            StorageCategory::Files => "orange_4",
            StorageCategory::Audio => "green_5",
            StorageCategory::Stickers => "red_4",
            StorageCategory::Other => "dark_1",
        },
        (true, false) => match category {
            StorageCategory::Photos => "blue_2",
            StorageCategory::Videos => "purple_2",
            StorageCategory::Files => "orange_2",
            StorageCategory::Audio => "green_2",
            StorageCategory::Stickers => "red_1",
            StorageCategory::Other => "light_5",
        },
        (false, true) => match category {
            StorageCategory::Photos => "blue_4",
            StorageCategory::Videos => "purple_4",
            StorageCategory::Files => "orange_5",
            StorageCategory::Audio => "green_5",
            StorageCategory::Stickers => "red_5",
            StorageCategory::Other => "dark_3",
        },
        (true, true) => match category {
            StorageCategory::Photos => "blue_1",
            StorageCategory::Videos => "purple_1",
            StorageCategory::Files => "orange_1",
            StorageCategory::Audio => "green_1",
            StorageCategory::Stickers => "red_1",
            StorageCategory::Other => "light_3",
        },
    }
}

#[allow(deprecated)]
fn storage_category_color(
    widget: &impl IsA<gtk::Widget>,
    category: StorageCategory,
    style_manager: &adw::StyleManager,
) -> gdk::RGBA {
    let token = storage_category_color_token(category, style_manager);
    widget
        .style_context()
        .lookup_color(token)
        .unwrap_or_else(|| widget.color())
}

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
        pub(super) storage_group: TemplateChild<adw::PreferencesGroup>,
        #[template_child]
        pub(super) donut_overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) total_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) caption_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) category_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub(super) clear_cache_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) cache_limit_scale: TemplateChild<gtk::Scale>,
        pub(super) storage_donut: RefCell<Option<ui::StorageDonut>>,
        pub(super) storage_usage: RefCell<StorageUsage>,
        pub(super) selected_categories: RefCell<HashSet<StorageCategory>>,
        pub(super) category_rows: RefCell<Vec<CategoryRow>>,
        pub(super) storage_loaded: Cell<bool>,
        pub(super) storage_loading: Cell<bool>,
        pub(super) clear_in_progress: Cell<bool>,
        pub(super) load_generation: Cell<u64>,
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
        glib::Object::builder().property("session", session).build()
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

        self.setup_cache_limit();
        self.setup_storage_bindings();
    }

    fn setup_cache_limit(&self) {
        let imp = self.imp();
        let settings = gio::Settings::new(config::APP_ID);
        let initial_value = settings.uint64("cache-size-limit");
        let initial_index = cache_size_limit_index(initial_value);
        let last_index = (CACHE_SIZE_LIMIT_OPTIONS.len() - 1) as f64;

        let adjustment = gtk::Adjustment::new(
            f64::from(initial_index),
            0.0,
            last_index,
            1.0,
            1.0,
            0.0,
        );
        imp.cache_limit_scale.set_adjustment(&adjustment);
        imp.cache_limit_scale.set_round_digits(0);

        for (index, value) in CACHE_SIZE_LIMIT_OPTIONS.iter().enumerate() {
            let label = cache_size_limit_label(*value);
            imp.cache_limit_scale.add_mark(
                index as f64,
                gtk::PositionType::Bottom,
                Some(&label),
            );
        }

        imp.cache_limit_scale.set_value(f64::from(initial_index));

        let settings_for_scale = settings.clone();

        imp.cache_limit_scale
            .connect_value_changed(move |scale| {
                let index = scale
                    .value()
                    .round()
                    .clamp(0.0, (CACHE_SIZE_LIMIT_OPTIONS.len() - 1) as f64)
                    as usize;
                let bytes = CACHE_SIZE_LIMIT_OPTIONS[index];

                settings_for_scale
                    .set_uint64("cache-size-limit", bytes)
                    .unwrap();
            });

        settings.connect_changed(
            Some("cache-size-limit"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |settings, _| {
                    let bytes = settings.uint64("cache-size-limit");
                    let index = f64::from(cache_size_limit_index(bytes));
                    let scale = &*obj.imp().cache_limit_scale;

                    if (scale.value() - index).abs() > f64::EPSILON {
                        scale.set_value(index);
                    }
                }
            ),
        );
    }

    fn setup_storage_bindings(&self) {
        let imp = self.imp();

        let donut = ui::StorageDonut::default();
        imp.donut_overlay.set_child(Some(&donut));
        imp.storage_donut.replace(Some(donut));

        let style_manager = adw::StyleManager::default();
        style_manager.connect_dark_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.refresh_storage_visuals();
            }
        ));
        style_manager.connect_high_contrast_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.refresh_storage_visuals();
            }
        ));

        self.update_storage_chart();
        self.update_clear_button();
    }

    pub(crate) fn refresh_cache_size(&self) {
        self.sync_size_limits();
        self.request_storage_usage();
    }

    fn request_storage_usage(&self) {
        let imp = self.imp();

        if imp.storage_loading.get() || imp.clear_in_progress.get() {
            return;
        }

        let Some(session) = self.session() else {
            return;
        };
        let client_id = session.client_().id();

        imp.storage_loading.set(true);
        self.update_clear_button();

        let generation = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(generation);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::get_storage_statistics(0, client_id).await;
                let imp = obj.imp();

                if imp.load_generation.get() != generation {
                    return;
                }

                imp.storage_loading.set(false);

                match result {
                    Ok(tdlib::enums::StorageStatistics::StorageStatistics(data)) => {
                        let usage = aggregate_storage_statistics(&data);
                        let is_empty = usage.categories.is_empty();

                        imp.storage_loaded.set(true);
                        imp.storage_group.set_visible(!is_empty);
                        obj.apply_storage_usage(usage);
                    }
                    Err(e) => {
                        log::warn!("Error getting the storage statistics: {e:?}");
                        imp.storage_group.set_visible(false);
                    }
                }

                obj.update_clear_button();
            }
        ));
    }

    fn apply_storage_usage(&self, usage: StorageUsage) {
        let imp = self.imp();

        let previous_categories: Vec<_> = imp
            .storage_usage
            .borrow()
            .categories
            .iter()
            .map(|entry| entry.category)
            .collect();
        let all_previous_selected = {
            let selected = imp.selected_categories.borrow();
            previous_categories
                .iter()
                .all(|category| selected.contains(category))
        };
        let new_selected = {
            let selected = imp.selected_categories.borrow();
            usage
                .categories
                .iter()
                .filter(|entry| {
                    selected.contains(&entry.category)
                        || (all_previous_selected && !previous_categories.contains(&entry.category))
                })
                .map(|entry| entry.category)
                .collect()
        };

        imp.selected_categories.replace(new_selected);
        imp.storage_usage.replace(usage);

        self.rebuild_category_rows();
        self.update_storage_chart();
        self.update_clear_button();
    }

    fn rebuild_category_rows(&self) {
        let imp = self.imp();

        while let Some(child) = imp.category_list.first_child() {
            imp.category_list.remove(&child);
        }

        let mut rows = Vec::new();
        let usage = imp.storage_usage.borrow();
        let selected = imp.selected_categories.borrow();

        for entry in &usage.categories {
            let category = entry.category;
            let title = category.title();
            let size = glib::format_size(entry.size);
            let is_selected = selected.contains(&category);
            let style_manager = adw::StyleManager::default();

            let dot = ui::StorageCategoryDot::new(
                is_selected,
                storage_category_color(self, category, &style_manager),
            );

            let size_label = gtk::Label::builder()
                .label(size.as_str())
                .valign(gtk::Align::Center)
                .css_classes(["dim-label", "numeric"])
                .build();

            let check = gtk::CheckButton::builder()
                .active(is_selected)
                .valign(gtk::Align::Center)
                .build();
            check.set_tooltip_text(Some(&title));

            let suffix = gtk::Box::builder()
                .spacing(10)
                .valign(gtk::Align::Center)
                .build();
            suffix.append(&size_label);
            suffix.append(&check);

            let row = adw::ActionRow::builder()
                .title(&title)
                .activatable(true)
                .build();
            row.add_prefix(&dot);
            row.add_suffix(&suffix);
            row.set_activatable_widget(Some(&check));

            check.connect_toggled(clone!(
                #[weak(rename_to = obj)]
                self,
                move |check| {
                    obj.on_category_toggled(category, check.is_active());
                }
            ));

            imp.category_list.append(&row);
            rows.push(CategoryRow { category, dot });
        }

        imp.category_rows.replace(rows);
    }

    fn on_category_toggled(&self, category: StorageCategory, active: bool) {
        let imp = self.imp();

        if imp.clear_in_progress.get() {
            return;
        }

        {
            let mut selected = imp.selected_categories.borrow_mut();
            if active {
                selected.insert(category);
            } else {
                selected.remove(&category);
            }
        }

        if let Some(row) = imp
            .category_rows
            .borrow()
            .iter()
            .find(|row| row.category == category)
        {
            row.dot.set_active(active);
        }

        self.update_storage_chart();
        self.update_clear_button();
    }

    fn refresh_storage_visuals(&self) {
        let style_manager = adw::StyleManager::default();

        for row in self.imp().category_rows.borrow().iter() {
            row.dot
                .set_color(storage_category_color(self, row.category, &style_manager));
        }

        self.update_storage_chart();
    }

    fn update_storage_chart(&self) {
        let imp = self.imp();
        let usage = imp.storage_usage.borrow();
        let selected = imp.selected_categories.borrow();
        let (distribution, total) = chart_distribution(&usage, &selected);
        let style_manager = adw::StyleManager::default();
        let slices: Vec<_> = distribution
            .into_iter()
            .map(|(category, fraction)| {
                (fraction, storage_category_color(self, category, &style_manager))
            })
            .collect();

        if let Some(donut) = imp.storage_donut.borrow().as_ref() {
            donut.set_slices(slices);
        }

        imp.total_label.set_label(&glib::format_size(total));

        let caption = if usage.categories.is_empty() {
            String::new()
        } else if selected.is_empty() {
            gettext("All categories")
        } else if selected.len() >= usage.categories.len() {
            gettext("Selected")
        } else {
            let full_size = glib::format_size(usage.total_size);
            gettext_f("of {size}", &[("size", full_size.as_str())])
        };
        imp.caption_label.set_label(&caption);
    }

    fn update_clear_button(&self) {
        let imp = self.imp();
        let enabled = imp.storage_loaded.get()
            && !imp.storage_loading.get()
            && !imp.clear_in_progress.get()
            && !imp.selected_categories.borrow().is_empty();

        imp.clear_cache_button.set_sensitive(enabled);
    }

    fn set_category_rows_sensitive(&self, sensitive: bool) {
        let imp = self.imp();
        imp.category_list.set_sensitive(sensitive);

        for row in imp.category_rows.borrow().iter() {
            row.dot.queue_draw();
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
        let imp = self.imp();

        if imp.clear_in_progress.get() || imp.storage_loading.get() {
            return;
        }

        let selected_categories = imp.selected_categories.borrow().clone();
        if selected_categories.is_empty() {
            return;
        }

        let Some(session) = self.session() else {
            return;
        };
        let client_id = session.client_().id();
        let file_types = file_types_for_categories(&selected_categories);

        imp.clear_in_progress.set(true);
        imp.storage_loading.set(true);
        let generation = imp.load_generation.get().wrapping_add(1);
        imp.load_generation.set(generation);

        self.set_category_rows_sensitive(false);
        self.update_clear_button();

        let optimize_result = tdlib::functions::optimize_storage(
            0,
            0,
            0,
            0,
            file_types,
            Vec::new(),
            Vec::new(),
            true,
            0,
            client_id,
        )
        .await;

        let mut deleted_size = 0u64;
        let mut clear_failed = false;

        match optimize_result {
            Ok(tdlib::enums::StorageStatistics::StorageStatistics(data)) => {
                deleted_size = data.size.max(0) as u64;
            }
            Err(e) => {
                log::warn!("Error optimizing the storage: {e:?}");
                clear_failed = true;
            }
        }

        let mut refresh_failed = false;

        if !clear_failed {
            match tdlib::functions::get_storage_statistics(0, client_id).await {
                Ok(tdlib::enums::StorageStatistics::StorageStatistics(data)) => {
                    if imp.load_generation.get() == generation {
                        let usage = aggregate_storage_statistics(&data);
                        let is_empty = usage.categories.is_empty();

                        imp.storage_loaded.set(true);
                        imp.storage_group.set_visible(!is_empty);
                        self.apply_storage_usage(usage);
                    }
                }
                Err(e) => {
                    log::warn!("Error getting the storage statistics: {e:?}");
                    refresh_failed = true;
                }
            }
        }

        if refresh_failed {
            imp.storage_group.set_visible(false);
        }

        imp.storage_loading.set(false);
        imp.clear_in_progress.set(false);

        self.set_category_rows_sensitive(true);
        self.update_clear_button();

        if clear_failed {
            utils::show_toast(self, gettext("Couldn't clear the selected cache"));
        } else if deleted_size > 0 {
            let size = glib::format_size(deleted_size);
            utils::show_toast(
                self,
                gettext_f("Cleared {size}", &[("size", size.as_str())]),
            );
        } else {
            utils::show_toast(self, gettext("No cached files were cleared"));
        }
    }
}
