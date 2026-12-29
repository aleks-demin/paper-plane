use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;
use gtk::CompositeTemplate;

use super::folder_icon_name;
use super::FOLDER_ICON_NAMES;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/chat_folder/icon_picker.ui")]
    pub(crate) struct ChatFolderIconPicker {
        pub(super) tiles: RefCell<Vec<(Option<String>, gtk::ToggleButton)>>,
        pub(super) updating: Cell<bool>,
        #[template_child]
        pub(super) flow_box: TemplateChild<gtk::FlowBox>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatFolderIconPicker {
        const NAME: &'static str = "PaplChatFolderIconPicker";
        type Type = super::ChatFolderIconPicker;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatFolderIconPicker {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("icon-selected")
                    .param_types([glib::GString::static_type()])
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().populate();
        }

        fn dispose(&self) {
            crate::utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for ChatFolderIconPicker {}

    #[gtk::template_callbacks]
    impl ChatFolderIconPicker {
        #[template_callback]
        pub(super) fn on_toggled(&self, button: &gtk::ToggleButton) {
            if self.updating.get() {
                return;
            }

            if !button.is_active() {
                self.updating.set(true);
                button.set_active(true);
                self.updating.set(false);
                return;
            }

            let icon = self
                .tiles
                .borrow()
                .iter()
                .find(|(_, tile)| tile == button)
                .and_then(|(icon, _)| icon.clone());
            let name = icon.clone().unwrap_or_default();

            self.obj().set_icon(icon.as_deref());
            self.obj()
                .emit_by_name::<()>("icon-selected", &[&glib::GString::from(name)]);
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatFolderIconPicker(ObjectSubclass<imp::ChatFolderIconPicker>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChatFolderIconPicker {
    pub(crate) fn new(icon: Option<&str>) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_icon(icon);
        obj
    }

    fn populate(&self) {
        self.add_tile(None);
        for icon in FOLDER_ICON_NAMES {
            self.add_tile(Some(icon));
        }
    }

    fn add_tile(&self, icon: Option<&str>) {
        let label = icon.map(gettext).unwrap_or_else(|| gettext("Default"));
        let tooltip = label.clone();
        let symbolic_icon = icon.map(folder_icon_name).unwrap_or("folder-symbolic");

        let image = gtk::Image::builder()
            .icon_name(symbolic_icon)
            .pixel_size(24)
            .build();
        let label = gtk::Label::builder().label(label).build();
        label.add_css_class("caption");

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .halign(gtk::Align::Center)
            .build();
        content.append(&image);
        content.append(&label);

        let button = gtk::ToggleButton::builder()
            .child(&content)
            .tooltip_text(&tooltip)
            .build();
        button.add_css_class("flat");
        button.connect_toggled(clone!(
            #[weak(rename_to = picker)]
            self,
            move |button| {
                picker.imp().on_toggled(button);
            }
        ));

        let child = gtk::FlowBoxChild::new();
        child.set_child(Some(&button));
        self.imp().flow_box.append(&child);
        self.imp()
            .tiles
            .borrow_mut()
            .push((icon.map(str::to_string), button));
    }

    fn set_icon(&self, icon: Option<&str>) {
        let imp = self.imp();
        imp.updating.set(true);
        for (tile_icon, button) in imp.tiles.borrow().iter() {
            button.set_active(tile_icon.as_deref() == icon);
        }
        imp.updating.set(false);
    }

    pub(crate) fn connect_icon_selected<F: Fn(&Self, &glib::GString) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("icon-selected", true, move |values| {
            let obj = values[0].get().unwrap();
            let name = values[1].get::<glib::GString>().unwrap();
            f(obj, &name);
            None
        })
    }
}
