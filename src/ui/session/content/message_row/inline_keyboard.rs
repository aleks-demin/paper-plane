use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::pango;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(
        resource = "/app/drey/paper-plane/ui/session/content/message_row/inline_keyboard.ui"
    )]
    pub(crate) struct MessageInlineKeyboard {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) message_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) reply_markup: RefCell<Option<model::BoxedReplyMarkup>>,
        #[template_child]
        pub(super) rows: TemplateChild<gtk::Box>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageInlineKeyboard {
        const NAME: &'static str = "PaplMessageInlineKeyboard";
        type Type = super::MessageInlineKeyboard;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messageinlinekeyboard");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageInlineKeyboard {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<gtk::Widget>("message")
                    .write_only()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.set_message(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let Some(handler_id) = self.message_handler_id.take() {
                if let Some(message) = self.message.upgrade() {
                    message.disconnect(handler_id);
                }
            }

            while let Some(child) = self.rows.first_child() {
                self.rows.remove(&child);
            }
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageInlineKeyboard {}
}

glib::wrapper! {
    pub(crate) struct MessageInlineKeyboard(ObjectSubclass<imp::MessageInlineKeyboard>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageInlineKeyboard {
    pub(crate) fn clear(&self) {
        let imp = self.imp();

        if let Some(handler_id) = imp.message_handler_id.take() {
            if let Some(message) = imp.message.upgrade() {
                message.disconnect(handler_id);
            }
        }

        imp.message.set(None);
        self.set_reply_markup(None);
    }

    pub(crate) fn set_message(&self, message: glib::Object) {
        let Ok(message) = message.downcast::<model::Message>() else {
            self.clear();
            return;
        };

        if self.imp().message.upgrade().as_ref() == Some(&message) {
            return;
        }

        self.clear();

        let imp = self.imp();
        imp.message.set(Some(&message));

        let obj_weak = self.downgrade();
        let handler_id = message.connect_notify_local(Some("reply-markup"), move |_, _| {
            if let Some(obj) = obj_weak.upgrade() {
                obj.update_markup();
            }
        });
        imp.message_handler_id.replace(Some(handler_id));

        self.update_markup();
    }

    fn update_markup(&self) {
        let reply_markup = self
            .imp()
            .message
            .upgrade()
            .and_then(|message| message.reply_markup());
        self.set_reply_markup(reply_markup);
    }

    fn set_reply_markup(&self, reply_markup: Option<model::BoxedReplyMarkup>) {
        let imp = self.imp();

        if *imp.reply_markup.borrow() == reply_markup {
            return;
        }
        imp.reply_markup.replace(reply_markup);
        self.rebuild();
    }

    fn rebuild(&self) {
        let imp = self.imp();

        while let Some(child) = imp.rows.first_child() {
            imp.rows.remove(&child);
        }

        let Some(message) = imp.message.upgrade() else {
            self.set_visible(false);
            return;
        };

        let Some(model::BoxedReplyMarkup(tdlib::enums::ReplyMarkup::InlineKeyboard(data))) =
            message.reply_markup()
        else {
            self.set_visible(false);
            return;
        };

        let mut has_buttons = false;

        for row in data.rows {
            let row_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .homogeneous(true)
                .spacing(6)
                .hexpand(true)
                .build();

            for button_data in row {
                row_box.append(&self.create_button(&message, button_data));
                has_buttons = true;
            }

            if row_box.first_child().is_some() {
                imp.rows.append(&row_box);
            }
        }

        self.set_visible(has_buttons);
    }

    fn create_button(
        &self,
        message: &model::Message,
        data: tdlib::types::InlineKeyboardButton,
    ) -> gtk::Button {
        let label = gtk::Label::builder()
            .label(data.text)
            .ellipsize(pango::EllipsizeMode::End)
            .halign(gtk::Align::Fill)
            .hexpand(true)
            .xalign(0.5)
            .build();
        let button = gtk::Button::builder().child(&label).hexpand(true).build();

        button.add_css_class("inline-keyboard-button");

        match data.style {
            tdlib::enums::ButtonStyle::Default => {}
            tdlib::enums::ButtonStyle::Primary => button.add_css_class("suggested-action"),
            tdlib::enums::ButtonStyle::Danger => button.add_css_class("destructive-action"),
            tdlib::enums::ButtonStyle::Success => button.add_css_class("inline-success"),
        }

        match data.r#type {
            tdlib::enums::InlineKeyboardButtonType::Callback(callback) => {
                let data = callback.data;
                let message = message.clone();
                button.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |button| {
                        obj.activate_callback(message.clone(), button.clone(), data.clone());
                    }
                ));
            }
            tdlib::enums::InlineKeyboardButtonType::Url(url) => {
                let url = url.url;
                button.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.open_url(&url)
                ));
            }
            tdlib::enums::InlineKeyboardButtonType::CopyText(copy) => {
                let text = copy.text;
                button.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.copy_text(&text)
                ));
            }
            tdlib::enums::InlineKeyboardButtonType::User(user) => {
                button.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.open_user(user.user_id)
                ));
            }
            _ => {
                button.set_sensitive(false);
                button.set_tooltip_text(Some(&gettext("This button is not supported yet")));
            }
        }

        button
    }

    fn activate_callback(&self, message: model::Message, button: gtk::Button, data: String) {
        button.set_sensitive(false);

        let obj_weak = self.downgrade();
        utils::spawn(async move {
            let result = message.answer_callback_query(data).await;
            let Some(obj) = obj_weak.upgrade() else {
                return;
            };

            // The button may have been removed by a message update while the
            // callback was in flight.
            if button.root().is_some() {
                button.set_sensitive(true);
            }

            match result {
                Ok(answer) => obj.show_callback_answer(answer),
                Err(e) => {
                    // A timeout doesn't necessarily mean the bot didn't
                    // receive the callback: it might have processed it without
                    // answering the callback query.
                    log::debug!("Error answering a callback query: {e:?}");
                    utils::show_toast(&obj, gettext("The bot did not respond"));
                }
            }
        });
    }

    fn show_callback_answer(&self, answer: tdlib::types::CallbackQueryAnswer) {
        if answer.show_alert {
            if let Some(window) = self
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            {
                let dialog = adw::AlertDialog::builder().body(&answer.text).build();
                dialog.add_response("ok", &gettext("_OK"));
                dialog.set_default_response(Some("ok"));
                dialog.set_close_response("ok");
                dialog.choose(Some(&window), gio::Cancellable::NONE, |_| {});
            } else if !answer.text.is_empty() {
                utils::show_toast(self, answer.text.clone());
            }
        } else if !answer.text.is_empty() {
            utils::show_toast(self, answer.text.clone());
        }

        if !answer.url.is_empty() {
            self.open_url(&answer.url);
        }
    }

    fn open_url(&self, url: &str) {
        if let Some(chat_history) = self
            .ancestor(ui::ChatHistory::static_type())
            .and_downcast::<ui::ChatHistory>()
        {
            chat_history.open_telegram_link(url);
        } else {
            utils::open_uri(url);
        }
    }

    fn copy_text(&self, text: &str) {
        self.clipboard().set_text(text);
        utils::show_toast(self, gettext("Copied to clipboard"));
    }

    fn open_user(&self, user_id: i64) {
        let Some(session) = self
            .ancestor(ui::Session::static_type())
            .and_downcast::<ui::Session>()
        else {
            return;
        };
        session.show_user_by_id(user_id);
    }
}
