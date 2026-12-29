use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::CompositeTemplate;

use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

const TOPIC_COLORS: &[i32] = &[0x6FB9F0, 0xFFD67E, 0xCB86DB, 0x8EEE98, 0xFF93B2, 0xFB6F5F];
const DEFAULT_TOPIC_COLOR: i32 = 0x6FB9F0;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/forum_topics/dialog.ui")]
    pub(crate) struct ForumTopicDialog {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic: glib::WeakRef<model::ForumTopic>,
        pub(super) icon_color: Cell<i32>,
        pub(super) icon_custom_emoji_id: Cell<i64>,
        pub(super) saving: Cell<bool>,
        pub(super) updating: Cell<bool>,
        pub(super) color_buttons: RefCell<Vec<(i32, gtk::ToggleButton)>>,
        pub(super) emoji_buttons: RefCell<Vec<(Option<i64>, gtk::ToggleButton)>>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub(super) editor_page: TemplateChild<adw::NavigationPage>,
        #[template_child]
        pub(super) save_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) name_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) icon_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) color_title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) color_flowbox: TemplateChild<gtk::FlowBox>,
        #[template_child]
        pub(super) emoji_flowbox: TemplateChild<gtk::FlowBox>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForumTopicDialog {
        const NAME: &'static str = "PaplForumTopicDialog";
        type Type = super::ForumTopicDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ForumTopicDialog {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![glib::subclass::Signal::builder("created")
                    .param_types([glib::GString::static_type()])
                    .build()]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .construct_only()
                        .build(),
                    glib::ParamSpecObject::builder::<model::ForumTopic>("topic")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.chat.set(value.get().unwrap()),
                "topic" => {
                    let topic = value.get::<Option<model::ForumTopic>>().unwrap();
                    self.topic.set(topic.as_ref());
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                "topic" => self.obj().topic().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup();
        }
    }

    impl WidgetImpl for ForumTopicDialog {}
    impl AdwDialogImpl for ForumTopicDialog {}

    #[gtk::template_callbacks]
    impl ForumTopicDialog {
        #[template_callback]
        fn on_cancel_clicked(&self) {
            self.obj().close();
        }

        #[template_callback]
        fn on_save_clicked(&self) {
            self.obj().save();
        }

        #[template_callback]
        fn on_name_changed(&self) {
            self.obj().update_save_button();
        }

        #[template_callback]
        fn on_icon_row_activated(&self) {
            self.obj().open_icon_picker();
        }
    }
}

