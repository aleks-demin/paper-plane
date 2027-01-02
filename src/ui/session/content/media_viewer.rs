use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::iter;
use std::path::Path;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use gtk::pango;
use gtk::CompositeTemplate;

use super::super::playback_manager;
use super::media_viewer_page::MediaViewerPage;
use crate::model;
use crate::rich_text;
use crate::rich_text::RichText;
use crate::strings;
use crate::types::MessageId;
use crate::ui;
use crate::ui::RichTextLabel;
use crate::ui::ScaleRevealer;
use crate::ui::Session;
use crate::utils;

/// The number of media messages requested per search when older media is
/// loaded.
const MEDIA_PAGE_SIZE: i32 = 50;

/// How many pages from the beginning of the loaded media the next batch of
/// older media is fetched at the latest.
const PRELOAD_AHEAD: usize = 3;

/// How many pages are kept alive on each side of the displayed one.
const PAGE_WINDOW: usize = 2;

/// The duration of the animation that fades the background, in ms.
const ANIMATION_DURATION: u32 = 250;

/// How long the chrome stays visible without user activity, in ms.
const INACTIVITY_TIMEOUT_MS: u64 = 2500;

/// An item shown by the media viewer.
#[derive(Debug, Clone)]
pub(crate) enum ViewerItem {
    /// A photo, identified by the file of its full-resolution version.
    Photo {
        file: tdlib::types::File,
        /// A low-resolution preview shown while the photo is decoded or
        /// downloaded.
        placeholder: Option<gdk::Texture>,
        /// The aspect ratio (width over height) of the photo, if known.
        aspect_ratio: Option<f64>,
    },
    /// A video or an animation (GIF), identified by the file of its media.
    Video {
        file: tdlib::types::File,
        /// A low-resolution preview shown while the video is decoded or
        /// downloaded.
        placeholder: Option<gdk::Texture>,
        /// Whether the item is an animation, which loops and stays muted.
        is_animation: bool,
        /// The original file name, if known from the message.
        file_name: String,
        /// The MIME type of the original file, if known from the message.
        mime_type: String,
        /// The aspect ratio (width over height) of the video, if known.
        aspect_ratio: Option<f64>,
        /// The high-resolution preview thumbnail of the video, if any.
        thumbnail: Option<tdlib::types::Thumbnail>,
    },
}

/// An entry of the media viewer: an item together with the id of the message
/// it belongs to and the metadata displayed in the chrome.
#[derive(Debug, Clone)]
pub(crate) struct ViewerEntry {
    pub(crate) item: ViewerItem,
    pub(crate) message_id: MessageId,
    /// The display name of the sender of the message.
    pub(crate) sender_name: String,
    /// The `User` or `Chat` to show as the sender avatar, if any.
    pub(crate) sender_avatar: Option<glib::Object>,
    /// The date of the message, as a Unix timestamp.
    pub(crate) date: i32,
    /// The caption of the message.
    pub(crate) caption: RichText,
}

impl ViewerEntry {
    /// Builds an entry without message metadata, for messages that don't have
    /// a regular `model::Message`, such as sponsored messages.
    pub(crate) fn new(item: ViewerItem, message_id: MessageId) -> Self {
        Self {
            item,
            message_id,
            sender_name: String::new(),
            sender_avatar: None,
            date: 0,
            caption: RichText::default(),
        }
    }

    /// Builds an entry from a message and its viewer item.
    pub(crate) fn from_message(message: &model::Message, item: ViewerItem) -> Self {
        let sender = message.sender();
        let sender_name = strings::message_sender(&sender, false);
        let sender_avatar = match sender {
            model::MessageSender::User(user) => Some(user.upcast()),
            model::MessageSender::Chat(chat) => Some(chat.upcast()),
        };

        let caption = match &message.content().0 {
            tdlib::enums::MessageContent::MessagePhoto(data) => rich_text::parse(&data.caption),
            tdlib::enums::MessageContent::MessageVideo(data) => rich_text::parse(&data.caption),
            tdlib::enums::MessageContent::MessageAnimation(data) => rich_text::parse(&data.caption),
            _ => RichText::default(),
        };

        Self {
            item,
            message_id: message.id(),
            sender_name,
            sender_avatar,
            date: message.date(),
            caption,
        }
    }
}

impl ViewerItem {
    /// Builds the viewer item of the given message.
    ///
    /// Returns `None` for messages without viewable media content.
    pub(crate) fn from_message(message: &model::Message) -> Option<Self> {
        let content = message.content();

        match &content.0 {
            tdlib::enums::MessageContent::MessagePhoto(data) => {
                let photo_size = data.photo.sizes.last()?;
                Some(Self::Photo {
                    file: photo_size.photo.clone(),
                    placeholder: data
                        .photo
                        .minithumbnail
                        .as_ref()
                        .and_then(utils::texture_from_minithumbnail),
                    aspect_ratio: aspect_ratio(photo_size.width, photo_size.height),
                })
            }
            tdlib::enums::MessageContent::MessageVideo(data) => Some(Self::Video {
                file: data.video.video.clone(),
                placeholder: data
                    .video
                    .minithumbnail
                    .as_ref()
                    .and_then(utils::texture_from_minithumbnail),
                is_animation: false,
                file_name: data.video.file_name.clone(),
                mime_type: data.video.mime_type.clone(),
                aspect_ratio: aspect_ratio(data.video.width, data.video.height),
                thumbnail: data.video.thumbnail.clone(),
            }),
            tdlib::enums::MessageContent::MessageAnimation(data) => Some(Self::Video {
                file: data.animation.animation.clone(),
                placeholder: data
                    .animation
                    .minithumbnail
                    .as_ref()
                    .and_then(utils::texture_from_minithumbnail),
                is_animation: true,
                file_name: data.animation.file_name.clone(),
                mime_type: data.animation.mime_type.clone(),
                aspect_ratio: aspect_ratio(data.animation.width, data.animation.height),
                thumbnail: data.animation.thumbnail.clone(),
            }),
            _ => None,
        }
    }

