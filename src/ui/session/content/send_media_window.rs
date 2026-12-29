use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::CompositeTemplate;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui;

const SINGLE_PREVIEW_MAX_HEIGHT: i32 = 350;
const TILE_PREVIEW_MAX_HEIGHT: i32 = 150;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendMediaKind {
    Photo,
    Video,
    Document,
}

#[derive(Debug, Clone)]
pub(crate) struct SendMediaItem {
    pub(crate) path: String,
    pub(crate) kind: SendMediaKind,
}

struct PendingItem {
    path: String,
    kind: SendMediaKind,
    display_name: String,
    size: u64,
    content_type: String,
    has_spoiler: Cell<bool>,
    width: Cell<i32>,
    height: Cell<i32>,
    duration: Cell<i32>,
    ready: Cell<bool>,
    failed: Cell<bool>,
}

struct SpoilerUi {
    spoiler_overlay: ui::SpoilerOverlay,
    badge: gtk::Image,
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/send_media_window.ui")]
    pub(crate) struct SendMediaWindow {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic: glib::WeakRef<model::ForumTopic>,
        pub(super) reply_to: OnceCell<i64>,
        pub(super) emoji_chooser: RefCell<Option<gtk::EmojiChooser>>,
        pub(super) items: RefCell<Vec<Rc<PendingItem>>>,
        pub(super) spoiler_uis: RefCell<Vec<Option<SpoilerUi>>>,
        pub(super) video_media_files: RefCell<Vec<gtk::MediaFile>>,
        pub(super) is_sending: Cell<bool>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) preview_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) caption_entry: TemplateChild<ui::MessageEntry>,
        #[template_child]
        pub(super) send_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SendMediaWindow {
        const NAME: &'static str = "PaplSendMediaWindow";
        type Type = super::SendMediaWindow;
        type ParentType = adw::Window;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action_async(
                "send-media-window.send-message",
                None,
                |widget, _, _| async move {
                    widget.send_message().await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for SendMediaWindow {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.caption_entry.connect_activate(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.activate_action("send-media-window.send-message", None)
                        .unwrap()
                }
            ));

            self.caption_entry.connect_emoji_button_press(clone!(
                #[weak]
                obj,
                move |_, button| {
                    obj.show_emoji_chooser(&button);
                }
            ));
        }

        fn dispose(&self) {
            for media_file in self.video_media_files.borrow_mut().drain(..) {
                media_file.pause();
                media_file.clear();
                if media_file.is_prepared() {
                    media_file.stream_unprepared();
                }
            }

            if let Some(emoji_chooser) = self.emoji_chooser.take() {
                emoji_chooser.unparent();
            }
        }
    }

    impl WidgetImpl for SendMediaWindow {}
    impl WindowImpl for SendMediaWindow {}
    impl AdwWindowImpl for SendMediaWindow {}

    #[gtk::template_callbacks]
    impl SendMediaWindow {
        #[template_callback]
        fn on_key_pressed(
            &self,
            key: gdk::Key,
            _: u32,
            modifier: gdk::ModifierType,
            _: &gtk::EventControllerKey,
        ) -> glib::Propagation {
            if key == gdk::Key::Escape
                || (key == gdk::Key::w || key == gdk::Key::W)
                    && modifier.contains(gdk::ModifierType::CONTROL_MASK)
            {
                self.obj().close();
            }

            glib::Propagation::Proceed
        }
    }
}

glib::wrapper! {
    pub(crate) struct SendMediaWindow(ObjectSubclass<imp::SendMediaWindow>)
        @extends gtk::Widget, gtk::Window, adw::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Root, gtk::Native, gtk::ShortcutManager;
}

