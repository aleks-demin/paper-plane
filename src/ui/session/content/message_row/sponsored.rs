use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text;
use crate::rich_text::RichText;
use crate::ui;
use crate::ui::MediaViewer;
use crate::ui::MessageBodyExt;
use crate::ui::ViewerEntry;
use crate::utils;

const SPONSORED_MEDIA_MAX_HEIGHT: i32 = 180;
const SPONSORED_ACCENT_CLASSES: &[&str] = &[
    "sponsored-accent-0",
    "sponsored-accent-1",
    "sponsored-accent-2",
    "sponsored-accent-3",
    "sponsored-accent-4",
    "sponsored-accent-5",
    "sponsored-accent-6",
    "sponsored-accent-7",
];

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/sponsored.ui")]
    pub(crate) struct MessageSponsored {
        pub(super) message: glib::WeakRef<model::SponsoredMessage>,
        pub(super) sponsored_accent_class: RefCell<Option<String>>,
        pub(super) background_generation: Cell<u64>,
        pub(super) media_tile: RefCell<Option<gtk::Widget>>,
        #[template_child]
        pub(super) card: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) media_clamp: TemplateChild<adw::Clamp>,
        #[template_child]
        pub(super) media_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) message_caption: TemplateChild<ui::MessageCaption>,
        #[template_child]
        pub(super) action_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) background_picture: TemplateChild<gtk::Picture>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageSponsored {
        const NAME: &'static str = "PaplMessageSponsored";
        type Type = super::MessageSponsored;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageSponsored {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::SponsoredMessage>("message")
                        .explicit_notify()
                        .build(),
                ]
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
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.action_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.open_sponsor_message();
                }
            ));
        }

        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageSponsored {}
}

glib::wrapper! {
    pub(crate) struct MessageSponsored(ObjectSubclass<imp::MessageSponsored>)
        @extends gtk::Widget;
}

impl ui::MessageBodyExt for MessageSponsored {
    type Message = model::SponsoredMessage;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.message.set(Some(message));

        let title = message.title();
        if title.is_empty() {
            imp.title_label.set_visible(false);
            imp.title_label.set_label("");
        } else {
            imp.title_label.set_label(&title);
            imp.title_label.set_visible(true);
        }

        let button_text = message.button_text();
        if button_text.is_empty() {
            imp.action_button.set_visible(false);
            imp.action_button.set_label("");
        } else {
            imp.action_button.set_label(&button_text);
            imp.action_button.set_visible(true);
        }

        if let Some(tile) = imp.media_tile.borrow_mut().take() {
            tile.unparent();
        }

        let chat = message.chat_();
        let session = chat.session_();
        imp.message_caption.set_session(Some(session.clone()));
        let (caption, tile): (RichText, Option<gtk::Widget>) = match message.content().0 {
            tdlib::enums::MessageContent::MessageText(data) => (rich_text::parse(&data.text), None),
            tdlib::enums::MessageContent::MessagePhoto(data) => {
                let caption = rich_text::parse(&data.caption);
                let tile = ui::MediaTile::default();
                tile.set_max_height(SPONSORED_MEDIA_MAX_HEIGHT);
                let click_message = message.clone();
                let tile_chat = chat.clone();
                let message_id = message.message_id();
                let tile_weak = tile.downgrade();
                tile.set_on_open_callback(move || {
                    let Some(tile) = tile_weak.upgrade() else {
                        return;
                    };
                    let Some(item) = tile.viewer_item() else {
                        return;
                    };
                    click_message.click(true, false);
                    MediaViewer::present(
                        &tile,
                        &tile_chat,
                        vec![ViewerEntry { item, message_id }],
                        0,
                    );
                });
                tile.set_photo(&session, &data.photo);
                tile.set_has_spoiler(data.has_spoiler);
                (caption, Some(tile.upcast()))
            }
            tdlib::enums::MessageContent::MessageVideo(data) => {
                let caption = rich_text::parse(&data.caption);
                let tile = ui::MediaTile::default();
                tile.set_max_height(SPONSORED_MEDIA_MAX_HEIGHT);
                let click_message = message.clone();
                let tile_chat = chat.clone();
                let message_id = message.message_id();
                let tile_weak = tile.downgrade();
                tile.set_on_open_callback(move || {
                    let Some(tile) = tile_weak.upgrade() else {
                        return;
                    };
                    let Some(item) = tile.viewer_item() else {
                        return;
                    };
                    click_message.click(true, false);
                    MediaViewer::present(
                        &tile,
                        &tile_chat,
                        vec![ViewerEntry { item, message_id }],
                        0,
                    );
                });
                tile.set_video(&session, &data.video);
                tile.set_has_spoiler(data.has_spoiler);
                (caption, Some(tile.upcast()))
            }
            tdlib::enums::MessageContent::MessageAnimation(data) => {
                let caption = rich_text::parse(&data.caption);
                let tile = ui::AnimationTile::default();
                tile.set_max_height(SPONSORED_MEDIA_MAX_HEIGHT);
                tile.set_animation(&session, &data.animation);
                tile.set_has_spoiler(data.has_spoiler);
                (caption, Some(tile.upcast()))
            }
            _ => (
                RichText::from_italic_text(gettext("This message is unsupported")),
                None,
            ),
        };