glib::wrapper! {
    pub(crate) struct ForumTopicDialog(ObjectSubclass<imp::ForumTopicDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ForumTopicDialog {
    pub(crate) fn new(chat: &model::Chat, topic: Option<&model::ForumTopic>) -> Self {
        glib::Object::builder()
            .property("chat", chat)
            .property("topic", topic)
            .build()
    }

    pub(crate) fn chat(&self) -> model::Chat {
        self.imp().chat.upgrade().unwrap()
    }

    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.upgrade()
    }

    fn setup(&self) {
        let imp = self.imp();
        let topic = self.topic();

        let title = match &topic {
            Some(_) => gettext("Edit Topic"),
            None => gettext("New Topic"),
        };
        imp.editor_page.set_title(&title);
        self.set_title(&title);

        if let Some(topic) = &topic {
            imp.name_row.set_text(&topic.name());
            imp.icon_color.set(topic.icon_color());
            imp.icon_custom_emoji_id.set(topic.icon_custom_emoji_id());
            imp.icon_row.set_sensitive(!topic.is_general());

            // TDLib doesn't support changing the icon color of an existing
            // topic, so the color picker is only usable while creating one.
            imp.color_title_label
                .set_label(&gettext("Color (can't be changed)"));
            imp.color_flowbox.set_sensitive(false);
        } else {
            imp.icon_color.set(DEFAULT_TOPIC_COLOR);
            imp.icon_custom_emoji_id.set(0);
        }

        self.populate_color_picker();
        self.populate_emoji_picker();
        self.update_icon_row();
        self.update_save_button();
    }

    fn populate_color_picker(&self) {
        let imp = self.imp();
        for &color in TOPIC_COLORS {
            let area = gtk::DrawingArea::builder()
                .content_width(24)
                .content_height(24)
                .width_request(24)
                .height_request(24)
                .build();
            area.set_draw_func(move |_, cr, width, height| {
                let side = width.min(height) as f64;
                let rgba = color_to_rgba(color);
                cr.set_source_rgb(rgba.red() as f64, rgba.green() as f64, rgba.blue() as f64);
                cr.arc(
                    width as f64 / 2.0,
                    height as f64 / 2.0,
                    side / 2.0 - 1.0,
                    0.0,
                    2.0 * std::f64::consts::PI,
                );
                let _ = cr.fill();
            });

            let button = gtk::ToggleButton::builder()
                .child(&area)
                .width_request(36)
                .height_request(36)
                .build();
            button.add_css_class("flat");
            button.add_css_class("circular");
            button.connect_toggled(clone!(
                #[weak(rename_to = dialog)]
                self,
                move |button| {
                    dialog.on_color_toggled(color, button);
                }
            ));
            imp.color_buttons.borrow_mut().push((color, button.clone()));

            let child = gtk::FlowBoxChild::new();
            child.set_child(Some(&button));
            imp.color_flowbox.append(&child);
        }
        self.update_color_selection();
    }

    fn on_color_toggled(&self, color: i32, button: &gtk::ToggleButton) {
        let imp = self.imp();
        if imp.updating.get() {
            return;
        }
        if !button.is_active() {
            imp.updating.set(true);
            button.set_active(true);
            imp.updating.set(false);
            return;
        }
        imp.updating.set(true);
        for (other_color, other_button) in imp.color_buttons.borrow().iter() {
            other_button.set_active(*other_color == color);
        }
        imp.updating.set(false);
        imp.icon_color.set(color);
        self.update_icon_row();
    }

    fn update_color_selection(&self) {
        let imp = self.imp();
        imp.updating.set(true);
        let color = imp.icon_color.get();
        for (button_color, button) in imp.color_buttons.borrow().iter() {
            button.set_active(*button_color == color);
        }
        imp.updating.set(false);
    }

    fn populate_emoji_picker(&self) {
        let imp = self.imp();
        imp.emoji_buttons
            .borrow_mut()
            .push((None, self.add_emoji_tile(None)));

        let chat = self.chat();
        let client_id = chat.session_().client_().id();
        let session = chat.session_();

        utils::spawn(clone!(
            #[weak(rename_to = dialog)]
            self,
            async move {
                let result = tdlib::functions::get_forum_topic_default_icons(client_id).await;
                let sticker_ids: Vec<i64> = match result {
                    Ok(tdlib::enums::Stickers::Stickers(data)) => data
                        .stickers
                        .into_iter()
                        .filter_map(|sticker| match sticker.full_type {
                            tdlib::enums::StickerFullType::CustomEmoji(data) => {
                                Some(data.custom_emoji_id)
                            }
                            _ => None,
                        })
                        .collect(),
                    Err(err) => {
                        log::warn!("Failed to load default topic icons: {err:?}");
                        return;
                    }
                };

                for id in sticker_ids {
                    let button = dialog.add_emoji_tile(Some(id));
                    dialog
                        .imp()
                        .emoji_buttons
                        .borrow_mut()
                        .push((Some(id), button));

                    let texture = if let Some(texture) = session.custom_emoji_texture(id) {
                        Some(texture)
                    } else {
                        let receiver = session.request_custom_emoji(id);
                        receiver.recv().await.ok().flatten()
                    };

                    if let Some(texture) = texture {
                        if let Some((_, button)) = dialog
                            .imp()
                            .emoji_buttons
                            .borrow()
                            .iter()
                            .find(|(emoji_id, _)| *emoji_id == Some(id))
                        {
                            if let Some(image) = button
                                .child()
                                .and_then(|child| child.downcast::<gtk::Image>().ok())
                            {
                                image.set_paintable(Some(&texture));
                            }
                        }
                    }
                }
                dialog.update_emoji_selection();
            }
        ));
    }

    fn add_emoji_tile(&self, custom_emoji_id: Option<i64>) -> gtk::ToggleButton {
        let child: gtk::Widget = match custom_emoji_id {
            Some(_) => gtk::Image::builder()
                .pixel_size(24)
                .width_request(24)
                .height_request(24)
                .build()
                .upcast(),
            None => gtk::Label::builder()
                .label("#")
                .width_request(24)
                .height_request(24)
                .build()
                .upcast(),
        };

        let button = gtk::ToggleButton::builder()
            .child(&child)
            .width_request(36)
            .height_request(36)
            .tooltip_text(match custom_emoji_id {
                Some(_) => gettext("Custom Emoji"),
                None => gettext("Default"),
            })
            .build();
        button.add_css_class("flat");
        button.add_css_class("circular");
        button.connect_toggled(clone!(
            #[weak(rename_to = dialog)]
            self,
            move |button| {
                dialog.on_emoji_toggled(custom_emoji_id, button);
            }
        ));

        let flow_child = gtk::FlowBoxChild::new();
        flow_child.set_child(Some(&button));
        self.imp().emoji_flowbox.append(&flow_child);
        button
    }

    fn on_emoji_toggled(&self, custom_emoji_id: Option<i64>, button: &gtk::ToggleButton) {
        let imp = self.imp();
        if imp.updating.get() {
            return;
        }
        if !button.is_active() {
            imp.updating.set(true);
            button.set_active(true);
            imp.updating.set(false);
            return;
        }
        imp.updating.set(true);
        for (other_id, other_button) in imp.emoji_buttons.borrow().iter() {
            other_button.set_active(*other_id == custom_emoji_id);
        }
        imp.updating.set(false);
        imp.icon_custom_emoji_id.set(custom_emoji_id.unwrap_or(0));
        self.update_icon_row();
    }

    fn update_emoji_selection(&self) {
        let imp = self.imp();
        imp.updating.set(true);
        let selected = imp.icon_custom_emoji_id.get();
        for (emoji_id, button) in imp.emoji_buttons.borrow().iter() {
            button.set_active(emoji_id.unwrap_or(0) == selected);
        }
        imp.updating.set(false);
    }

    fn update_icon_row(&self) {
        let imp = self.imp();
        let custom_emoji_id = imp.icon_custom_emoji_id.get();
        let summary = if custom_emoji_id == 0 {
            gettext("Default")
        } else {
            gettext("Custom Emoji")
        };
        imp.icon_row.set_subtitle(&summary);
        self.update_emoji_selection();
    }

    fn open_icon_picker(&self) {
        self.imp().navigation_view.push_by_tag("icon");
    }

    fn update_save_button(&self) {
        let imp = self.imp();
        let name = imp.name_row.text();
        let name = name.trim();
        let valid = !name.is_empty() && name.chars().count() <= 128 && !imp.saving.get();

        imp.save_button.set_sensitive(valid);
    }

    fn save(&self) {
        let imp = self.imp();
        if imp.saving.get() {
            return;
        }
        let name = imp.name_row.text().trim().to_string();
        if name.is_empty() {
            return;
        }

        imp.saving.set(true);
        self.update_save_button();

        let chat = self.chat();
        let client_id = chat.session_().client_().id();
        let topic = self.topic();
        let icon = tdlib::types::ForumTopicIcon {
            color: imp.icon_color.get(),
            custom_emoji_id: imp.icon_custom_emoji_id.get(),
        };

        utils::spawn(clone!(
            #[weak(rename_to = dialog)]
            self,
            async move {
                let result = match &topic {
                    Some(topic) => {
                        let edit_icon = !topic.is_general()
                            && topic.icon_custom_emoji_id() != icon.custom_emoji_id;
                        tdlib::functions::edit_forum_topic(
                            chat.id(),
                            topic.id(),
                            name,
                            edit_icon,
                            icon.custom_emoji_id,
                            client_id,
                        )
                        .await
                        .map(|_| None)
                    }
                    None => tdlib::functions::create_forum_topic(
                        chat.id(),
                        name,
                        false,
                        icon,
                        client_id,
                    )
                    .await
                    .map(|data| {
                        let tdlib::enums::ForumTopicInfo::ForumTopicInfo(info) = data;
                        Some(info.forum_topic_id)
                    }),
                };

                dialog.imp().saving.set(false);

                match result {
                    Ok(created_topic_id) => {
                        if let Some(id) = created_topic_id {
                            dialog.emit_by_name::<()>(
                                "created",
                                &[&glib::GString::from(id.to_string())],
                            );
                        }
                        dialog.close();
                    }
                    Err(err) => {
                        utils::show_toast(
                            &*dialog.imp().save_button,
                            gettext_f("Failed to save topic: {error}", &[("error", &err.message)]),
                        );
                        dialog.update_save_button();
                    }
                }
            }
        ));
    }

    pub(crate) fn connect_created<F: Fn(&Self, i32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("created", true, move |values| {
            let obj = values[0].get().unwrap();
            let id: glib::GString = values[1].get().unwrap();
            if let Ok(id) = id.parse() {
                f(obj, id);
            }
            None
        })
    }
}

fn color_to_rgba(color: i32) -> gdk::RGBA {
    gdk::RGBA::new(
        ((color >> 16) & 0xff) as f32 / 255.0,
        ((color >> 8) & 0xff) as f32 / 255.0,
        (color & 0xff) as f32 / 255.0,
        1.0,
    )
}
