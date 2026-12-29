use std::cell::RefCell;

use glib::clone;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::TabBar)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/tab_bar.ui")]
    pub(crate) struct TabBar {
        #[property(get, set = Self::set_session, explicit_notify)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) stack: glib::WeakRef<adw::ViewStack>,
        pub(super) stack_handler: RefCell<Option<glib::SignalHandlerId>>,
        #[template_child]
        pub(super) contacts_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) chats_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) settings_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) settings_avatar: TemplateChild<ui::Avatar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TabBar {
        const NAME: &'static str = "PaplSidebarTabBar";
        type Type = super::TabBar;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("sidebartabbar");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for TabBar {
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

            let obj = &*self.obj();

            self.contacts_button.set_group(Some(&*self.chats_button));
            self.settings_button.set_group(Some(&*self.chats_button));

            for (button, page_name) in [
                (&*self.contacts_button, "contacts"),
                (&*self.chats_button, "chats"),
                (&*self.settings_button, "settings"),
            ] {
                button.connect_toggled(clone!(
                    #[weak]
                    obj,
                    move |button| {
                        if !button.is_active() {
                            return;
                        }

                        let Some(stack) = obj.imp().stack.upgrade() else {
                            return;
                        };

                        if stack.visible_child_name().as_deref() != Some(page_name) {
                            stack.set_visible_child_name(page_name);
                        }
                    }
                ));
            }
        }

        fn dispose(&self) {
            if let Some(stack) = self.stack.upgrade() {
                if let Some(handler) = self.stack_handler.borrow_mut().take() {
                    stack.disconnect(handler);
                }
            }

            self.dispose_template();
        }
    }

    impl WidgetImpl for TabBar {}
    impl BoxImpl for TabBar {}

    impl TabBar {
        fn set_session(&self, session: Option<&model::ClientStateSession>) {
            let obj = &*self.obj();
            if obj.session().as_ref() == session {
                return;
            }

            self.session.set(session);
            self.settings_avatar.set_item(
                session
                    .and_then(|session| session.me())
                    .map(|user| user.upcast::<glib::Object>()),
            );

            obj.notify_session();
        }
    }
}

glib::wrapper! {
    pub(crate) struct TabBar(ObjectSubclass<imp::TabBar>)
        @extends gtk::Widget, gtk::Box,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl TabBar {
    pub(crate) fn bind_stack(&self, stack: &adw::ViewStack) {
        let imp = self.imp();

        if let Some(old_stack) = imp.stack.upgrade() {
            if let Some(handler) = imp.stack_handler.borrow_mut().take() {
                old_stack.disconnect(handler);
            }
        }

        imp.stack.set(Some(stack));

        let handler = stack.connect_notify_local(
            Some("visible-child-name"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |stack, _| {
                    obj.update_active_page(stack.visible_child_name().as_deref());
                }
            ),
        );
        imp.stack_handler.replace(Some(handler));

        self.update_active_page(stack.visible_child_name().as_deref());
    }

    fn update_active_page(&self, page_name: Option<&str>) {
        let imp = self.imp();
        imp.contacts_button
            .set_active(page_name == Some("contacts"));
        imp.chats_button.set_active(page_name == Some("chats"));
        imp.settings_button
            .set_active(page_name == Some("settings"));
    }
}
