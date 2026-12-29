use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/user_page.ui")]
    pub(crate) struct UserPage {
        pub(super) user: RefCell<Option<model::User>>,
        pub(super) user_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) full_info_generation: Cell<u64>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) avatar: TemplateChild<ui::Avatar>,
        #[template_child]
        pub(super) name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) subtitle_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) start_chat_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) info_list: TemplateChild<gtk::ListBox>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for UserPage {
        const NAME: &'static str = "PaplUserPage";
        type Type = super::UserPage;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("userpage");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[gtk::template_callbacks]
    impl UserPage {
        #[template_callback]
        fn on_back_clicked(&self) {
            self.obj().emit_by_name::<()>("back-requested", &[]);
        }
    }

    impl ObjectImpl for UserPage {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("back-requested").build()])
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            let user_signal_group = glib::SignalGroup::new::<model::User>();
            for property in [
                "first-name",
                "last-name",
                "username",
                "phone-number",
                "status",
                "user-type",
                "bio",
                "birthdate-day",
                "birthdate-month",
                "birthdate-year",
            ] {
                user_signal_group.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| obj.update_from_user()
                    ),
                );
            }
            self.user_signal_group.set(user_signal_group).unwrap();

            self.start_chat_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| obj.start_chat()
            ));
        }

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for UserPage {}
    impl BinImpl for UserPage {}
}

glib::wrapper! {
    pub(crate) struct UserPage(ObjectSubclass<imp::UserPage>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for UserPage {
    fn default() -> Self {
        Self::new()
    }
}

impl UserPage {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn connect_back_requested<F>(&self, f: F) -> glib::SignalHandlerId
    where
        F: Fn(&Self) + 'static,
    {
        self.connect_local("back-requested", true, move |values| {
            let obj = values[0].get().unwrap();
            f(obj);
            None
        })
    }

    pub(crate) fn set_user(&self, user: Option<&model::User>) {
        let imp = self.imp();
        if imp.user.borrow().as_ref() == user {
            return;
        }

        imp.full_info_generation
            .set(imp.full_info_generation.get().wrapping_add(1));
        imp.user.replace(user.cloned());
        imp.user_signal_group.get().unwrap().set_target(user);
        self.update_from_user();

        let Some(user) = user else {
            return;
        };

        let generation = imp.full_info_generation.get();
        let user_id = user.id();
        let client_id = user.session_().client_().id();
        let weak = self.downgrade();

        utils::spawn(async move {
            match tdlib::functions::get_user_full_info(user_id, client_id).await {
                Ok(tdlib::enums::UserFullInfo::UserFullInfo(info)) => {
                    let Some(obj) = weak.upgrade() else {
                        return;
                    };
                    let imp = obj.imp();
                    if imp.full_info_generation.get() != generation {
                        return;
                    }

                    let current_user = imp.user.borrow().clone();
                    if let Some(current_user) = current_user {
                        if current_user.id() == user_id {
                            current_user.update_full_info(info);
                        }
                    }
                }
                Err(e) => {
                    log::debug!("Failed to get user full info for {user_id}: {e:?}");
                }
            }
        });
    }

    fn update_from_user(&self) {
        let imp = self.imp();
        let current_user = imp.user.borrow().clone();

        let Some(user) = current_user else {
            imp.avatar.set_item(None);
            imp.name_label.set_label("");
            imp.subtitle_label.set_text(None);
            imp.start_chat_button.set_visible(false);
            imp.info_list.remove_all();
            imp.info_list.set_visible(false);
            return;
        };

        imp.avatar.set_item(Some(user.clone().upcast()));
        imp.name_label
            .set_label(&strings::user_display_name(&user, true));

        match &user.user_type().0 {
            tdlib::enums::UserType::Deleted => {
                imp.subtitle_label.set_text(None);
            }
            tdlib::enums::UserType::Bot(_) => {
                imp.subtitle_label.set_text(Some(&gettext("bot")));
            }
            _ => {
                imp.subtitle_label
                    .set_text(Some(&strings::user_status(&user.status().0)));
            }
        }

        let is_self = user.id() == user.session_().me_().id();
        let is_deleted = matches!(user.user_type().0, tdlib::enums::UserType::Deleted);
        imp.start_chat_button.set_visible(!is_self && !is_deleted);

        imp.info_list.remove_all();

        if !user.username().is_empty() {
            self.append_copyable_row(&gettext("Username"), &format!("@{}", user.username()));
        }
        if !user.phone_number().is_empty() {
            self.append_copyable_row(&gettext("Mobile"), &format!("+{}", user.phone_number()));
        }
        if !user.bio().is_empty() {
            self.append_copyable_row(&gettext("Bio"), &user.bio());
        }

        let (day, month, year) = (
            user.birthdate_day(),
            user.birthdate_month(),
            user.birthdate_year(),
        );
        if day != 0 && month != 0 {
            let birthday = if year == 0 {
                format!("{day:02}.{month:02}")
            } else {
                format!("{day:02}.{month:02}.{year}")
            };
            self.append_copyable_row(&gettext("Birthday"), &birthday);
        }

        imp.info_list
            .set_visible(imp.info_list.first_child().is_some());
    }

    fn append_copyable_row(&self, title: &str, subtitle: &str) {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(subtitle)
            .subtitle_lines(0)
            .build();
        row.add_css_class("property");
        row.set_activatable(true);

        let weak = self.downgrade();
        row.connect_activated(move |row| {
            if let Some(subtitle) = row.subtitle() {
                row.clipboard().set_text(subtitle.as_str());
            }
            if let Some(obj) = weak.upgrade() {
                obj.imp()
                    .toast_overlay
                    .add_toast(adw::Toast::new(&gettext("Copied to clipboard")));
            }
        });

        self.imp().info_list.append(&row);
    }

    fn start_chat(&self) {
        let Some(user) = self.imp().user.borrow().clone() else {
            return;
        };
        let Some(session) = self
            .ancestor(ui::Session::static_type())
            .and_downcast::<ui::Session>()
        else {
            return;
        };

        session.select_chat(user.id());
    }
}