impl SendMediaWindow {
    pub(crate) fn new(
        parent: &gtk::Window,
        chat: &model::Chat,
        topic: Option<&model::ForumTopic>,
        media_items: Vec<SendMediaItem>,
        reply_to: i64,
    ) -> Self {
        let obj: Self = glib::Object::builder()
            .property("transient-for", parent)
            .build();
        let imp = obj.imp();

        let items: Vec<Rc<PendingItem>> = media_items
            .into_iter()
            .map(|item| {
                let gio_file = gio::File::for_path(&item.path);
                let info = gio_file
                    .query_info(
                        "standard::display-name,standard::size,standard::content-type",
                        gio::FileQueryInfoFlags::NONE,
                        gio::Cancellable::NONE,
                    )
                    .ok();
                let display_name = info
                    .as_ref()
                    .map(|info| info.display_name().to_string())
                    .unwrap_or_else(|| {
                        std::path::Path::new(&item.path)
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("file")
                            .to_string()
                    });
                let size = info
                    .as_ref()
                    .map(|info| info.size().max(0) as u64)
                    .unwrap_or(0);
                let content_type = info
                    .and_then(|info| {
                        info.content_type()
                            .map(|content_type| content_type.to_string())
                    })
                    .unwrap_or_default();

                Rc::new(PendingItem {
                    path: item.path,
                    kind: item.kind,
                    display_name,
                    size,
                    content_type,
                    has_spoiler: Cell::new(false),
                    width: Cell::new(0),
                    height: Cell::new(0),
                    duration: Cell::new(0),
                    ready: Cell::new(item.kind == SendMediaKind::Document),
                    failed: Cell::new(false),
                })
            })
            .collect();

        *imp.items.borrow_mut() = items;

        imp.caption_entry.set_chat(Some(chat.clone()));
        imp.chat.set(Some(chat));
        imp.topic.set(topic);
        imp.reply_to.set(reply_to).unwrap();

        let title = obj.window_title();
        obj.set_title(Some(&title));
        obj.build_previews();
        obj.update_send_button();

        obj
    }

    fn window_title(&self) -> String {
        let items = self.imp().items.borrow();

        if items.len() == 1 {
            match items[0].kind {
                SendMediaKind::Photo => gettext("Send Photo"),
                SendMediaKind::Video => gettext("Send Video"),
                SendMediaKind::Document => gettext("Send File"),
            }
        } else if items
            .iter()
            .all(|item| item.kind == SendMediaKind::Document)
        {
            gettext("Send Files")
        } else {
            gettext("Send Media")
        }
    }

    fn build_previews(&self) {
        let imp = self.imp();
        let items = imp.items.borrow().clone();

        *imp.spoiler_uis.borrow_mut() = items.iter().map(|_| None).collect();

        if items.len() == 1 {
            let preview = self.build_single_item(&items[0]);
            imp.preview_box.append(&preview);
        } else {
            let flow_box = gtk::FlowBox::new();
            flow_box.set_selection_mode(gtk::SelectionMode::None);
            flow_box.set_max_children_per_line(3);
            flow_box.set_min_children_per_line(1);
            flow_box.set_column_spacing(12);
            flow_box.set_row_spacing(12);
            flow_box.set_halign(gtk::Align::Center);
            flow_box.set_valign(gtk::Align::Center);

            for (index, item) in items.iter().enumerate() {
                let child = self.build_multi_item(item, index);
                flow_box.append(&child);
            }

            imp.preview_box.append(&flow_box);
        }
    }

    fn build_single_item(&self, item: &Rc<PendingItem>) -> gtk::Widget {
        match item.kind {
            SendMediaKind::Photo => {
                let preview = self.build_photo_preview(item, SINGLE_PREVIEW_MAX_HEIGHT, false);
                self.wrap_media_preview(&preview, 0).upcast()
            }
            SendMediaKind::Video => {
                let preview = self.build_video_preview(item, true);
                self.wrap_media_preview(&preview, 0).upcast()
            }
            SendMediaKind::Document => {
                let card = self.build_document_card(item, false);
                card.set_halign(gtk::Align::Center);
                card.upcast()
            }
        }
    }

    fn build_multi_item(&self, item: &Rc<PendingItem>, index: usize) -> gtk::Widget {
        if item.kind == SendMediaKind::Document {
            return self.build_document_card(item, true).upcast();
        }

        let container = gtk::Box::new(gtk::Orientation::Vertical, 6);
        container.set_halign(gtk::Align::Center);
        container.set_valign(gtk::Align::Center);

        let preview: gtk::Widget = match item.kind {
            SendMediaKind::Photo => {
                let preview = self.build_photo_preview(item, TILE_PREVIEW_MAX_HEIGHT, true);
                self.wrap_media_preview(&preview, index).upcast()
            }
            SendMediaKind::Video => {
                let preview = self.build_video_preview(item, false);
                self.wrap_media_preview(&preview, index).upcast()
            }
            SendMediaKind::Document => unreachable!(),
        };

        container.append(&preview);

        let name_label = gtk::Label::new(Some(&item.display_name));
        name_label.set_ellipsize(pango::EllipsizeMode::Middle);
        name_label.set_max_width_chars(24);
        name_label.add_css_class("caption");
        name_label.add_css_class("dim-label");
        container.append(&name_label);

        container.upcast()
    }

