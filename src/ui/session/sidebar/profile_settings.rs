use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::utils;

#[derive(Clone, Debug, Default)]
pub(super) struct SavedProfile {
    pub(super) first_name: String,
    pub(super) last_name: String,
    pub(super) bio: String,
    pub(super) birthday_day: i32,
    pub(super) birthday_month: i32,
    pub(super) birthday_year: i32,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::ProfileSettings)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/profile_settings.ui")]
    pub(crate) struct ProfileSettings {
        #[property(get, set, nullable)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[template_child]
        pub(super) first_name_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) last_name_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) bio_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) birthday_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) birthday_value_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) logout_button: TemplateChild<gtk::Button>,
        pub(super) saved: RefCell<SavedProfile>,
        pub(super) birthday_popover: RefCell<Option<gtk::Popover>>,
        pub(super) draft_birthday: Cell<(i32, i32, i32)>,
        pub(super) loading: Cell<bool>,
        pub(super) dirty: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ProfileSettings {
        const NAME: &'static str = "PaplProfileSettings";
        type Type = super::ProfileSettings;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action_async("profile.change-photo", None, |widget, _, _| async move {
                widget.change_photo().await;
            });
            klass.install_action("profile.change-birthday", None, |widget, _, _| {
                widget.show_birthday_popover();
            });
            klass.install_action_async("profile.log-out", None, |widget, _, _| async move {
                widget.log_out().await;
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ProfileSettings {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("dirty-changed")
                    .param_types([bool::static_type()])
                    .build()]
            })
        }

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
            self.obj().setup_form();
        }

        fn dispose(&self) {
            if let Some(popover) = self.birthday_popover.borrow_mut().take() {
                popover.popdown();
                popover.unparent();
            }
        }
    }

    impl WidgetImpl for ProfileSettings {}
    impl BinImpl for ProfileSettings {}
}

