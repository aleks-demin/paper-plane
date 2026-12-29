use std::sync::OnceLock;

use glib::clone;
use glib::subclass::Signal;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::strings;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::Contacts)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/contacts.ui")]
    pub(crate) struct Contacts {
        #[property(get, set = Self::set_session, explicit_notify)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[template_child]
        pub(super) sort_model: TemplateChild<gtk::SortListModel>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Contacts {
        const NAME: &'static str = "PaplSidebarContacts";
        type Type = super::Contacts;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Contacts {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("contact-activated")
                    .param_types([i64::static_type()])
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

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for Contacts {}

    impl Contacts {
        fn set_session(&self, session: Option<&model::ClientStateSession>) {
            let obj = &*self.obj();
            if obj.session().as_ref() == session {
                return;
            }

            self.session.set(session);
            obj.notify_session();

            obj.fetch_contacts();
        }
    }

    #[gtk::template_callbacks]
    impl Contacts {
        #[template_callback]
        fn list_activate(&self, pos: u32) {
            let obj = &*self.obj();
            let user = self
                .list_view
                .model()
                .and_then(|model| model.item(pos))
                .and_downcast::<model::User>()
                .unwrap();

            obj.emit_by_name::<()>("contact-activated", &[&user.id()]);
        }

        #[template_callback]
        fn user_display_name(user: &model::User) -> String {
            strings::user_display_name(user, true)
        }
    }
}

glib::wrapper! {
    pub(crate) struct Contacts(ObjectSubclass<imp::Contacts>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Contacts {
    fn fetch_contacts(&self) {
        self.imp().sort_model.set_model(None::<&gio::ListModel>);

        let Some(session) = self.session() else {
            return;
        };

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match session.fetch_contacts().await {
                    Ok(users) => {
                        if obj.session().as_ref() != Some(&session) {
                            return;
                        }

                        let list = gio::ListStore::new::<model::User>();
                        list.splice(0, 0, &users);

                        obj.imp().sort_model.set_model(Some(&list));
                    }
                    Err(e) => {
                        log::warn!("Error fetching contacts: {e:?}");
                    }
                }
            }
        ));
    }

    pub(crate) fn connect_contact_activated<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("contact-activated", true, move |values| {
            let obj = values[0].get().unwrap();
            let user_id = values[1].get().unwrap();
            f(obj, user_id);
            None
        })
    }
}