    fn build_photo_preview(
        &self,
        item: &Rc<PendingItem>,
        max_height: i32,
        tile: bool,
    ) -> gtk::Widget {
        match gdk::Texture::from_filename(&item.path) {
            Ok(texture) => {
                let width = texture.width();
                let height = texture.height();

                item.width.set(width);
                item.height.set(height);
                item.ready.set(true);

                let picture = ui::MediaPicture::default();
                picture.set_max_height(max_height);
                picture.set_paintable(Some(&texture));

                let aspect_ratio = width as f64 / height.max(1) as f64;

                if tile {
                    picture.set_aspect_ratio(aspect_ratio.clamp(0.5, 2.0));
                    picture.set_content_fit(gtk::ContentFit::Cover);
                } else {
                    picture.set_aspect_ratio(aspect_ratio);
                    picture.set_content_fit(gtk::ContentFit::Contain);
                    picture.set_backdrop(Some(&texture));
                }

                picture.upcast()
            }
            Err(err) => {
                log::warn!("Error loading an image: {err:?}");
                item.failed.set(true);
                item.ready.set(false);
                self.build_failed_media(item, "image-missing-symbolic")
                    .upcast()
            }
        }
    }

    fn build_video_preview(&self, item: &Rc<PendingItem>, single: bool) -> gtk::Widget {
        let media_file = gtk::MediaFile::new();

        let prepared_item = item.clone();
        media_file.connect_notify_local(
            Some("prepared"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |media_file, _| {
                    if !media_file.is_prepared() {
                        return;
                    }

                    let width = media_file.intrinsic_width();
                    let height = media_file.intrinsic_height();

                    if width <= 0 || height <= 0 {
                        prepared_item.failed.set(true);
                        prepared_item.ready.set(false);
                        obj.update_send_button();
                        obj.show_toast(gettext_f(
                            "Failed to load video {file_name}",
                            &[("file_name", &prepared_item.display_name)],
                        ));
                        return;
                    }

                    let duration = media_file.duration();
                    prepared_item.width.set(width);
                    prepared_item.height.set(height);
                    prepared_item
                        .duration
                        .set(((duration + 999_999) / 1_000_000).max(1) as i32);
                    prepared_item.ready.set(true);
                    obj.update_send_button();
                }
            ),
        );

        let error_item = item.clone();
        media_file.connect_notify_local(
            Some("error"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |media_file, _| {
                    if media_file.error().is_none() || error_item.failed.get() {
                        return;
                    }

                    error_item.failed.set(true);
                    error_item.ready.set(false);
                    obj.update_send_button();
                    obj.show_toast(gettext_f(
                        "Failed to load video {file_name}",
                        &[("file_name", &error_item.display_name)],
                    ));
                }
            ),
        );

        media_file.set_filename(Some(&item.path));
        self.imp()
            .video_media_files
            .borrow_mut()
            .push(media_file.clone());

        if single {
            let video = gtk::Video::new();
            video.set_media_stream(Some(&media_file));
            video.set_autoplay(false);
            video.set_size_request(480, 320);
            video.set_halign(gtk::Align::Center);
            video.set_valign(gtk::Align::Center);
            video.upcast()
        } else {
            let tile = gtk::Box::new(gtk::Orientation::Vertical, 6);
            tile.add_css_class("card");
            tile.set_size_request(150, 120);
            tile.set_halign(gtk::Align::Center);
            tile.set_valign(gtk::Align::Center);

            let icon = gtk::Image::from_icon_name("video-x-generic-symbolic");
            icon.set_pixel_size(48);
            icon.set_halign(gtk::Align::Center);
            icon.set_valign(gtk::Align::Center);
            icon.set_vexpand(true);
            tile.append(&icon);

            tile.upcast()
        }
    }

    fn build_failed_media(&self, item: &Rc<PendingItem>, icon_name: &str) -> gtk::Box {
        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
        box_.add_css_class("card");
        box_.set_size_request(260, 150);
        box_.set_halign(gtk::Align::Center);
        box_.set_valign(gtk::Align::Center);

        let icon = gtk::Image::from_icon_name(icon_name);
        icon.set_pixel_size(48);
        icon.set_vexpand(true);
        icon.set_valign(gtk::Align::End);
        box_.append(&icon);

        let name_label = gtk::Label::new(Some(&item.display_name));
        name_label.set_ellipsize(pango::EllipsizeMode::Middle);
        name_label.set_max_width_chars(24);
        box_.append(&name_label);

        let error_label = gtk::Label::new(Some(&gettext("Preview unavailable")));
        error_label.add_css_class("caption");
        error_label.add_css_class("dim-label");
        box_.append(&error_label);

        box_
    }