    /// The aspect ratio (width over height) of this item, if known.
    pub(crate) fn aspect_ratio(&self) -> Option<f64> {
        match self {
            Self::Photo { aspect_ratio, .. } | Self::Video { aspect_ratio, .. } => *aspect_ratio,
        }
    }

    /// The file of this item.
    pub(crate) fn file(&self) -> &tdlib::types::File {
        match self {
            Self::Photo { file, .. } | Self::Video { file, .. } => file,
        }
    }

    /// The low-resolution preview of this item, if any.
    pub(crate) fn placeholder(&self) -> Option<&gdk::Texture> {
        match self {
            Self::Photo { placeholder, .. } | Self::Video { placeholder, .. } => {
                placeholder.as_ref()
            }
        }
    }

    /// The file name to suggest when saving this item.
    pub(crate) fn suggested_file_name(&self, local_path: Option<&str>) -> String {
        let timestamp = current_timestamp();
        let path_extension = local_path.and_then(extension_from_path);

        match self {
            Self::Photo { .. } => {
                let extension = path_extension.unwrap_or_else(|| "jpg".to_string());
                format!("photo_{timestamp}.{extension}")
            }
            Self::Video {
                is_animation,
                file_name,
                mime_type,
                ..
            } => {
                let fallback_extension = extension_from_mime_type(mime_type)
                    .or(path_extension)
                    .unwrap_or_else(|| "mp4".to_string());

                if let Some(name) = sanitized_file_name(file_name) {
                    if Path::new(&name).extension().is_some() {
                        return name;
                    }
                    return format!("{name}.{fallback_extension}");
                }

                let prefix = if *is_animation { "animation" } else { "video" };
                format!("{prefix}_{timestamp}.{fallback_extension}")
            }
        }
    }
}

/// The current local date and time formatted for file names.
fn current_timestamp() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|date_time| date_time.format("%Y-%m-%d %H.%M.%S").ok())
        .map(|timestamp| timestamp.to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Returns the given file name if it is a valid non-empty base name.
fn sanitized_file_name(name: &str) -> Option<String> {
    let name = Path::new(name.trim()).file_name()?.to_str()?.trim();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    Some(name.to_string())
}

/// The lowercase extension of the given path, if any.
fn extension_from_path(path: &str) -> Option<String> {
    Path::new(path)
        .extension()?
        .to_str()
        .filter(|extension| !extension.is_empty())
        .map(str::to_lowercase)
}

/// The file extension corresponding to the given MIME type, if known.
fn extension_from_mime_type(mime_type: &str) -> Option<String> {
    let (_, subtype) = mime_type.split_once('/')?;
    let subtype = subtype.trim();

    if subtype.is_empty()
        || !subtype
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }

    let extension = match subtype {
        "jpeg" => "jpg",
        "svg+xml" => "svg",
        other => other,
    };
    Some(extension.to_lowercase())
}

/// Returns the aspect ratio of the given dimensions, if both are positive.
fn aspect_ratio(width: i32, height: i32) -> Option<f64> {
    (width > 0 && height > 0).then(|| width as f64 / height as f64)
}

/// Builds the viewer item of the given message for the media stream.
fn stream_item(message: &model::Message) -> Option<ViewerItem> {
    match ViewerItem::from_message(message) {
        Some(ViewerItem::Video {
            is_animation: true, ..
        }) => None,
        item => item,
    }
}

/// Collects the entries of the media messages of the loaded history of the
/// given chat that are newer than the message with the given id, in
/// chronological order.
fn collect_newer_entries(chat: &model::Chat, anchor_newest_id: MessageId) -> Vec<ViewerEntry> {
    let Some(history) = chat.history() else {
        return Vec::new();
    };

    let mut entries = Vec::new();

    for i in (0..history.n_items()).rev() {
        let Some(item) = history.item(i).and_downcast::<model::ChatHistoryItem>() else {
            continue;
        };

        let Some(message) = item.message() else {
            continue;
        };

        if message.media_album_id() != 0 {
            let Some(album) = message.media_album() else {
                continue;
            };

            entries.extend(album.messages().into_iter().filter_map(|message| {
                if message.id() <= anchor_newest_id {
                    return None;
                }

                stream_item(&message).map(|item| ViewerEntry::from_message(&message, item))
            }));
        } else {
            if message.id() <= anchor_newest_id {
                continue;
            }

            entries
                .extend(stream_item(message).map(|item| ViewerEntry::from_message(message, item)));
        }
    }

    entries
}

