use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::ui;

const PREFERRED_SIZE_CACHE_LIMIT: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PreferredSizeKey {
    message_info: String,
    reply_count: Option<String>,
    sending_icon: Option<String>,
    pill: bool,
    scale_factor: i32,
}

thread_local! {
    static PREFERRED_SIZE_CACHE: RefCell<HashMap<PreferredSizeKey, (i32, i32)>> =
        RefCell::new(HashMap::new());
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/indicators.ui")]
    pub(crate) struct MessageIndicators {
        pub(super) message: glib::WeakRef<glib::Object>,
        pub(super) cached_preferred_size: Cell<Option<(i32, i32)>>,
        pub(super) message_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) interaction_info_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        #[template_child]
        pub(super) reply_count_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) reply_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) message_info_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) sending_state_icon: TemplateChild<gtk::Image>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageIndicators {
        const NAME: &'static str = "PaplMessageIndicators";
        type Type = super::MessageIndicators;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messageindicators");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageIndicators {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<glib::Object>("message")
                    .explicit_notify()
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

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.message().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            obj.create_signal_groups();

            let reply_count_gesture = gtk::GestureClick::new();
            reply_count_gesture.connect_released(clone!(
                #[weak(rename_to = obj)]
                obj,
                move |_, n_press, _, _| {
                    if n_press == 1 {
                        obj.activate_action("message-row.open-thread", None).ok();
                    }
                }
            ));
            self.reply_count_box.add_controller(reply_count_gesture);
            self.reply_count_box.set_cursor_from_name(Some("pointer"));

            obj.connect_scale_factor_notify(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.invalidate_preferred_size();
                }
            ));
        }

        fn dispose(&self) {
            let mut child = self.obj().first_child();
            while let Some(child_) = child {
                child = child_.next_sibling();
                child_.unparent();
            }
        }
    }

    impl WidgetImpl for MessageIndicators {}
}