        if let Some(tile) = tile {
            tile.set_hexpand(true);
            imp.media_box.append(&tile);
            imp.media_clamp.set_visible(true);
            imp.media_tile.replace(Some(tile));
        } else {
            imp.media_clamp.set_visible(false);
        }

        if caption.is_empty() {
            imp.message_caption.set_rich_text(RichText::default());
            imp.message_caption.set_visible(false);
        } else {
            imp.message_caption.set_rich_text(caption);
            imp.message_caption.set_visible(true);
        }

        self.set_accent(Some(message.accent_color_id()));
        self.update_background(message);

        self.notify("message");
    }

    fn clear(&self) {
        let imp = self.imp();

        let generation = imp.background_generation.get() + 1;
        imp.background_generation.set(generation);
        imp.background_picture.set_paintable(gdk::Paintable::NONE);
        imp.background_picture.set_visible(false);

        if let Some(tile) = imp.media_tile.borrow_mut().take() {
            tile.unparent();
        }
        imp.media_clamp.set_visible(false);
        imp.title_label.set_label("");
        imp.title_label.set_visible(false);
        imp.action_button.set_label("");
        imp.action_button.set_visible(false);
        imp.message_caption.set_rich_text(RichText::default());
        imp.message_caption.set_visible(false);
        imp.message_caption.set_session(None);
        self.set_accent(None);
        imp.message.set(None);
    }
}

impl MessageSponsored {
    fn message_bubble(&self) -> ui::MessageBubble {
        utils::ancestor::<_, ui::MessageBubble>(self)
    }

    fn open_sponsor_message(&self) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };

        message.click(false, false);

        let url = message.sponsor_url();
        if url.is_empty() {
            return;
        }

        let Some(chat_history) = self
            .ancestor(ui::ChatHistory::static_type())
            .and_downcast::<ui::ChatHistory>()
        else {
            utils::open_uri(&url);
            return;
        };

        chat_history.open_telegram_link(&url);
    }

    fn set_accent(&self, accent_color_id: Option<i32>) {
        let imp = self.imp();

        if let Some(old_class) = imp.sponsored_accent_class.take() {
            self.message_bubble().set_sponsored_accent_class(None);
            imp.action_button.remove_css_class(&old_class);
        }

        let Some(accent_color_id) = accent_color_id else {
            return;
        };
        let index = accent_color_id.unsigned_abs() as usize % SPONSORED_ACCENT_CLASSES.len();
        let class = SPONSORED_ACCENT_CLASSES[index];

        self.message_bubble().set_sponsored_accent_class(Some(class));
        imp.action_button.add_css_class(class);
        imp.sponsored_accent_class.replace(Some(class.into()));
    }

    fn update_background(&self, message: &model::SponsoredMessage) {
        let imp = self.imp();

        let generation = imp.background_generation.get() + 1;
        imp.background_generation.set(generation);
        imp.background_picture.set_paintable(gdk::Paintable::NONE);
        imp.background_picture.set_visible(false);

        let custom_emoji_id = message.background_custom_emoji_id();
        if custom_emoji_id == 0 {
            return;
        }

        let session = message.chat_().session_();
        let client_id = session.client_().id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = match tdlib::functions::get_custom_emoji_stickers(
                    vec![custom_emoji_id],
                    client_id,
                )
                .await
                {
                    Ok(tdlib::enums::Stickers::Stickers(data)) => data.stickers.into_iter().next(),
                    Err(e) => {
                        log::debug!("Failed to get sponsored background custom emoji: {e:?}");
                        None
                    }
                };
                let Some(sticker) = result else {
                    return;
                };

                let file = sticker
                    .thumbnail
                    .map(|thumbnail| thumbnail.file)
                    .unwrap_or(sticker.sticker);
                let file = if file.local.is_downloading_completed {
                    file
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => file,
                        Err(e) => {
                            log::debug!("Failed to download sponsored background: {e:?}");
                            return;
                        }
                    }
                };

                let path = file.local.path;
                let result = gio::spawn_blocking(move || gdk::Texture::from_filename(&path))
                    .await
                    .unwrap();

                if obj.imp().background_generation.get() != generation {
                    return;
                }

                match result {
                    Ok(texture) => {
                        obj.imp().background_picture.set_paintable(Some(&texture));
                        obj.imp().background_picture.set_visible(true);
                    }
                    Err(e) => {
                        log::debug!("Failed to decode sponsored background: {e:?}");
                    }
                }
            }
        ));
    }
}