/// Formats the given number of seconds as `m:ss`.
fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as i64;
    format!("{}:{:02}", total / 60, total % 60)
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/media_viewer.ui")]
    pub(crate) struct MediaViewer {
        #[template_child]
        pub(super) revealer: TemplateChild<ScaleRevealer>,
        #[template_child]
        pub(super) carousel: TemplateChild<adw::Carousel>,
        #[template_child]
        pub(super) previous_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) next_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) previous_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) next_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) top_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) bottom_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) header_bar: TemplateChild<adw::HeaderBar>,
        #[template_child]
        pub(super) sender_avatar: TemplateChild<ui::Avatar>,
        #[template_child]
        pub(super) window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) save_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) save_progress: TemplateChild<ui::CircularProgressBar>,
        #[template_child]
        pub(super) caption_clamp: TemplateChild<adw::Clamp>,
        #[template_child]
        pub(super) caption_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) image_pill: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) zoom_reset_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) video_pill: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) play_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) elapsed_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) seek_scale: TemplateChild<gtk::Scale>,
        #[template_child]
        pub(super) remaining_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) fullscreen_button: TemplateChild<gtk::Button>,
        /// The session this viewer belongs to.
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        /// The chat whose media is browsed by this viewer.
        pub(super) chat: glib::WeakRef<model::Chat>,
        /// The entries shown by the viewer, in chronological order.
        pub(super) entries: RefCell<Vec<ViewerEntry>>,
        /// The live page of each entry, if any.
        pub(super) pages: RefCell<Vec<Option<MediaViewerPage>>>,
        /// The pages that were recycled and can be reused.
        pub(super) pool: RefCell<Vec<MediaViewerPage>>,
        /// Whether the live pages are currently being reconciled.
        pub(super) is_reconciling: Cell<bool>,
        pub(super) oldest_message_id: Cell<MessageId>,
        pub(super) next_older_id: Cell<MessageId>,
        pub(super) has_more: Cell<bool>,
        pub(super) is_fetching: Cell<bool>,
        pub(super) active_index: Cell<usize>,
        pub(super) active_page: glib::WeakRef<MediaViewerPage>,
        pub(super) closed: Cell<bool>,
        pub(super) open_generation: Cell<u64>,
        pub(super) fade_animation: OnceCell<adw::TimedAnimation>,
        /// The caption widget added to the template's caption box.
        pub(super) caption_label: OnceCell<RichTextLabel>,
        /// Whether the chrome is currently revealed.
        pub(super) chrome_revealed: Cell<bool>,
        /// The pending inactivity timer.
        pub(super) inactivity_source: RefCell<Option<glib::SourceId>>,
        pub(super) previous_available: Cell<bool>,
        pub(super) next_available: Cell<bool>,
        /// Whether the carousel is currently between pages (swiping/settling).
        pub(super) is_swiping: Cell<bool>,
        /// Whether we entered fullscreen ourselves and must restore it on close.
        pub(super) entered_fullscreen: Cell<bool>,
        /// The last pointer position seen over the viewer.
        pub(super) pointer_position: Cell<(f64, f64)>,
        /// Motion events before this monotonic time are synthetic and must
        /// not reveal the chrome again, e.g. after hiding the chrome causes
        /// the pick target under a stationary pointer to change.
        pub(super) suppress_motion_until: Cell<i64>,
        /// Guard against seek scale feedback loops.
        pub(super) is_updating_seek: Cell<bool>,
        /// Whether the playback state handlers have been connected.
        pub(super) controls_connected: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaViewer {
        const NAME: &'static str = "PaplMediaViewer";
        type Type = super::MediaViewer;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            Self::bind_template(klass);

            klass.install_action("media-viewer.close", None, |viewer, _, _| {
                viewer.close();
            });
            klass.install_action("media-viewer.save", None, |viewer, _, _| {
                viewer.save_active_to_downloads();
            });
            klass.install_action("media-viewer.save-as", None, |viewer, _, _| {
                viewer.save_active_as();
            });
            klass.install_action("media-viewer.show-in-chat", None, |viewer, _, _| {
                viewer.show_in_chat();
            });
            klass.install_action("media-viewer.copy-image", None, |viewer, _, _| {
                viewer.copy_image();
            });
            klass.install_action("media-viewer.open-externally", None, |viewer, _, _| {
                viewer.open_externally();
            });
            klass.install_action("media-viewer.shared-media", None, |viewer, _, _| {
                viewer.show_shared_media();
            });
            klass.install_action("media-viewer.delete", None, |viewer, _, _| {
                viewer.delete_active();
            });
            klass.install_action("media-viewer.zoom-in", None, |viewer, _, _| {
                viewer.zoom_in();
            });
            klass.install_action("media-viewer.zoom-out", None, |viewer, _, _| {
                viewer.zoom_out();
            });
            klass.install_action("media-viewer.zoom-reset", None, |viewer, _, _| {
                viewer.reset_zoom();
            });
            klass.install_action("media-viewer.rotate", None, |viewer, _, _| {
                viewer.rotate();
            });
            klass.install_action("media-viewer.play-pause", None, |viewer, _, _| {
                viewer.toggle_pause();
            });
            klass.install_action("media-viewer.mute", None, |viewer, _, _| {
                viewer.toggle_muted();
            });
            klass.install_action("media-viewer.fullscreen", None, |viewer, _, _| {
                viewer.toggle_fullscreen();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MediaViewer {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            // Add the rich text caption widget to the template's caption box.
            let caption_label = RichTextLabel::new();
            caption_label.set_hexpand(true);
            caption_label.set_interactive(true);
            caption_label.add_label_class("media-viewer-caption-label");
            caption_label.inner().set_use_markup(true);
            caption_label.inner().set_wrap(true);
            caption_label
                .inner()
                .set_wrap_mode(pango::WrapMode::WordChar);
            caption_label.set_max_lines(3);
            caption_label
                .inner()
                .set_ellipsize(pango::EllipsizeMode::End);
            caption_label.inner().set_xalign(0.0);
            caption_label.inner().connect_activate_link(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, uri| obj.activate_caption_link(uri)
            ));
            self.caption_box
                .append(caption_label.upcast_ref::<gtk::Widget>());
            let _ = self.caption_label.set(caption_label);

            self.save_progress.set_visible(false);
            self.image_pill.set_visible(false);
            self.video_pill.set_visible(false);
            self.previous_revealer.set_reveal_child(false);
            self.next_revealer.set_reveal_child(false);
            self.top_revealer.set_reveal_child(false);
            self.bottom_revealer.set_reveal_child(false);

            // Keyboard shortcuts.
            let shortcut_controller = gtk::ShortcutController::new();
            shortcut_controller.set_scope(gtk::ShortcutScope::Local);
            let add_shortcut =
                |trigger: &str, action: std::sync::Arc<dyn Fn(&super::MediaViewer) + 'static>| {
                    let action = action.clone();
                    shortcut_controller.add_shortcut(gtk::Shortcut::new(
                        Some(gtk::ShortcutTrigger::parse_string(trigger).unwrap()),
                        Some(gtk::CallbackAction::new(move |widget, _| {
                            let Some(viewer) = widget.downcast_ref::<super::MediaViewer>() else {
                                return glib::Propagation::Proceed;
                            };
                            viewer.handle_user_activity();
                            action(viewer);
                            glib::Propagation::Stop
                        })),
                    ));
                };

            add_shortcut(
                "Escape",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.close()),
            );
            add_shortcut(
                "Left",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.navigate(-1)),
            );
            add_shortcut(
                "Right",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.navigate(1)),
            );
            add_shortcut(
                "space",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.toggle_pause()),
            );
            add_shortcut(
                "plus",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.zoom_in()),
            );
            add_shortcut(
                "equal",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.zoom_in()),
            );
            add_shortcut(
                "minus",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.zoom_out()),
            );
            add_shortcut(
                "0",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.reset_zoom()),
            );
            add_shortcut(
                "F11",
                std::sync::Arc::new(|viewer: &super::MediaViewer| viewer.toggle_fullscreen()),
            );
            add_shortcut(
                "<Control>s",
                std::sync::Arc::new(|viewer: &super::MediaViewer| {
                    viewer.save_active_to_downloads()
                }),
            );
            obj.add_controller(shortcut_controller);

            // Reveal the chrome when the pointer moves.
            let motion = gtk::EventControllerMotion::new();
            motion.connect_motion(clone!(
                #[weak]
                obj,
                move |_, x, y| {
                    let imp = obj.imp();
                    let previous = imp.pointer_position.get();
                    imp.pointer_position.set((x, y));

                    if glib::monotonic_time() < imp.suppress_motion_until.get() {
                        return;
                    }
                    // Ignore synthetic motion events emitted at the exact same
                    // position when the widget under the pointer changes.
                    if previous == (x, y) {
                        return;
                    }

                    obj.handle_user_activity();
                }
            ));
            motion.connect_leave(clone!(
                #[weak]
                obj,
                move |_| {
                    // Hiding the chrome changes the pick target under a
                    // stationary pointer and may emit synthetic crossing
                    // events; don't forget the real pointer position then.
                    if obj.imp().chrome_revealed.get() {
                        obj.imp().pointer_position.set((-1.0, -1.0));
                    }
                }
            ));
            obj.add_controller(motion);

            self.save_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.save_active_to_downloads();
                }
            ));

            self.previous_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.handle_user_activity();
                    obj.navigate(-1);
                }
            ));
            self.next_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.handle_user_activity();
                    obj.navigate(1);
                }
            ));

            self.seek_scale.connect_value_changed(clone!(
                #[weak]
                obj,
                move |scale| {
                    let imp = obj.imp();
                    if imp.is_updating_seek.get() {
                        return;
                    }
                    let Some(manager) = obj.playback_manager() else {
                        return;
                    };
                    if manager.is_prepared() && manager.is_seekable() {
                        manager.seek((scale.value() * 1_000_000.0) as i64);
                    }
                }
            ));

            self.carousel.connect_page_changed(clone!(
                #[weak]
                obj,
                move |_, index| {
                    obj.handle_page_changed(index);
                }
            ));
            self.carousel.connect_position_notify(clone!(
                #[weak]
                obj,
                move |carousel| {
                    let position = carousel.position();
                    let fractional = (position - position.round()).abs() > 0.01;
                    obj.imp().is_swiping.set(fractional);
                }
            ));

            self.revealer.connect_transition_done(clone!(
                #[weak]
                obj,
                move |revealer| {
                    if !revealer.reveal_child() {
                        obj.set_visible(false);
                        obj.release_pages();
                    }
                }
            ));
        }

        fn dispose(&self) {
            if let Some(source_id) = self.inactivity_source.borrow_mut().take() {
                source_id.remove();
            }

            if let Some(manager) = self.obj().playback_manager() {
                manager.stop();
            }

            self.dispose_template();
        }
    }

    impl WidgetImpl for MediaViewer {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.revealer.measure(gtk::Orientation::Vertical, width);

            let allocation = gtk::Allocation::new(0, 0, width, height);
            self.revealer.size_allocate(&allocation, baseline);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            if obj.width() <= 0 || obj.height() <= 0 {
                return;
            }

            if obj.is_visible() {
                let background_color = gdk::RGBA::new(0.0, 0.0, 0.0, 0.94);
                let bounds = graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32);
                snapshot.append_color(&background_color, &bounds);
            }

            obj.snapshot_child(&*self.revealer, snapshot);
        }
    }

    impl MediaViewer {
        /// The API to keep track of the animation that fades the background
        /// and the chrome in.
        pub(super) fn fade_animation(&self) -> &adw::TimedAnimation {
            self.fade_animation.get_or_init(|| {
                let obj = self.obj();
                let target = adw::CallbackAnimationTarget::new(clone!(
                    #[weak]
                    obj,
                    move |value| {
                        let imp = obj.imp();
                        imp.top_revealer.set_opacity(value);
                        imp.bottom_revealer.set_opacity(value);
                        obj.queue_draw();
                    }
                ));

                adw::TimedAnimation::new(&*obj, 0.0, 1.0, ANIMATION_DURATION, target)
            })
        }
    }
}