    fn build_document_card(&self, item: &Rc<PendingItem>, compact: bool) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        card.add_css_class("card");
        card.set_size_request(if compact { 220 } else { 380 }, -1);

        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let padding = if compact { 8 } else { 14 };
        content.set_margin_top(padding);
        content.set_margin_bottom(padding);
        content.set_margin_start(padding + 4);
        content.set_margin_end(padding + 4);
        card.append(&content);

        let content_type = if item.content_type.is_empty() {
            gio::content_type_guess(Some(&item.display_name), None)
                .0
                .to_string()
        } else {
            item.content_type.clone()
        };
        let icon = gio::content_type_get_icon(&content_type);
        let image = gtk::Image::from_gicon(&icon);
        image.set_pixel_size(if compact { 32 } else { 48 });
        image.set_valign(gtk::Align::Center);
        content.append(&image);

        let text_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text_box.set_hexpand(true);
        text_box.set_valign(gtk::Align::Center);

        let name_label = gtk::Label::new(Some(&item.display_name));
        name_label.set_xalign(0.0);
        name_label.set_ellipsize(pango::EllipsizeMode::Middle);
        text_box.append(&name_label);

        let size_label = gtk::Label::new(Some(&glib::format_size(item.size)));
        size_label.set_xalign(0.0);
        size_label.add_css_class("caption");
        size_label.add_css_class("dim-label");
        size_label.add_css_class("numeric");
        text_box.append(&size_label);

        content.append(&text_box);

        card
    }

    fn wrap_media_preview(&self, content: &impl IsA<gtk::Widget>, index: usize) -> gtk::Overlay {
        let spoiler_overlay = ui::SpoilerOverlay::new();
        spoiler_overlay.set_child(content);

        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&spoiler_overlay));

        let badge = gtk::Image::from_icon_name("view-conceal-symbolic");
        badge.add_css_class("osd-indicator");
        badge.set_pixel_size(18);
        badge.set_halign(gtk::Align::End);
        badge.set_valign(gtk::Align::Start);
        badge.set_can_target(false);
        badge.set_visible(false);
        overlay.add_overlay(&badge);

        self.imp().spoiler_uis.borrow_mut()[index] = Some(SpoilerUi {
            spoiler_overlay,
            badge,
        });

        self.add_spoiler_context_menu(&overlay, index);

        overlay
    }

    fn add_spoiler_context_menu(&self, target: &gtk::Overlay, index: usize) {
        let gesture = gtk::GestureClick::builder()
            .button(3)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();

        gesture.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, x, y| {
                let Some(target) = gesture.widget() else {
                    return;
                };

                gesture.set_state(gtk::EventSequenceState::Claimed);
                obj.show_spoiler_menu(&target, index, x, y);
            }
        ));

        target.add_controller(gesture);
    }

    fn show_spoiler_menu(&self, target: &gtk::Widget, index: usize, x: f64, y: f64) {
        let Some(item) = self.imp().items.borrow().get(index).cloned() else {
            return;
        };
        if item.kind == SendMediaKind::Document {
            return;
        }

        let has_spoiler = item.has_spoiler.get();
        let label = if has_spoiler {
            gettext("Disable Spoiler")
        } else {
            gettext("Hide with Spoiler")
        };

        let popover = gtk::Popover::new();
        popover.set_has_arrow(false);
        popover.set_autohide(true);

        let button = gtk::Button::with_label(&label);
        button.add_css_class("flat");
        button.set_margin_top(6);
        button.set_margin_bottom(6);
        button.set_margin_start(6);
        button.set_margin_end(6);
        popover.set_child(Some(&button));

        popover.set_parent(target);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));

        button.connect_clicked(clone!(
            #[weak]
            popover,
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.set_item_spoiler(index, !has_spoiler);
                popover.popdown();
            }
        ));

        popover.connect_closed(|popover| {
            popover.unparent();
        });

        popover.popup();
    }

    fn set_item_spoiler(&self, index: usize, has_spoiler: bool) {
        let Some(item) = self.imp().items.borrow().get(index).cloned() else {
            return;
        };
        if item.kind == SendMediaKind::Document {
            return;
        }

        item.has_spoiler.set(has_spoiler);

        if let Some(Some(ui)) = self.imp().spoiler_uis.borrow().get(index) {
            ui.spoiler_overlay.set_hidden(has_spoiler);
            ui.badge.set_visible(has_spoiler);
        }
    }

    fn update_send_button(&self) {
        let imp = self.imp();
        let all_ready = {
            let items = imp.items.borrow();
            !items.is_empty() && items.iter().all(|item| item.ready.get())
        };

        imp.send_button
            .set_sensitive(all_ready && !imp.is_sending.get());
    }

    fn show_toast(&self, title: impl Into<String>) {
        self.imp().toast_overlay.add_toast(
            adw::Toast::builder()
                .title(title.into())
                .timeout(3)
                .priority(adw::ToastPriority::High)
                .build(),
        );
    }

    fn show_emoji_chooser(&self, parent: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        let mut emoji_chooser = imp.emoji_chooser.borrow_mut();
        if emoji_chooser.is_none() {
            let chooser = gtk::EmojiChooser::new();
            chooser.set_parent(parent);
            chooser.connect_emoji_picked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, emoji| {
                    obj.imp().caption_entry.insert_at_cursor(emoji);
                }
            ));
            chooser.connect_hide(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.imp().caption_entry.grab_focus();
                }
            ));
            *emoji_chooser = Some(chooser);
        }
        emoji_chooser.as_ref().unwrap().popup();
    }

    async fn send_message(&self) {
        let imp = self.imp();
        if imp.is_sending.get() {
            return;
        }

        let items = imp.items.borrow().clone();
        if items.is_empty() || items.iter().any(|item| !item.ready.get()) {
            return;
        }

        let Some(chat) = imp.chat.upgrade() else {
            return;
        };

        imp.is_sending.set(true);
        imp.caption_entry.set_sensitive(false);
        imp.send_button.set_label(&gettext("Sending…"));
        self.update_send_button();

        let caption = imp.caption_entry.as_markdown().await;
        let contents: Vec<tdlib::enums::InputMessageContent> = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let item_caption = if index == 0 { caption.clone() } else { None };
                build_message_content(item, item_caption)
            })
            .collect();

        let reply_to_id = imp.reply_to.get().copied().unwrap_or(0);
        let reply_to = if reply_to_id != 0 {
            Some(tdlib::enums::InputMessageReplyTo::Message(
                tdlib::types::InputMessageReplyToMessage {
                    message_id: reply_to_id,
                    quote: None,
                    checklist_task_id: 0,
                },
            ))
        } else {
            None
        };

        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        let topic_id = imp.topic.upgrade().map(|topic| topic.message_topic());

        let mut result = Ok(());
        let mut contents = contents.into_iter();

        loop {
            let mut chunk: Vec<tdlib::enums::InputMessageContent> =
                contents.by_ref().take(10).collect();
            if chunk.is_empty() {
                break;
            }

            let batch_result = if chunk.len() == 1 {
                tdlib::functions::send_message(
                    chat_id,
                    topic_id.clone(),
                    reply_to.clone(),
                    None,
                    chunk.remove(0),
                    client_id,
                )
                .await
                .map(|_| ())
            } else {
                tdlib::functions::send_message_album(
                    chat_id,
                    topic_id.clone(),
                    reply_to.clone(),
                    None,
                    chunk,
                    client_id,
                )
                .await
                .map(|_| ())
            };

            if let Err(err) = batch_result {
                result = Err(err);
                break;
            }
        }

        match result {
            Ok(()) => self.close(),
            Err(err) => {
                log::warn!("Error sending media: {err:?}");
                imp.is_sending.set(false);
                imp.caption_entry.set_sensitive(true);
                imp.send_button.set_label(&gettext("Send"));
                self.update_send_button();
                self.show_toast(err.message);
            }
        }
    }
}

