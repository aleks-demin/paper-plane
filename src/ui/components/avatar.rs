use std::cell::Cell;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::strings;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/components/avatar.ui")]
    pub(crate) struct Avatar {
        /// A `Chat` or `User`
        pub(super) item: RefCell<Option<glib::Object>>,
        pub(super) user_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) topic_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) custom_color: Cell<i32>,
        pub(super) color_class: RefCell<Option<String>>,
        #[template_child]
        pub(super) avatar: TemplateChild<adw::Avatar>,
        #[template_child]
        pub(super) custom_emoji_image: TemplateChild<gtk::Image>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Avatar {
        const NAME: &'static str = "PaplAvatar";
        type Type = super::Avatar;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("avatar");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Avatar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("item")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecString::builder("custom-text")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecInt::builder("size")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecInt::builder("custom-color")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.set_item(value.get().unwrap()),
                "custom-text" => obj.set_custom_text(value.get().unwrap()),
                "size" => obj.set_size(value.get().unwrap()),
                "custom-color" => obj.set_custom_color(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.item().to_value(),
                "custom-text" => obj.custom_text().to_value(),
                "size" => obj.size().to_value(),
                "custom-color" => obj.custom_color().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().create_signal_groups();
        }
    }

    impl WidgetImpl for Avatar {}
    impl BinImpl for Avatar {}
}

glib::wrapper! {
    pub(crate) struct Avatar(ObjectSubclass<imp::Avatar>)
        @extends gtk::Widget, adw::Bin;
}

impl Default for Avatar {
    fn default() -> Self {
        Self::new()
    }
}

/// How an avatar looks when there is no photo to display.
struct AvatarAppearance {
    icon_name: Option<&'static str>,
    text: Option<String>,
    show_initials: bool,
}

fn appearance_for_user(user: &model::User) -> AvatarAppearance {
    if user.user_type().0 == tdlib::enums::UserType::Deleted {
        AvatarAppearance {
            icon_name: Some("ghost-symbolic"),
            text: Some(strings::user_display_name(user, true)),
            show_initials: false,
        }
    } else {
        AvatarAppearance {
            icon_name: None,
            text: Some(strings::user_display_name(user, true)),
            show_initials: true,
        }
    }
}

fn appearance_for_chat(chat: &model::Chat) -> AvatarAppearance {
    if chat.is_own_chat() {
        AvatarAppearance {
            icon_name: Some("user-bookmarks-symbolic"),
            text: Some("-".into()),
            show_initials: false,
        }
    } else {
        AvatarAppearance {
            icon_name: None,
            text: Some(chat.title().to_string()),
            show_initials: true,
        }
    }
}

thread_local! {
    static COLOR_PROVIDERS: RefCell<HashMap<i32, gtk::CssProvider>> =
        RefCell::new(HashMap::new());
}