glib::wrapper! {
    pub(crate) struct MessageIndicators(ObjectSubclass<imp::MessageIndicators>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageIndicators {
    fn create_signal_groups(&self) {
        let imp = self.imp();

        let message_signal_group = glib::SignalGroup::new::<model::Message>();
        message_signal_group.connect_notify_local(
            Some("is-edited"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_message_info();
                }
            ),
        );
        message_signal_group.connect_notify_local(
            Some("can-get-message-thread"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_reply_count();
                }
            ),
        );
        imp.message_signal_group.set(message_signal_group).unwrap();

        let interaction_info_signal_group =
            glib::SignalGroup::new::<model::MessageInteractionInfo>();
        interaction_info_signal_group.connect_notify_local(
            Some("reply-count"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_reply_count();
                }
            ),
        );
        imp.interaction_info_signal_group
            .set(interaction_info_signal_group)
            .unwrap();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("last-read-outbox-message-id"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_sending_state();
                }
            ),
        );
        imp.chat_signal_group.set(chat_signal_group).unwrap();
    }

    pub(crate) fn message(&self) -> Option<glib::Object> {
        self.imp().message.upgrade()
    }

    /// Returns the preferred size of the indicators, measuring it only when
    /// this exact displayed state has not been measured before.
    pub(crate) fn cached_preferred_size(&self) -> (i32, i32) {
        let imp = self.imp();
        if let Some(size) = imp.cached_preferred_size.get() {
            return size;
        }

        let key = self.preferred_size_key();
        if let Some(size) = PREFERRED_SIZE_CACHE.with(|cache| cache.borrow().get(&key).copied()) {
            imp.cached_preferred_size.set(Some(size));
            return size;
        }

        let size = {
            let (_, size) = self.preferred_size();
            (size.width(), size.height())
        };
        imp.cached_preferred_size.set(Some(size));

        PREFERRED_SIZE_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.len() >= PREFERRED_SIZE_CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(key, size);
        });

        size
    }

    fn preferred_size_key(&self) -> PreferredSizeKey {
        let imp = self.imp();
        let pill = self
            .ancestor(ui::MessageBubble::static_type())
            .and_downcast::<ui::MessageBubble>()
            .map(|bubble| {
                bubble.has_css_class("location")
                    || bubble.has_css_class("sticker")
                    || (bubble.has_css_class("media") && !bubble.has_css_class("with-label"))
            })
            .unwrap_or(false);

        PreferredSizeKey {
            message_info: imp.message_info_label.text().to_string(),
            reply_count: imp
                .reply_count_box
                .is_visible()
                .then(|| imp.reply_count_label.text().to_string()),
            sending_icon: imp
                .sending_state_icon
                .is_visible()
                .then(|| {
                    imp.sending_state_icon
                        .icon_name()
                        .map(|icon_name| icon_name.to_string())
                })
                .flatten(),
            pill,
            scale_factor: self.scale_factor(),
        }
    }

    pub(crate) fn invalidate_preferred_size(&self) {
        self.imp().cached_preferred_size.set(None);
    }

    pub(crate) fn clear(&self) {
        let imp = self.imp();

        self.invalidate_preferred_size();
        imp.message.set(None);
        imp.message_signal_group
            .get()
            .unwrap()
            .set_target(None::<&model::Message>);
        imp.interaction_info_signal_group
            .get()
            .unwrap()
            .set_target(None::<&model::MessageInteractionInfo>);
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(None::<&model::Chat>);

        imp.reply_count_label.set_label("");
        imp.reply_count_box.set_visible(false);
        imp.message_info_label.set_label("");
        imp.sending_state_icon.set_icon_name(None);
        imp.sending_state_icon.set_visible(false);

        self.notify("message");
    }

    pub(crate) fn set_message(&self, message: &glib::Object) {
        let previous = self.message();
        if previous.as_ref() == Some(message) {
            return;
        }

        let imp = self.imp();

        imp.message.set(Some(message));

        let message = message.downcast_ref::<model::Message>();

        imp.message_signal_group.get().unwrap().set_target(message);
        imp.interaction_info_signal_group
            .get()
            .unwrap()
            .set_target(message.map(|message| message.interaction_info()).as_ref());
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(message.map(|message| message.chat_()).as_ref());

        self.update_reply_count();
        self.update_sending_state();
        self.update_message_info();

        self.notify("message");
    }

    fn update_reply_count(&self) {
        let message = self.message().and_downcast::<model::Message>();

        let is_channel_message = message.as_ref().is_some_and(|message| {
            matches!(
                message.chat_().chat_type(),
                model::ChatType::Supergroup(data) if data.is_channel()
            )
        });

        let reply_count = if is_channel_message {
            0
        } else {
            message
                .as_ref()
                .map(model::Message::interaction_info)
                .map(|interaction_info| interaction_info.reply_count())
                .unwrap_or(0)
        };
        let visible = reply_count > 0;
        let label = if reply_count > 0 {
            reply_count.to_string()
        } else {
            String::new()
        };

        let imp = self.imp();
        if imp.reply_count_label.label() != label || imp.reply_count_box.is_visible() != visible {
            self.invalidate_preferred_size();
            imp.reply_count_label.set_label(&label);
            imp.reply_count_box.set_visible(visible);
        }
    }

    fn update_sending_state(&self) {
        let icon_name = self
            .message()
            .and_downcast::<model::Message>()
            .filter(|message| message.is_outgoing())
            .map(|message| match message.sending_state() {
                Some(state) => match state.0 {
                    tdlib::enums::MessageSendingState::Failed(_) => "message-failed-symbolic",
                    tdlib::enums::MessageSendingState::Pending(_) => "message-pending-symbolic",
                },
                None => {
                    let chat = message.chat_();

                    if chat.is_own_chat() || message.id() <= chat.last_read_outbox_message_id() {
                        "message-read-symbolic"
                    } else {
                        "message-unread-left-symbolic"
                    }
                }
            });

        let imp = self.imp();
        let visible = icon_name.is_some();
        if imp.sending_state_icon.icon_name().as_deref() != icon_name
            || imp.sending_state_icon.is_visible() != visible
        {
            self.invalidate_preferred_size();
            imp.sending_state_icon.set_icon_name(icon_name);
            imp.sending_state_icon.set_visible(visible);
        }
    }

    fn update_message_info(&self) {
        let message = self.message();

        let label = if let Some(message) = message.and_downcast_ref::<model::Message>() {
            let datetime = glib::DateTime::from_unix_utc(message.date() as i64)
                .and_then(|t| t.to_local())
                // Translators: This is a time representation, without seconds.
                // Here you may want to change to a 24-hours representation, based on your locale.
                // You can use this site to learn more: https://www.strfti.me/
                .and_then(|t| t.format(&gettext("%l:%M %p")))
                .unwrap();

            if message.is_edited()
                && !matches!(
                    message.content().0,
                    tdlib::enums::MessageContent::MessageLocation(_)
                )
            {
                format!("{} {}", gettext("edited"), datetime)
            } else {
                datetime.into()
            }
        } else {
            unreachable!()
        };

        let imp = self.imp();
        if imp.message_info_label.label() != label {
            self.invalidate_preferred_size();
            imp.message_info_label.set_label(&label);
        }
    }
}