fn build_message_content(
    item: &PendingItem,
    caption: Option<tdlib::types::FormattedText>,
) -> tdlib::enums::InputMessageContent {
    use tdlib::enums::InputFile;
    use tdlib::enums::InputMessageContent;
    use tdlib::types::*;

    let file = InputFile::Local(InputFileLocal {
        path: item.path.clone(),
    });

    match item.kind {
        SendMediaKind::Photo => InputMessageContent::InputMessagePhoto(InputMessagePhoto {
            photo: file,
            thumbnail: None,
            added_sticker_file_ids: vec![],
            width: item.width.get(),
            height: item.height.get(),
            caption,
            show_caption_above_media: false,
            self_destruct_type: None,
            has_spoiler: item.has_spoiler.get(),
        }),
        SendMediaKind::Video => InputMessageContent::InputMessageVideo(InputMessageVideo {
            video: file,
            thumbnail: None,
            cover: None,
            start_timestamp: 0,
            added_sticker_file_ids: vec![],
            duration: item.duration.get(),
            width: item.width.get(),
            height: item.height.get(),
            supports_streaming: true,
            caption,
            show_caption_above_media: false,
            self_destruct_type: None,
            has_spoiler: item.has_spoiler.get(),
        }),
        SendMediaKind::Document => {
            InputMessageContent::InputMessageDocument(InputMessageDocument {
                document: file,
                thumbnail: None,
                disable_content_type_detection: true,
                caption,
            })
        }
    }
}