fn topic_fallback_text(topic: &model::ForumTopic) -> String {
    topic
        .name()
        .chars()
        .find(|c| !c.is_whitespace())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

impl Avatar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn create_signal_groups(&self) {
        let imp = self.imp();

        let user_signal_group = glib::SignalGroup::new::<model::User>();
        user_signal_group.connect_notify_local(
            Some("type"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_display_name();
                    obj.update_avatar();
                }
            ),
        );
        user_signal_group.connect_notify_local(
            Some("first-name"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_display_name();
                }
            ),
        );
        user_signal_group.connect_notify_local(
            Some("last-name"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_display_name();
                }
            ),
        );
        user_signal_group.connect_notify_local(
            Some("avatar"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_avatar();
                }
            ),
        );
        imp.user_signal_group.set(user_signal_group).unwrap();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("title"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| obj.update_display_name()
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("avatar"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_avatar();
                }
            ),
        );

        imp.chat_signal_group.set(chat_signal_group).unwrap();

        let topic_signal_group = glib::SignalGroup::new::<model::ForumTopic>();
        topic_signal_group.connect_notify_local(
            Some("name"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_display_name();
                }
            ),
        );
        for property in ["icon-color", "icon-custom-emoji-id", "is-general"] {
            topic_signal_group.connect_notify_local(
                Some(property),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| {
                        obj.update_avatar();
                    }
                ),
            );
        }
        imp.topic_signal_group.set(topic_signal_group).unwrap();
    }

    fn load_image(&self, avatar: Option<model::Avatar>, session: model::ClientStateSession) {
        if let Some(avatar) = avatar {
            let file = avatar.0;
            if file.local.is_downloading_completed {
                match gdk::Texture::from_filename(&file.local.path) {
                    Ok(texture) => {
                        self.imp().avatar.set_custom_image(Some(&texture));
                        return;
                    }
                    Err(e) => {
                        log::warn!(
                            "Failed to load avatar from {}: {e:?}; trying to download it again",
                            file.local.path
                        );
                    }
                }
            }

            let file_id = file.id;

            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                session,
                async move {
                    obj.download_avatar(file_id, &session).await;
                }
            ));
        } else {
            self.imp().avatar.set_custom_image(gdk::Paintable::NONE);
        }
    }

    fn update_avatar(&self) {
        let imp = self.imp();

        imp.avatar.set_custom_image(gdk::Paintable::NONE);
        imp.avatar.set_icon_name(None);
        imp.avatar.set_show_initials(true);
        imp.custom_emoji_image.set_paintable(None::<&gdk::Texture>);
        imp.custom_emoji_image.set_visible(false);
        self.apply_custom_color(0);

        if let Some(item) = self.item() {
            if let Some(topic) = item.downcast_ref::<model::ForumTopic>() {
                self.apply_custom_color(topic.icon_color());

                let custom_emoji_id = topic.icon_custom_emoji_id();
                if custom_emoji_id == 0 {
                    imp.avatar.set_text(Some(&topic_fallback_text(topic)));
                    return;
                }

                imp.avatar.set_text(Some(&topic_fallback_text(topic)));

                let session = topic.chat_().session_();
                if let Some(texture) = session.custom_emoji_texture(custom_emoji_id) {
                    self.show_topic_emoji(texture);
                } else {
                    let receiver = session.request_custom_emoji(custom_emoji_id);
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        async move {
                            let texture = receiver.recv().await.ok().flatten();
                            let Some(texture) = texture else {
                                return;
                            };
                            let Some(item) = obj.item() else {
                                return;
                            };
                            let Some(topic) = item.downcast_ref::<model::ForumTopic>() else {
                                return;
                            };
                            if topic.icon_custom_emoji_id() != custom_emoji_id {
                                return;
                            }
                            obj.show_topic_emoji(texture);
                        }
                    ));
                }
            } else if let Some(user) = item.downcast_ref::<model::User>() {
                let appearance = appearance_for_user(user);
                imp.avatar.set_icon_name(appearance.icon_name);
                imp.avatar.set_show_initials(appearance.show_initials);

                if appearance.icon_name.is_none() {
                    self.load_image(user.avatar(), user.session_());
                }
                self.apply_custom_color(self.custom_color());
            } else if let Some(chat) = item.downcast_ref::<model::Chat>() {
                let appearance = appearance_for_chat(chat);
                imp.avatar.set_icon_name(appearance.icon_name);
                imp.avatar.set_show_initials(appearance.show_initials);

                if appearance.icon_name.is_none() {
                    self.load_image(chat.avatar(), chat.session_());
                }
                self.apply_custom_color(self.custom_color());
            }
        }
    }

    fn show_topic_emoji(&self, texture: gdk::Texture) {
        let imp = self.imp();
        imp.avatar.set_text(Some(""));
        imp.custom_emoji_image.set_paintable(Some(&texture));
        imp.custom_emoji_image.set_visible(true);
        self.update_custom_emoji_size();
    }

    fn update_custom_emoji_size(&self) {
        let size = self.imp().avatar.size();
        self.imp()
            .custom_emoji_image
            .set_pixel_size((size * 3 / 5).max(10));
    }

    fn apply_custom_color(&self, color: i32) {
        let imp = self.imp();
        if let Some(class_name) = imp.color_class.borrow_mut().take() {
            imp.avatar.remove_css_class(&class_name);
        }

        if color == 0 {
            return;
        }

        let color = color & 0xFFFFFF;
        let class_name = format!("custom-color-{color:06x}");
        COLOR_PROVIDERS.with(|providers| {
            let mut providers = providers.borrow_mut();
            if !providers.contains_key(&color) {
                let provider = gtk::CssProvider::new();
                provider.load_from_string(&format!(
                    "avatar.{class_name} {{ background-color: #{color:06X}; color: #FFFFFF; }}"
                ));
                let display = imp.avatar.display();
                gtk::style_context_add_provider_for_display(
                    &display,
                    &provider,
                    gtk::STYLE_PROVIDER_PRIORITY_USER,
                );
                providers.insert(color, provider);
            }
        });
        imp.avatar.add_css_class(&class_name);
        imp.color_class.replace(Some(class_name));
    }

    fn update_display_name(&self) {
        let imp = self.imp();

        if let Some(item) = self.item() {
            if let Some(user) = item.downcast_ref::<model::User>() {
                imp.avatar
                    .set_text(appearance_for_user(user).text.as_deref());
            } else if let Some(chat) = item.downcast_ref::<model::Chat>() {
                imp.avatar
                    .set_text(appearance_for_chat(chat).text.as_deref());
            } else if let Some(topic) = item.downcast_ref::<model::ForumTopic>() {
                if imp.custom_emoji_image.is_visible() {
                    imp.avatar.set_text(Some(""));
                } else {
                    imp.avatar.set_text(Some(&topic_fallback_text(topic)));
                }
            }
        }
    }

    async fn download_avatar(&self, file_id: i32, session: &model::ClientStateSession) {
        match session.download_file(file_id).await {
            Ok(file) => match gdk::Texture::from_filename(&file.local.path) {
                Ok(texture) => {
                    self.imp().avatar.set_custom_image(Some(&texture));
                }
                Err(e) => {
                    log::warn!(
                        "Failed to load downloaded avatar from {}: {e:?}",
                        file.local.path
                    );
                }
            },
            Err(e) => {
                log::warn!("Failed to download an avatar: {e:?}");
            }
        }
    }

    pub(crate) fn item(&self) -> Option<glib::Object> {
        self.imp().item.borrow().clone()
    }

    pub(crate) fn set_item(&self, item: Option<glib::Object>) {
        let imp = self.imp();

        imp.chat_signal_group.get().unwrap().set_target(
            item.as_ref()
                .and_then(|item| item.downcast_ref::<model::Chat>()),
        );
        imp.user_signal_group.get().unwrap().set_target(
            item.as_ref()
                .and_then(|item| item.downcast_ref::<model::User>()),
        );
        imp.topic_signal_group.get().unwrap().set_target(
            item.as_ref()
                .and_then(|item| item.downcast_ref::<model::ForumTopic>()),
        );

        imp.item.replace(item);

        self.update_display_name();
        self.update_avatar();

        self.notify("item");
    }

    pub(crate) fn custom_text(&self) -> Option<String> {
        self.imp().avatar.text().map(Into::into)
    }

    pub(crate) fn set_custom_text(&self, text: Option<&str>) {
        self.imp().avatar.set_text(text);
        self.notify("custom-text");
    }

    pub(crate) fn size(&self) -> i32 {
        self.imp().avatar.size()
    }

    pub(crate) fn set_size(&self, size: i32) {
        self.imp().avatar.set_size(size);
        self.update_custom_emoji_size();
        self.notify("size");
    }

    pub(crate) fn custom_color(&self) -> i32 {
        self.imp().custom_color.get()
    }

    pub(crate) fn set_custom_color(&self, color: i32) {
        if self.custom_color() == color {
            return;
        }
        self.imp().custom_color.set(color);
        if self.item().is_some_and(|item| !item.is::<model::ForumTopic>()) {
            self.apply_custom_color(color);
        }
        self.notify("custom-color");
    }
}
