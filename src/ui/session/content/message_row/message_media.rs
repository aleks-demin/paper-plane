use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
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
use crate::ui::ViewerItem;
use crate::utils;

/// The maximum number of items a media album can display.
const MAX_MEDIA_ITEMS: usize = 10;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/message_media.ui")]
    pub(crate) struct MessageMedia {
        pub(super) message: glib::WeakRef<model::Message>,
        /// The media album displayed by this body, if any. Single media
        /// messages have no album and are treated as a one-item list.
        pub(super) album: RefCell<Option<model::MediaAlbum>>,
        pub(super) store_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) content_handlers: RefCell<Vec<(model::Message, glib::SignalHandlerId)>>,
        #[template_child]
        pub(super) media_album: TemplateChild<ui::MediaAlbum>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageMedia {
        const NAME: &'static str = "PaplMessageMedia";
        type Type = super::MessageMedia;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageMedia {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<model::Message>("message")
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
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            self.disconnect_handlers();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageMedia {}

    impl MessageMedia {
        pub(super) fn disconnect_handlers(&self) {
            if let Some(handler_id) = self.store_handler_id.take() {
                if let Some(album) = &*self.album.borrow() {
                    album.store().disconnect(handler_id);
                }
            }

            for (message, handler_id) in self.content_handlers.borrow_mut().drain(..) {
                message.disconnect(handler_id);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageMedia(ObjectSubclass<imp::MessageMedia>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Displays a single photo or video, or a media album, as one media mosaic.
///
/// A single item is a one-item album, so there is no separate single media
/// body. The body owns the subscriptions and viewer contexts, while the
/// [`ui::MediaAlbum`] widget owns the tiles and their geometry.
impl MessageMedia {
    fn message_bubble(&self) -> ui::MessageBubble {
        utils::ancestor::<_, ui::MessageBubble>(self)
    }

    fn current_items(&self) -> Vec<model::Message> {
        let imp = self.imp();

        let items = if let Some(album) = imp.album.borrow().as_ref() {
            album.messages()
        } else if let Some(message) = imp.message.upgrade() {
            vec![message]
        } else {
            Vec::new()
        };

        items.into_iter().take(MAX_MEDIA_ITEMS).collect()
    }

    fn sync_items(&self) {
        let items = self.current_items();

        self.disconnect_content_handlers();
        self.connect_content_handlers(&items);

        let tiles = self.imp().media_album.bind(&items);
        self.update_viewer_contexts(&items, &tiles);
        self.update_caption();
    }

    fn disconnect_content_handlers(&self) {
        for (message, handler_id) in self.imp().content_handlers.borrow_mut().drain(..) {
            message.disconnect(handler_id);
        }
    }

    fn connect_content_handlers(&self, items: &[model::Message]) {
        let mut handlers = self.imp().content_handlers.borrow_mut();

        for message in items {
            let handler_id = message.connect_content_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |message| {
                    obj.update_content(message);
                }
            ));
            handlers.push((message.clone(), handler_id));
        }
    }

    fn update_content(&self, message: &model::Message) {
        let items = self.current_items();
        if !items.iter().any(|item| item == message) {
            return;
        }

        let imp = self.imp();
        imp.media_album.refresh_item(message);
        let tiles = imp.media_album.active_tiles();
        self.update_viewer_contexts(&items, &tiles);
        self.update_caption();
    }

    fn update_caption(&self) {
        let imp = self.imp();

        let caption = if let Some(album) = imp.album.borrow().as_ref() {
            album.caption()
        } else {
            let Some(message) = imp.message.upgrade() else {
                return;
            };
            match message.content().0 {
                tdlib::enums::MessageContent::MessagePhoto(data) => rich_text::parse(&data.caption),
                tdlib::enums::MessageContent::MessageVideo(data) => rich_text::parse(&data.caption),
                _ => RichText::default(),
            }
        };

        self.message_bubble().set_rich_text(caption);
    }

    /// Assigns the viewer context to the active tiles.
    ///
    /// Each tile opens the media viewer on the whole list, at the entry of
    /// its own message. The items are built from the tiles, which track the
    /// file updates, and fall back to the message content for tiles that are
    /// not alive anymore.
    fn update_viewer_contexts(&self, items: &[model::Message], tiles: &[ui::MediaTile]) {
        let mut entries: Vec<ViewerEntry> = Vec::new();

        for (message, tile) in items.iter().zip(tiles) {
            let item = tile
                .viewer_item()
                .or_else(|| ViewerItem::from_message(message));

            let Some(item) = item else {
                continue;
            };

            entries.push(ViewerEntry {
                item,
                message_id: message.id(),
            });
        }

        for (message, tile) in items.iter().zip(tiles) {
            tile.clear_on_open_callback();

            let Some(index) = entries
                .iter()
                .position(|entry| entry.message_id == message.id())
            else {
                continue;
            };

            let chat = message.chat_();
            let entries = entries.clone();
            let tile_weak = tile.downgrade();
            tile.set_on_open_callback(move || {
                let Some(tile) = tile_weak.upgrade() else {
                    return;
                };
                MediaViewer::present(&tile, &chat, entries.clone(), index);
            });
        }
    }

    fn set_album(&self, album: Option<model::MediaAlbum>) {
        let imp = self.imp();

        let old_album = imp.album.replace(album.clone());
        if old_album.as_ref() == album.as_ref() {
            self.sync_items();
            return;
        }

        if let Some(handler_id) = imp.store_handler_id.take() {
            if let Some(old_album) = old_album {
                old_album.store().disconnect(handler_id);
            }
        }

        if let Some(album) = album {
            let store = album.store();
            let handler_id = store.connect_items_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                album,
                move |_, _, _, _| {
                    let is_current = obj.imp().album.borrow().as_ref() == Some(&album);
                    if is_current {
                        obj.sync_items();
                    }
                }
            ));
            imp.store_handler_id.replace(Some(handler_id));
        }

        self.sync_items();
    }
}

impl ui::MessageBodyExt for MessageMedia {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();
        let album = message.media_album();

        if imp.message.upgrade().as_ref() == Some(message)
            && imp.album.borrow().as_ref() == album.as_ref()
        {
            return;
        }

        imp.message.set(Some(message));
        self.set_album(album);

        self.notify("message");
    }

    fn clear(&self) {
        let imp = self.imp();

        imp.disconnect_handlers();
        imp.album.replace(None);
        imp.message.set(None);
        imp.media_album.clear();
    }
}
