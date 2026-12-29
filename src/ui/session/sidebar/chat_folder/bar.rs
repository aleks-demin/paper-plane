use std::cell::OnceCell;

use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::CompositeTemplate;

use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/sidebar/chat_folder/bar.ui")]
    pub(crate) struct Bar {
        pub(super) popover_menu: OnceCell<gtk::PopoverMenu>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) view_switcher: TemplateChild<adw::InlineViewSwitcher>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Bar {
        const NAME: &'static str = "PaplSidebarChatFolderBar";
        type Type = super::Bar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("chatfolderbar");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Bar {
        fn dispose(&self) {
            if let Some(popover_menu) = self.popover_menu.get() {
                popover_menu.unparent();
            }
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for Bar {}

    #[gtk::template_callbacks]
    impl Bar {
        #[template_callback]
        fn on_scroll_vertical(
            &self,
            _dx: f64,
            dy: f64,
            _scroll: gtk::EventControllerScroll,
        ) -> glib::Propagation {
            let adj = self.scrolled_window.hadjustment();
            adj.set_value(adj.value() + dy * 25.0);

            glib::Propagation::Proceed
        }

        #[template_callback]
        fn on_button_3_pressed(
            gesture: &gtk::GestureClick,
            _n_press: i32,
            _x: f64,
            _y: f64,
        ) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }

        #[template_callback]
        fn on_button_3_released(&self, _n_press: i32, x: f64, y: f64) {
            self.obj().show_menu(x as i32, y as i32);
        }

        #[template_callback]
        fn on_long_pressed(&self, x: f64, y: f64) {
            self.obj().show_menu(x as i32, y as i32);
        }
    }
}

glib::wrapper! {
    pub(crate) struct Bar(ObjectSubclass<imp::Bar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Bar {
    pub(crate) fn bind_stack(&self, stack: &adw::ViewStack) {
        self.imp().view_switcher.set_stack(Some(stack));
    }

    fn show_menu(&self, x: i32, y: i32) {
        let popover = self.popover_menu();

        popover.unparent();
        popover.set_parent(self);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 0, 0)));
        popover.popup();
    }

    fn popover_menu(&self) -> gtk::PopoverMenu {
        self.imp()
            .popover_menu
            .get_or_init(|| {
                let menu = gio::Menu::new();

                let folder_section = gio::Menu::new();
                folder_section.append_item(&menu_item(
                    &gettext("_New Folder…"),
                    "sidebar.new-chat-folder",
                    false,
                ));

                let manage_section = gio::Menu::new();
                manage_section.append_item(&menu_item(
                    &gettext("_Edit Folder"),
                    "sidebar.edit-chat-folder",
                    true,
                ));
                manage_section.append_item(&menu_item(
                    &gettext("Move _Left"),
                    "sidebar.move-chat-folder-left",
                    true,
                ));
                manage_section.append_item(&menu_item(
                    &gettext("Move _Right"),
                    "sidebar.move-chat-folder-right",
                    true,
                ));

                let delete_section = gio::Menu::new();
                delete_section.append_item(&menu_item(
                    &gettext("_Delete Folder"),
                    "sidebar.delete-chat-folder",
                    true,
                ));

                menu.append_section(None, &folder_section);
                menu.append_section(None, &manage_section);
                menu.append_section(None, &delete_section);

                gtk::PopoverMenu::from_model(Some(&menu))
            })
            .clone()
    }
}

fn menu_item(label: &str, action: &str, hide_when_disabled: bool) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), Some(action));
    if hide_when_disabled {
        item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
    }
    item
}