glib::wrapper! {
    pub(crate) struct ProfileSettings(ObjectSubclass<imp::ProfileSettings>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ProfileSettings {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("session", session).build()
    }

    fn setup_form(&self) {
        let imp = self.imp();

        for entry_row in [&*imp.first_name_row, &*imp.last_name_row, &*imp.bio_row] {
            entry_row.connect_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.entry_changed()
            ));
        }
    }

    pub(crate) fn refresh(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let me = session.me_();
        self.set_form_values(
            me.first_name(),
            me.last_name(),
            me.bio(),
            me.birthdate_day(),
            me.birthdate_month(),
            me.birthdate_year(),
        );
        self.update_profile_labels();

        let client_id = session.client_().id();
        let user_id = me.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::get_user_full_info(user_id, client_id).await {
                    Ok(tdlib::enums::UserFullInfo::UserFullInfo(info)) => {
                        me.update_full_info(info);
                        if let Some(session) = obj.session() {
                            obj.apply_loaded_bio(session.me_().bio());
                        }
                        obj.apply_loaded_birthday();
                        obj.update_profile_labels();
                    }
                    Err(e) => {
                        log::warn!("Failed to get user full info: {e:?}");
                    }
                }
            }
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn set_form_values(
        &self,
        first_name: String,
        last_name: String,
        bio: String,
        birthday_day: i32,
        birthday_month: i32,
        birthday_year: i32,
    ) {
        let imp = self.imp();
        imp.loading.set(true);
        imp.saved.replace(SavedProfile {
            first_name: first_name.clone(),
            last_name: last_name.clone(),
            bio: bio.clone(),
            birthday_day,
            birthday_month,
            birthday_year,
        });
        imp.draft_birthday
            .set((birthday_day, birthday_month, birthday_year));
        imp.first_name_row.set_text(&first_name);
        imp.last_name_row.set_text(&last_name);
        imp.bio_row.set_text(&bio);
        imp.loading.set(false);
        self.update_dirty();
    }

    fn apply_loaded_bio(&self, bio: String) {
        let imp = self.imp();
        if imp.bio_row.text() != imp.saved.borrow().bio {
            return;
        }

        imp.loading.set(true);
        imp.saved.borrow_mut().bio = bio.clone();
        imp.bio_row.set_text(&bio);
        imp.loading.set(false);
        self.update_dirty();
    }

    fn apply_loaded_birthday(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let me = session.me_();
        let loaded = (
            me.birthdate_day(),
            me.birthdate_month(),
            me.birthdate_year(),
        );
        let imp = self.imp();
        let saved = imp.saved.borrow();
        let current_saved = (
            saved.birthday_day,
            saved.birthday_month,
            saved.birthday_year,
        );
        drop(saved);

        if imp.draft_birthday.get() != current_saved {
            return;
        }

        {
            let mut saved = imp.saved.borrow_mut();
            saved.birthday_day = loaded.0;
            saved.birthday_month = loaded.1;
            saved.birthday_year = loaded.2;
        }
        imp.draft_birthday.set(loaded);
        self.update_dirty();
    }

    fn entry_changed(&self) {
        if !self.imp().loading.get() {
            self.update_dirty();
        }
    }

    fn update_dirty(&self) {
        let imp = self.imp();
        let saved = imp.saved.borrow();
        let first_name = imp.first_name_row.text().trim().to_string();
        let last_name = imp.last_name_row.text().trim().to_string();
        let bio = imp.bio_row.text().trim().to_string();

        let dirty = first_name != saved.first_name
            || last_name != saved.last_name
            || bio != saved.bio
            || imp.draft_birthday.get()
                != (
                    saved.birthday_day,
                    saved.birthday_month,
                    saved.birthday_year,
                );

        if imp.dirty.get() != dirty {
            imp.dirty.set(dirty);
            self.emit_by_name::<()>("dirty-changed", &[&dirty]);
        }
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.imp().dirty.get()
    }

    fn update_profile_labels(&self) {
        let imp = self.imp();
        let (day, month, year) = imp.draft_birthday.get();
        let birthday = if day == 0 || month == 0 {
            gettext("Not Set")
        } else if year == 0 {
            format!("{day:02}.{month:02}")
        } else {
            format!("{day:02}.{month:02}.{year}")
        };
        imp.birthday_value_label.set_label(&birthday);
    }

    pub(crate) fn save_form(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let imp = self.imp();
        let first_name = imp.first_name_row.text().trim().to_string();
        let last_name = imp.last_name_row.text().trim().to_string();
        let bio = imp.bio_row.text().trim().to_string();

        if first_name.is_empty() {
            utils::show_toast(self, gettext("First name can’t be empty"));
            return;
        }

        let saved = imp.saved.borrow().clone();
        let name_changed = first_name != saved.first_name || last_name != saved.last_name;
        let bio_changed = bio != saved.bio;
        let birthday = imp.draft_birthday.get();
        let birthday_changed = birthday
            != (
                saved.birthday_day,
                saved.birthday_month,
                saved.birthday_year,
            );
        if !name_changed && !bio_changed && !birthday_changed {
            return;
        }

        let client_id = session.client_().id();
        let me = session.me_();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if name_changed {
                    match tdlib::functions::set_name(
                        first_name.clone(),
                        last_name.clone(),
                        client_id,
                    )
                    .await
                    {
                        Ok(()) => {
                            let mut saved = obj.imp().saved.borrow_mut();
                            saved.first_name = first_name;
                            saved.last_name = last_name;
                        }
                        Err(e) => obj.show_error(gettext_f(
                            "Failed to change name: {error}",
                            &[("error", &e.message)],
                        )),
                    }
                }

                if bio_changed {
                    match tdlib::functions::set_bio(bio.clone(), client_id).await {
                        Ok(()) => {
                            obj.imp().saved.borrow_mut().bio = bio.clone();
                            me.update_bio(bio);
                        }
                        Err(e) => obj.show_error(gettext_f(
                            "Failed to change bio: {error}",
                            &[("error", &e.message)],
                        )),
                    }
                }

                if birthday_changed {
                    let birthdate = tdlib::types::Birthdate {
                        day: birthday.0,
                        month: birthday.1,
                        year: birthday.2,
                    };
                    match tdlib::functions::set_birthdate(Some(birthdate), client_id).await {
                        Ok(()) => {
                            let mut saved = obj.imp().saved.borrow_mut();
                            saved.birthday_day = birthday.0;
                            saved.birthday_month = birthday.1;
                            saved.birthday_year = birthday.2;
                            me.update_birthdate(birthday.0, birthday.1, birthday.2);
                        }
                        Err(e) => obj.show_error(gettext_f(
                            "Failed to change birthday: {error}",
                            &[("error", &e.message)],
                        )),
                    }
                }

                obj.update_dirty();
            }
        ));
    }

    async fn change_photo(&self) {
        let Some(session) = self.session() else {
            return;
        };

        let dialog = gtk::FileDialog::new();
        let title = gettext("Profile Photo");
        dialog.set_title(&title);

        let filter = gtk::FileFilter::new();
        filter.set_name(Some(&gettext("Images")));
        for mime in ["image/jpeg", "image/png", "image/webp"] {
            filter.add_mime_type(mime);
        }
        for suffix in ["jpg", "jpeg", "png", "webp"] {
            filter.add_suffix(suffix);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        dialog.set_default_filter(Some(&filter));

        let parent = self.root().and_downcast::<gtk::Window>();
        let Ok(file) = dialog.open_future(parent.as_ref()).await else {
            return;
        };
        let Some(path) = file.path() else {
            return;
        };

        let photo = tdlib::enums::InputChatPhoto::Static(tdlib::types::InputChatPhotoStatic {
            photo: tdlib::enums::InputFile::Local(tdlib::types::InputFileLocal {
                path: path.to_string_lossy().into_owned(),
            }),
        });
        let client_id = session.client_().id();

        if let Err(e) = tdlib::functions::set_profile_photo(photo, false, client_id).await {
            self.show_error(gettext_f(
                "Failed to change profile photo: {error}",
                &[("error", &e.message)],
            ));
        }
    }

    fn show_birthday_popover(&self) {
        let imp = self.imp();

        if let Some(popover) = imp.birthday_popover.borrow_mut().take() {
            popover.popdown();
            popover.unparent();
        }

        let calendar = gtk::Calendar::new();
        calendar.set_hexpand(true);

        let today = glib::DateTime::now_local().unwrap();
        let (initial_day, initial_month, initial_year) = imp.draft_birthday.get();
        let (day, month, year) = if initial_day > 0 && initial_month > 0 {
            (
                initial_day,
                initial_month,
                if initial_year > 0 {
                    initial_year
                } else {
                    today.year()
                },
            )
        } else {
            (today.day_of_month(), today.month(), today.year())
        };
        let timezone = glib::TimeZone::local();
        let initial_date = glib::DateTime::new(&timezone, year, month, day, 0, 0, 0.0)
            .unwrap_or_else(|_| today.clone());
        calendar.set_date(&initial_date);

        let year_spin = gtk::SpinButton::with_range(1900.0, today.year() as f64, 1.0);
        year_spin.set_numeric(true);
        year_spin.set_value(initial_date.year() as f64);

        let syncing = Rc::new(Cell::new(false));
        year_spin.connect_value_changed({
            let calendar = calendar.clone();
            let syncing = syncing.clone();
            move |spin| {
                if syncing.get() {
                    return;
                }
                syncing.set(true);
                let date = calendar.date();
                if let Ok(new_date) = glib::DateTime::new(
                    &glib::TimeZone::local(),
                    spin.value() as i32,
                    date.month(),
                    date.day_of_month(),
                    0,
                    0,
                    0.0,
                ) {
                    calendar.set_date(&new_date);
                }
                syncing.set(false);
            }
        });
        calendar.connect_day_selected({
            let year_spin = year_spin.clone();
            let syncing = syncing.clone();
            move |calendar| {
                if syncing.get() {
                    return;
                }
                syncing.set(true);
                year_spin.set_value(calendar.date().year() as f64);
                syncing.set(false);
            }
        });

        let year_row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .build();
        let year_label = gtk::Label::builder()
            .label(gettext("Year"))
            .xalign(0.0)
            .hexpand(true)
            .build();
        year_row.append(&year_label);
        year_row.append(&year_spin);

        let cancel_button = gtk::Button::with_label(&gettext("Cancel"));
        let done_button = gtk::Button::builder()
            .label(gettext("Done"))
            .css_classes(["suggested-action"])
            .build();
        let actions = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .halign(gtk::Align::End)
            .build();
        actions.append(&cancel_button);
        actions.append(&done_button);

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        content.append(&calendar);
        content.append(&year_row);
        content.append(&actions);

        let popover = gtk::Popover::builder().child(&content).build();
        popover.set_parent(&*imp.birthday_button);

        let weak = self.downgrade();
        let calendar_done = calendar.clone();
        let popover_done = popover.downgrade();
        done_button.connect_clicked(move |_| {
            if let Some(obj) = weak.upgrade() {
                let date = calendar_done.date();
                obj.imp()
                    .draft_birthday
                    .set((date.day_of_month(), date.month(), date.year()));
                obj.update_profile_labels();
                obj.update_dirty();
            }
            if let Some(popover) = popover_done.upgrade() {
                popover.popdown();
            }
        });

        let popover_cancel = popover.downgrade();
        cancel_button.connect_clicked(move |_| {
            if let Some(popover) = popover_cancel.upgrade() {
                popover.popdown();
            }
        });

        imp.birthday_popover.replace(Some(popover.clone()));
        popover.popup();
    }

    async fn log_out(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let Some(parent) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };

        let dialog = adw::AlertDialog::builder()
            .heading_use_markup(true)
            .heading(gettext_f(
                "Log out <i>{display_name}</i>",
                &[(
                    "display_name",
                    &strings::user_display_name(&session.me_(), true),
                )],
            ))
            .body(gettext("Are you sure you want to log out?"))
            .build();
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("log-out", &gettext("_Log out")),
        ]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("log-out", adw::ResponseAppearance::Destructive);

        if dialog.choose_future(Some(&parent)).await != "log-out" {
            return;
        }

        self.imp().logout_button.set_sensitive(false);
        if let Err(e) = session.client_().log_out().await {
            self.show_error(gettext_f(
                "Failed to log out: {error}",
                &[("error", &e.message)],
            ));
            self.imp().logout_button.set_sensitive(true);
        }
    }

    fn show_error(&self, message: String) {
        utils::show_toast(self, message);
    }
}
