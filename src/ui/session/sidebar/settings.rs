use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use glib::Properties;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::expressions;
use crate::model;
use crate::ui;
use crate::utils;

#[derive(Clone, Copy, Debug)]
pub(crate) enum SettingsOption {
    Profile,
    General,
    Appearance,
    DataStorage,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::Settings)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/settings.ui")]
    pub(crate) struct Settings {
        #[property(get, set = Self::set_session, explicit_notify)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) client_manager: glib::WeakRef<model::ClientManager>,
        pub(super) client_manager_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) account_rows: RefCell<Vec<gtk::ListBoxRow>>,
        pub(super) sessions: RefCell<Vec<model::ClientStateSession>>,
        pub(super) selected_option: Cell<Option<SettingsOption>>,
        #[template_child]
        pub(super) profile_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) accounts_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub(super) general_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) appearance_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) data_storage_row: TemplateChild<adw::ActionRow>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Settings {
        const NAME: &'static str = "PaplSidebarSettings";
        type Type = super::Settings;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Settings {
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
            self.obj().setup_account_expressions();
        }

        fn dispose(&self) {
            let obj = &*self.obj();
            obj.dispose_client_manager();
            obj.clear_account_rows();
        }
    }

    impl WidgetImpl for Settings {}
    impl BinImpl for Settings {}

    #[gtk::template_callbacks]
    impl Settings {
        fn set_session(&self, session: Option<&model::ClientStateSession>) {
            self.obj().update_session(session);
        }

        #[template_callback]
        fn on_account_row_activated(&self, row: &gtk::ListBoxRow) {
            self.obj().activate_account_row(row);
        }
    }
}