glib::wrapper! {
    pub(crate) struct MediaViewer(ObjectSubclass<imp::MediaViewer>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MediaViewer {
    /// Opens the media viewer on the given entries, starting at `index`.
    pub(crate) fn present(
        parent: &impl IsA<gtk::Widget>,
        chat: &model::Chat,
        entries: Vec<ViewerEntry>,
        index: usize,
    ) {
        if entries.is_empty() {
            return;
        }

        let Some(session) = parent
            .ancestor(Session::static_type())
            .and_downcast::<Session>()
        else {
            return;
        };

        session.show_media_viewer(parent, chat, entries, index);
    }

    /// Prepares the viewer to show the given entries, starting at `index`,
    /// and reveals it with a transition from `source_widget`.
    pub(crate) fn open(
        &self,
        source_widget: &impl IsA<gtk::Widget>,
        chat: &model::Chat,
        entries: Vec<ViewerEntry>,
        index: usize,
    ) {
        if entries.is_empty() {
            return;
        }

        let imp = self.imp();
        let session = chat.session_();

        imp.open_generation.set(imp.open_generation.get() + 1);
        imp.closed.set(false);
        imp.is_fetching.set(false);
        imp.is_swiping.set(false);

        if let Some(source_id) = imp.inactivity_source.borrow_mut().take() {
            source_id.remove();
        }

        if let Some(manager) = self.playback_manager() {
            manager.stop();
        }

        imp.session.set(Some(&session));
        imp.chat.set(Some(chat));

        if let Some(caption_label) = imp.caption_label.get() {
            caption_label.set_session(Some(session.clone()));
        }

        let anchor_newest_id = entries.iter().map(|entry| entry.message_id).max().unwrap();
        let prefix = collect_newer_entries(chat, anchor_newest_id);
        let index = index.min(entries.len() - 1);

        let anchor_oldest_id = entries.iter().map(|entry| entry.message_id).min().unwrap();
        imp.oldest_message_id.set(anchor_oldest_id);
        imp.next_older_id.set(anchor_oldest_id);
        imp.has_more.set(true);

        let recycled: Vec<MediaViewerPage> = imp.pages.borrow_mut().drain(..).flatten().collect();
        for page in recycled {
            page.unload();
            imp.carousel.remove(&page);
            imp.pool.borrow_mut().push(page);
        }

        *imp.entries.borrow_mut() = entries.into_iter().chain(prefix).collect();
        *imp.pages.borrow_mut() = vec![None; imp.entries.borrow().len()];
        imp.active_page.set(None);
        imp.active_index.set(index);

        self.reconcile_pages(&session);

        let page = imp
            .pages
            .borrow()
            .get(imp.active_index.get())
            .cloned()
            .flatten()
            .unwrap();
        imp.carousel.scroll_to(&page, false);

        self.display_item(imp.active_index.get());

        self.maybe_fetch_older();

        self.ensure_playback_handlers(&session);
        self.reveal(source_widget);
    }

    /// Releases every page and its decoded textures, e.g. after the viewer
    /// was closed.
    fn release_pages(&self) {
        let imp = self.imp();
        let pages: Vec<MediaViewerPage> = imp.pages.borrow_mut().drain(..).flatten().collect();
        for page in pages {
            page.unload();
            imp.carousel.remove(&page);
            imp.pool.borrow_mut().push(page);
        }
        imp.active_page.set(None);
    }

    /// Connects to the shared media stream state for the video controls.
    fn ensure_playback_handlers(&self, session: &model::ClientStateSession) {
        let imp = self.imp();
        if imp.controls_connected.replace(true) {
            return;
        }

        let _ = session;
        let Some(manager) = self.playback_manager() else {
            imp.controls_connected.set(false);
            return;
        };
        let media = manager.media_file();
        for signal in [
            "playing",
            "timestamp",
            "duration",
            "muted",
            "seekable",
            "prepared",
            "ended",
        ] {
            media.connect_notify_local(
                Some(signal),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| {
                        if obj.is_visible() {
                            obj.update_video_controls();
                        }
                    }
                ),
            );
        }
    }

    /// Reveals the viewer with a transition that starts at `source_widget`.
    fn reveal(&self, source_widget: &impl IsA<gtk::Widget>) {
        let imp = self.imp();

        self.set_visible(true);
        self.grab_focus();

        imp.revealer
            .set_source_widget(Some(source_widget.upcast_ref()));
        imp.revealer.set_reveal_child(true);

        imp.chrome_revealed.set(true);
        imp.top_revealer.set_reveal_child(true);
        imp.bottom_revealer.set_reveal_child(true);
        self.update_arrow_visibility();
        self.reset_inactivity_timer();

        let animation = imp.fade_animation();
        animation.set_value_from(0.0);
        animation.set_value_to(1.0);
        animation.play();
    }

    /// Closes the viewer, transitioning back to its source widget.
    pub(crate) fn close(&self) {
        let imp = self.imp();

        if imp.closed.get() {
            return;
        }

        imp.closed.set(true);

        if let Some(source_id) = imp.inactivity_source.borrow_mut().take() {
            source_id.remove();
        }

        if imp.entered_fullscreen.replace(false) {
            if let Some(window) = self
                .root()
                .and_then(|root| root.downcast::<gtk::Window>().ok())
            {
                if window.is_fullscreen() {
                    window.unfullscreen();
                }
            }
        }

        if let Some(page) = imp.active_page.upgrade() {
            page.deactivate();
        }

        imp.revealer.set_reveal_child(false);

        let animation = imp.fade_animation();
        animation.set_value_from(animation.value());
        animation.set_value_to(0.0);
        animation.play();
    }

    pub(crate) fn handle_user_activity(&self) {
        let imp = self.imp();
        if imp.closed.get() {
            return;
        }
        if !imp.chrome_revealed.get() {
            imp.chrome_revealed.set(true);
            imp.top_revealer.set_reveal_child(true);
            imp.bottom_revealer.set_reveal_child(true);
            self.update_arrow_visibility();
        }
        self.reset_inactivity_timer();
    }

    pub(crate) fn is_chrome_revealed(&self) -> bool {
        self.imp().chrome_revealed.get()
    }

    fn reset_inactivity_timer(&self) {
        let imp = self.imp();
        if let Some(source_id) = imp.inactivity_source.borrow_mut().take() {
            source_id.remove();
        }
        let source_id = glib::timeout_add_local_once(
            std::time::Duration::from_millis(INACTIVITY_TIMEOUT_MS),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    let imp = obj.imp();
                    imp.inactivity_source.borrow_mut().take();
                    if imp.closed.get() {
                        return;
                    }
                    // Keep the chrome revealed while the pointer rests over
                    // the header or the bottom controls.
                    let (_, y) = imp.pointer_position.get();
                    let height = obj.height() as f64;
                    if y >= 0.0 && (y <= 64.0 || y >= height - 140.0) {
                        obj.handle_user_activity();
                        return;
                    }
                    obj.set_chrome_revealed(false);
                }
            ),
        );
        *imp.inactivity_source.borrow_mut() = Some(source_id);
    }

    /// Toggles the chrome, e.g. on a tap on the media.
    pub(crate) fn toggle_chrome(&self) {
        let imp = self.imp();
        if imp.closed.get() {
            return;
        }
        self.set_chrome_revealed(!imp.chrome_revealed.get());
    }

    fn set_chrome_revealed(&self, revealed: bool) {
        let imp = self.imp();
        imp.chrome_revealed.set(revealed);
        imp.top_revealer.set_reveal_child(revealed);
        imp.bottom_revealer.set_reveal_child(revealed);
        self.update_arrow_visibility();

        if revealed {
            self.reset_inactivity_timer();
        } else {
            imp.suppress_motion_until
                .set(glib::monotonic_time() + 250_000);
            if let Some(source_id) = imp.inactivity_source.borrow_mut().take() {
                source_id.remove();
            }
        }
    }

    fn update_arrow_visibility(&self) {
        let imp = self.imp();
        let revealed = imp.chrome_revealed.get();
        imp.previous_revealer
            .set_reveal_child(revealed && imp.previous_available.get());
        imp.next_revealer
            .set_reveal_child(revealed && imp.next_available.get());
    }

    pub(crate) fn is_carousel_swiping(&self) -> bool {
        let imp = self.imp();
        if imp.is_swiping.get() {
            return true;
        }
        let position = imp.carousel.position();
        if (position - position.round()).abs() > 0.01 {
            return true;
        }
        let Some(active_page) = imp.active_page.upgrade() else {
            return true;
        };
        let current_index = (0..imp.carousel.n_pages()).find(|index| {
            imp.carousel
                .nth_page(*index)
                .downcast_ref::<MediaViewerPage>()
                .is_some_and(|page| page == &active_page)
        });
        match current_index {
            Some(index) => position.round() as u32 != index,
            None => true,
        }
    }

    fn save_active_to_downloads(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            page.save_to_downloads();
        }
    }

    fn save_active_as(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            page.save_as();
        }
    }

    fn zoom_in(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            if !page.is_video() {
                page.zoom_in();
            }
        }
    }

    fn zoom_out(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            if !page.is_video() {
                page.zoom_out();
            }
        }
    }

    fn reset_zoom(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            if !page.is_video() {
                page.reset_zoom();
            }
        }
    }

    fn rotate(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            if !page.is_video() {
                page.rotate_clockwise();
            }
        }
    }

    fn toggle_pause(&self) {
        let Some(page) = self.imp().active_page.upgrade() else {
            return;
        };
        if !page.is_video() {
            return;
        }
        if let Some(manager) = self.playback_manager() {
            if manager.is_prepared() {
                manager.toggle_pause();
            }
        }
    }

    fn toggle_muted(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            if page.is_animation() {
                return;
            }
        }
        if let Some(manager) = self.playback_manager() {
            manager.toggle_muted();
        }
    }

    fn toggle_fullscreen(&self) {
        let Some(window) = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
        else {
            return;
        };
        let imp = self.imp();
        if window.is_fullscreen() {
            window.unfullscreen();
            imp.entered_fullscreen.set(false);
        } else {
            window.fullscreen();
            imp.entered_fullscreen.set(true);
        }
        self.update_fullscreen_button();
    }

    fn update_fullscreen_button(&self) {
        let is_fullscreen = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
            .map(|window| window.is_fullscreen())
            .unwrap_or(false);
        let icon = if is_fullscreen {
            "view-restore-symbolic"
        } else {
            "view-fullscreen-symbolic"
        };
        self.imp().fullscreen_button.set_icon_name(icon);
    }

    fn show_in_chat(&self) {
        let imp = self.imp();
        let Some(entry) = imp.entries.borrow().get(imp.active_index.get()).cloned() else {
            return;
        };
        let Some(chat) = imp.chat.upgrade() else {
            return;
        };
        let Some(session_ui) = self
            .ancestor(Session::static_type())
            .and_downcast::<Session>()
        else {
            return;
        };
        self.close();
        session_ui.jump_to_message_in_chat(chat.id(), entry.message_id);
    }

    fn copy_image(&self) {
        let Some(page) = self.imp().active_page.upgrade() else {
            return;
        };
        if page.is_video() {
            utils::show_toast(self, gettext("Only photos can be copied"));
            return;
        }
        let Some(texture) = page.photo_texture() else {
            utils::show_toast(self, gettext("Failed to copy image"));
            return;
        };
        self.clipboard().set_texture(&texture);
        utils::show_toast(self, gettext("Image copied"));
    }

    fn open_externally(&self) {
        if let Some(page) = self.imp().active_page.upgrade() {
            page.open_externally();
        }
    }

    fn show_shared_media(&self) {
        let Some(chat) = self.imp().chat.upgrade() else {
            return;
        };
        let Some(window) = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
        else {
            return;
        };
        self.close();
        ui::ChatInfoWindow::new(&Some(window), &chat).present();
    }

    fn delete_active(&self) {
        let imp = self.imp();
        let Some(entry) = imp.entries.borrow().get(imp.active_index.get()).cloned() else {
            return;
        };
        let Some(chat) = imp.chat.upgrade() else {
            return;
        };
        let Some(message) = chat.message(entry.message_id) else {
            return;
        };
        let Some(window) = self
            .root()
            .and_then(|root| root.downcast::<gtk::Window>().ok())
        else {
            return;
        };

        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Delete Media"))
            .body(gettext("Do you want to delete this message?"))
            .build();
        dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
        dialog.set_default_response(Some("no"));
        dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

        dialog.choose(
            Some(&window),
            gio::Cancellable::NONE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |response| {
                    if response != "yes" {
                        return;
                    }
                    obj.close();
                    utils::spawn(async move {
                        if let Err(error) = message.delete(false).await {
                            log::warn!("Error deleting media message: {error:?}");
                        }
                    });
                }
            ),
        );
    }

    fn activate_caption_link(&self, uri: &str) -> glib::Propagation {
        if let Some(link) = rich_text::parse_internal_link(uri) {
            let Some(session) = self
                .ancestor(Session::static_type())
                .and_downcast::<Session>()
            else {
                return glib::Propagation::Stop;
            };
            match link {
                rich_text::InternalLink::Mention(username) => {
                    session.show_user_by_username(&username);
                }
                rich_text::InternalLink::User(user_id) => {
                    session.show_user_by_id(user_id);
                }
                rich_text::InternalLink::Hashtag(_) => {}
            }
            return glib::Propagation::Stop;
        }

        if uri.starts_with("http://") || uri.starts_with("https://") || uri.starts_with("tg://") {
            let Some(session) = self
                .ancestor(Session::static_type())
                .and_downcast::<Session>()
            else {
                return glib::Propagation::Stop;
            };
            session.open_telegram_link(uri);
            return glib::Propagation::Stop;
        }

        glib::Propagation::Proceed
    }

    /// Updates the video pill from the shared media stream.
    fn update_video_controls(&self) {
        let imp = self.imp();
        let Some(manager) = self.playback_manager() else {
            return;
        };

        let playing = manager.is_playing();
        imp.play_button.set_icon_name(if playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });

        let muted = manager.is_muted();
        imp.mute_button.set_icon_name(if muted {
            "audio-volume-muted-symbolic"
        } else {
            "audio-volume-high-symbolic"
        });

        let duration = manager.duration().max(0) as f64 / 1_000_000.0;
        let timestamp =
            manager.timestamp().max(0).min(manager.duration().max(0)) as f64 / 1_000_000.0;

        imp.elapsed_label.set_label(&format_time(timestamp));
        imp.remaining_label.set_label(&format!(
            "-{}",
            format_time((duration - timestamp).max(0.0))
        ));

        imp.is_updating_seek.set(true);
        let adjustment = imp.seek_scale.adjustment();
        adjustment.set_upper(duration.max(1.0));
        adjustment.set_step_increment(1.0);
        adjustment.set_page_increment(10.0);
        imp.seek_scale.set_value(timestamp);
        imp.seek_scale.set_sensitive(duration > 0.0);
        imp.is_updating_seek.set(false);

        self.update_fullscreen_button();
    }

    fn update_zoom_label(&self, percent: f64) {
        let imp = self.imp();
        let rounded = if percent >= 10.0 {
            percent.round() as i64
        } else {
            (percent * 10.0).round() as i64
        };
        let label = if percent >= 10.0 {
            format!("{rounded}%")
        } else {
            format!("{:.1}%", rounded as f64 / 10.0)
        };
        imp.zoom_reset_button.set_label(&label);
    }

    fn update_save_progress(&self, progress: f64) {
        let imp = self.imp();
        if progress >= 0.0 {
            imp.save_progress.set_percentage(progress.clamp(0.0, 1.0));
            imp.save_progress.set_visible(true);
        } else {
            imp.save_progress.set_visible(false);
        }
    }

    /// Updates the media controls for the active page.
    fn update_media_controls(&self) {
        let imp = self.imp();
        let Some(page) = imp.active_page.upgrade() else {
            return;
        };
        let is_video = page.is_video();
        imp.image_pill.set_visible(!is_video);
        imp.video_pill.set_visible(is_video);
        imp.mute_button
            .set_visible(is_video && !page.is_animation());
        if is_video {
            self.update_video_controls();
        } else {
            self.update_zoom_label(page.zoom_percentage());
        }
        self.update_save_progress(page.download_progress());
    }

    fn update_title(&self, index: usize) {
        let imp = self.imp();
        let Some(entry) = imp.entries.borrow().get(index).cloned() else {
            return;
        };

        let sender_name = if entry.sender_name.is_empty() {
            gettext("Media")
        } else {
            entry.sender_name.clone()
        };
        imp.window_title.set_title(&sender_name);

        imp.sender_avatar.set_item(entry.sender_avatar.clone());
        if entry.sender_name.is_empty() {
            imp.sender_avatar.set_visible(false);
        } else {
            imp.sender_avatar.set_visible(true);
        }

        let date = if entry.date > 0 {
            glib::DateTime::from_unix_utc(entry.date as i64)
                .and_then(|datetime| datetime.to_local())
                .and_then(|datetime| datetime.format("%b %e, %H:%M"))
                .map(|text| text.to_string())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let count = imp.entries.borrow().len();
        let index_text = format!("{} / {}", index + 1, count);
        let subtitle = if date.is_empty() {
            index_text
        } else {
            format!("{date} · {index_text}")
        };
        imp.window_title.set_subtitle(&subtitle);

        if let Some(caption_label) = imp.caption_label.get() {
            caption_label.set_rich_text(&entry.caption, None);
        }
        imp.caption_clamp
            .set_visible(!entry.caption.plain_text.is_empty());
    }

    /// Makes sure that a page exists for every entry within the window
    /// around the displayed one, and recycles the pages outside of it.
    fn reconcile_pages(&self, session: &model::ClientStateSession) {
        let imp = self.imp();

        if imp.closed.get() {
            return;
        }

        let count = imp.entries.borrow().len();
        if count == 0 {
            return;
        }

        imp.is_reconciling.set(true);

        let active = imp.active_index.get().min(count - 1);
        imp.active_index.set(active);

        let start = active.saturating_sub(PAGE_WINDOW);
        let end = (active + PAGE_WINDOW).min(count - 1);

        let recycled: Vec<MediaViewerPage> = {
            let mut pages = imp.pages.borrow_mut();
            let mut recycled = Vec::new();

            for (i, slot) in pages.iter_mut().enumerate() {
                if (i < start || i > end) && slot.is_some() {
                    recycled.push(slot.take().unwrap());
                }
            }

            recycled
        };

        for page in recycled {
            page.unload();
            imp.carousel.remove(&page);
            imp.pool.borrow_mut().push(page);
        }

        for i in start..=end {
            if imp.pages.borrow()[i].is_some() {
                continue;
            }

            let page = self.make_page(session, i);

            let position = imp.pages.borrow()[..i]
                .iter()
                .filter(|slot| slot.is_some())
                .count() as u32;
            imp.carousel.insert(&page, position as i32);

            imp.pages.borrow_mut()[i] = Some(page);
        }

        if let Some(selected) = imp.active_page.upgrade() {
            if let Some(index) = imp
                .pages
                .borrow()
                .iter()
                .position(|slot| slot.as_ref() == Some(&selected))
            {
                imp.active_index.set(index);
            }
        }

        imp.is_reconciling.set(false);

        self.update_navigation(imp.active_index.get());
    }

    /// Creates a page for the entry at the given index, reusing a recycled
    /// page if there is one.
    fn make_page(&self, session: &model::ClientStateSession, index: usize) -> MediaViewerPage {
        let imp = self.imp();
        let entry = imp.entries.borrow()[index].clone();
        let page = imp.pool.borrow_mut().pop().unwrap_or_else(|| {
            let page = MediaViewerPage::default();
            page.connect_zoom_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |page, percent| {
                    if obj.imp().active_page.upgrade().as_ref() == Some(&page) {
                        obj.update_zoom_label(percent);
                    }
                }
            ));
            page.connect_status_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |page, progress| {
                    if obj.imp().active_page.upgrade().as_ref() == Some(&page) {
                        obj.update_save_progress(progress);
                    }
                }
            ));
            page
        });

        page.set_item(session, entry.item, self.playback_manager().as_ref());

        page
    }

    /// The shared playback engine of the session this viewer belongs to.
    fn playback_manager(&self) -> Option<playback_manager::PlaybackManager> {
        self.ancestor(Session::static_type())
            .and_downcast::<Session>()
            .map(|session| session.playback_manager().clone())
    }

    /// Updates the navigation UI for the given index.
    fn update_navigation(&self, index: usize) {
        let imp = self.imp();
        let count = imp.entries.borrow().len();

        imp.previous_available.set(index > 0 || imp.has_more.get());
        imp.next_available.set(index + 1 < count);
        self.update_arrow_visibility();
    }

    /// Navigates to the next or previous item, if there is one.
    fn navigate(&self, delta: i32) {
        let imp = self.imp();

        let count = imp.entries.borrow().len() as i64;
        let index = imp.active_index.get() as i64 + delta as i64;

        if index < 0 {
            if delta < 0 {
                self.maybe_fetch_older();
            }

            return;
        }

        if index >= count {
            return;
        }

        let Some(page) = imp.pages.borrow().get(index as usize).cloned().flatten() else {
            return;
        };

        imp.carousel.scroll_to(&page, true);
    }

    /// Updates the navigation UI and displays the page the carousel settled
    /// on.
    fn handle_page_changed(&self, index: u32) {
        let imp = self.imp();

        imp.is_swiping.set(false);

        if imp.closed.get() || imp.is_reconciling.get() {
            return;
        }

        let widget = imp.carousel.nth_page(index);
        let Some(page) = widget.downcast_ref::<MediaViewerPage>() else {
            return;
        };

        let Some(entry_index) = imp
            .pages
            .borrow()
            .iter()
            .position(|slot| slot.as_ref() == Some(page))
        else {
            return;
        };

        if let Some(selected) = imp.active_page.upgrade() {
            if selected == *page {
                imp.active_index.set(entry_index);
                self.update_navigation(entry_index);
                self.maybe_preload(entry_index);

                return;
            }
        }

        self.update_navigation(entry_index);

        imp.active_index.set(entry_index);

        if let Some(session) = imp.session.upgrade() {
            self.reconcile_pages(&session);
        }

        self.display_item(entry_index);

        self.maybe_preload(entry_index);
    }

    /// Fetches the next batch of older media if the user is close to the
    /// beginning of the loaded media.
    fn maybe_preload(&self, index: usize) {
        let imp = self.imp();

        if imp.has_more.get() && index <= PRELOAD_AHEAD {
            self.maybe_fetch_older();
        }
    }

    /// Fetches the next batch of older media, if there may be one and none
    /// is being fetched already.
    fn maybe_fetch_older(&self) {
        let imp = self.imp();

        if imp.closed.get() || !imp.has_more.get() || imp.is_fetching.get() {
            return;
        }

        let Some(session) = imp.session.upgrade() else {
            return;
        };

        let Some(chat) = imp.chat.upgrade() else {
            return;
        };

        imp.is_fetching.set(true);

        let from_id = imp.next_older_id.get();
        let generation = imp.open_generation.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = chat.search_media_messages(from_id, MEDIA_PAGE_SIZE).await;

                let imp = obj.imp();

                if imp.closed.get() || imp.open_generation.get() != generation {
                    return;
                }

                imp.is_fetching.set(false);

                match result {
                    Ok(page) => obj.handle_media_page(&session, page),
                    Err(error) => {
                        log::warn!("Failed to search media messages: {error:?}");
                        imp.has_more.set(false);
                        obj.update_navigation(imp.active_index.get());
                    }
                }
            }
        ));
    }

    /// Adds the fetched page of media messages to the viewer.
    fn handle_media_page(&self, session: &model::ClientStateSession, page: model::MediaSearchPage) {
        let imp = self.imp();

        imp.has_more.set(page.next_from_message_id != 0);
        imp.next_older_id.set(page.next_from_message_id);

        let oldest_known_id = imp.oldest_message_id.get();
        let fetched: Vec<model::Message> = page
            .messages
            .into_iter()
            .filter(|message| message.id() < oldest_known_id)
            .collect();

        if fetched.is_empty() {
            self.update_navigation(imp.active_index.get());
            return;
        }

        if let Some(oldest) = fetched.last().map(|message| message.id()) {
            imp.oldest_message_id.set(oldest);
        }

        let new_entries: Vec<ViewerEntry> = fetched
            .iter()
            .filter_map(|message| {
                stream_item(message).map(|item| ViewerEntry::from_message(message, item))
            })
            .collect();

        if new_entries.is_empty() {
            self.update_navigation(imp.active_index.get());
            return;
        }

        let n_new = new_entries.len();
        imp.active_index.set(imp.active_index.get() + n_new);
        imp.entries
            .borrow_mut()
            .splice(0..0, new_entries.into_iter().rev());
        imp.pages
            .borrow_mut()
            .splice(0..0, iter::repeat_n(None, n_new));

        self.reconcile_pages(session);

        self.update_navigation(imp.active_index.get());
        self.update_title(imp.active_index.get());

        self.maybe_preload(imp.active_index.get());
    }

    /// Displays the item at the given index.
    fn display_item(&self, index: usize) {
        let imp = self.imp();

        if imp.closed.get() {
            return;
        }

        let Some(page) = imp.pages.borrow().get(index).cloned().flatten() else {
            return;
        };

        imp.active_index.set(index);

        if let Some(previous_page) = imp.active_page.upgrade() {
            if previous_page != page {
                previous_page.deactivate();
            }
        }
        imp.active_page.set(Some(&page));

        page.activate();

        self.update_title(index);
        self.update_media_controls();
    }
}