glib::wrapper! {
    pub(crate) struct Settings(ObjectSubclass<imp::Settings>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Settings {
    fn setup_account_expressions(&self) {
        let imp = self.imp();
        let me_expr =
            Self::this_expression("session").chain_property::<model::ClientStateSession>("me");

        expressions::user_display_name(&me_expr).bind(&*imp.profile_row, "title", Some(self));
        profile_subtitle_expression(&me_expr).bind(&*imp.profile_row, "subtitle", Some(self));
    }

    pub(crate) fn selected_option(&self) -> Option<SettingsOption> {
        self.imp().selected_option.get()
    }

    pub(crate) fn set_selected_option(&self, option: SettingsOption) {
        let imp = self.imp();
        let list_box = match option {
            SettingsOption::Profile => self.profile_list_box(),
            SettingsOption::General | SettingsOption::Appearance | SettingsOption::DataStorage => {
                self.options_list_box()
            }
        };

        let row = match option {
            SettingsOption::Profile => &*imp.profile_row,
            SettingsOption::General => &*imp.general_row,
            SettingsOption::Appearance => &*imp.appearance_row,
            SettingsOption::DataStorage => &*imp.data_storage_row,
        };

        self.unselect_all_options();
        if let Some(list_box) = list_box {
            list_box.select_row(Some(row));
        }
        imp.selected_option.set(Some(option));
    }

    pub(crate) fn clear_selected_option(&self) {
        self.unselect_all_options();
        self.imp().selected_option.set(None);
    }

    fn unselect_all_options(&self) {
        for list_box in [self.profile_list_box(), self.options_list_box()]
            .into_iter()
            .flatten()
        {
            list_box.unselect_all();
        }
    }

    fn profile_list_box(&self) -> Option<gtk::ListBox> {
        let list_box = self
            .imp()
            .profile_row
            .parent()
            .and_downcast::<gtk::ListBox>()?;
        list_box.set_selection_mode(gtk::SelectionMode::Single);
        Some(list_box)
    }

    fn options_list_box(&self) -> Option<gtk::ListBox> {
        let list_box = self
            .imp()
            .appearance_row
            .parent()
            .and_downcast::<gtk::ListBox>()?;
        list_box.set_selection_mode(gtk::SelectionMode::Single);
        Some(list_box)
    }

    fn update_session(&self, session: Option<&model::ClientStateSession>) {
        if self.session().as_ref() == session {
            return;
        }

        self.dispose_client_manager();

        let imp = self.imp();
        imp.session.set(session);

        if let Some(session) = session {
            if let Some(client_manager) =
                session.client().and_then(|client| client.client_manager())
            {
                let handlers = vec![
                    client_manager.connect_client_logged_in(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move |_, _| {
                            obj.rebuild_accounts();
                        }
                    )),
                    client_manager.connect_client_removed(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move |_, _| {
                            obj.rebuild_accounts();
                        }
                    )),
                ];

                imp.client_manager.set(Some(&client_manager));
                imp.client_manager_handlers.replace(handlers);
            }

            self.rebuild_accounts();
        } else {
            self.clear_account_rows();
        }

        self.notify_session();
    }

    fn dispose_client_manager(&self) {
        let imp = self.imp();
        if let Some(client_manager) = imp.client_manager.upgrade() {
            for handler in imp.client_manager_handlers.borrow_mut().drain(..) {
                client_manager.disconnect(handler);
            }
        }
        imp.client_manager.set(None);
    }

    fn clear_account_rows(&self) {
        let imp = self.imp();
        let rows: Vec<_> = imp.account_rows.borrow_mut().drain(..).collect();
        for row in rows {
            imp.accounts_list.remove(&row);
        }
        imp.sessions.borrow_mut().clear();
    }

    fn rebuild_accounts(&self) {
        let imp = self.imp();

        self.clear_account_rows();

        let Some(client_manager) = imp.client_manager.upgrade() else {
            return;
        };

        let current_session = self.session();
        let sessions = client_manager
            .sessions()
            .into_iter()
            .filter(|session| Some(session) != current_session.as_ref())
            .collect::<Vec<_>>();
        let mut account_rows = Vec::with_capacity(sessions.len());

        for (index, session) in sessions.iter().enumerate() {
            let row = adw::ActionRow::builder()
                .activatable(true)
                .subtitle_lines(2)
                .build();

            let avatar_item: glib::Object = session.me_().upcast();
            let avatar: ui::Avatar = glib::Object::builder()
                .property("item", &avatar_item)
                .property("size", 48)
                .build();
            row.add_prefix(&avatar);

            let me_expr = gtk::ConstantExpression::new(session)
                .chain_property::<model::ClientStateSession>("me");
            expressions::user_display_name(&me_expr).bind(&row, "title", Some(&row));
            profile_subtitle_expression(&me_expr).bind(&row, "subtitle", Some(&row));

            let chevron = gtk::Image::builder().icon_name("go-next-symbolic").build();
            chevron.add_css_class("dim-label");
            row.add_suffix(&chevron);

            imp.accounts_list.insert(&row, index as i32);
            account_rows.push(row.upcast());
        }

        *imp.account_rows.borrow_mut() = account_rows;
        *imp.sessions.borrow_mut() = sessions;
    }

    fn activate_account_row(&self, row: &gtk::ListBoxRow) {
        let index = row.index();
        if index < 0 {
            return;
        }

        let session = {
            let sessions = self.imp().sessions.borrow();
            let Some(session) = sessions.get(index as usize) else {
                return;
            };
            session.clone()
        };

        let Some(client) = session.client() else {
            return;
        };

        let client_manager_view = utils::ancestor::<_, ui::ClientManagerView>(self);
        client_manager_view.set_active_client(&client);
    }
}

fn profile_subtitle_expression(me_expr: &gtk::Expression) -> gtk::Expression {
    let phone_expr = me_expr.chain_property::<model::User>("phone-number");
    let username_expr = me_expr.chain_property::<model::User>("username");
    gtk::ClosureExpression::with_callback([&phone_expr, &username_expr], |args| {
        let phone = args[1].get::<String>().unwrap();
        let username = args[2].get::<String>().unwrap();
        let username = if username.is_empty() {
            String::new()
        } else {
            format!("@{username}")
        };
        format!("{phone}\n{username}")
    })
    .upcast()
}
