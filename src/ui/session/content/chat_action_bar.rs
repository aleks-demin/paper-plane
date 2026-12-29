use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use anyhow::anyhow;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::expressions;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

static UPLOAD_COUNTER: AtomicU64 = AtomicU64::new(0);

const PHOTO_MIME_TYPES: &[&str] = &["image/png", "image/jpeg"];
const VIDEO_MIME_TYPES: &[&str] = &[
    "video/mp4",
    "video/webm",
    "video/ogg",
    "video/quicktime",
    "video/x-matroska",
    "video/x-msvideo",
    "video/mpeg",
    "video/3gpp",
];
const MEDIA_SUFFIXES: &[&str] = &[
    "png", "jpg", "jpeg", "mp4", "m4v", "mov", "mkv", "webm", "avi", "ogv", "mpg", "mpeg", "3gp",
];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ChatActionBarState {
    #[default]
    Composing,
    Replying(i64),
    Editing(i64, model::MessageEditKind, bool),
}

impl ChatActionBarState {
    fn replying(&self) -> i64 {
        match self {
            Self::Replying(message_id) => *message_id,
            _ => 0,
        }
    }
}

/// Snapshot of the draft inputs taken synchronously before the message entry or
/// action bar state is mutated by a chat/state switch.
struct DraftSnapshot {
    chat: model::Chat,
    topic: Option<model::ForumTopic>,
    reply_to_message_id: i64,
    formatted_text: Option<tdlib::types::FormattedText>,
    had_draft: bool,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/chat_action_bar.ui")]
    pub(crate) struct ChatActionBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) topic: glib::WeakRef<model::ForumTopic>,
        pub(super) chat_action_in_cooldown: Cell<bool>,
        pub(super) state: Cell<ChatActionBarState>,
        pub(super) emoji_chooser: RefCell<Option<gtk::EmojiChooser>>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) basic_group_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) supergroup_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) topic_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        #[template_child]
        pub(super) top_bar_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) top_bar_image: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) top_bar_title_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) top_bar_message_label_box: TemplateChild<gtk::Box>,
        pub(super) top_bar_message_label: RefCell<Option<ui::RichTextLabel>>,
        #[template_child]
        pub(super) message_entry: TemplateChild<ui::MessageEntry>,
        #[template_child]
        pub(super) send_message_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) attach_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub(super) restriction_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) action_bar_stack: TemplateChild<gtk::Stack>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatActionBar {
        const NAME: &'static str = "PaplChatActionBar";
        type Type = super::ChatActionBar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action(
                "chat-action-bar.cancel-action",
                None,
                move |widget, _, _| {
                    widget.cancel_action();
                },
            );
            klass.install_action_async(
                "chat-action-bar.attach-media",
                None,
                |widget, _, _| async move {
                    widget.attach(true).await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.attach-file",
                None,
                |widget, _, _| async move {
                    widget.attach(false).await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.send-message",
                None,
                |widget, _, _| async move {
                    if let ChatActionBarState::Editing(..) = widget.imp().state.get() {
                        widget.edit_message().await;
                    } else {
                        widget.send_text_message().await;
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.join-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    match tdlib::functions::join_chat(chat.id(), chat.session_().client_().id())
                        .await
                    {
                        Ok(_) => {
                            // Select chat recently joined by the user
                            utils::ancestor::<_, ui::Session>(&widget).select_chat(chat.id());
                        }
                        Err(e) => {
                            log::warn!("Failed to join chat: {e:?}");
                            utils::show_toast(
                                &widget,
                                gettext_f("Failed to join chat: {error}", &[("error", &e.message)]),
                            );
                        }
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.toggle-mute",
                None,
                |widget, _, _| async move {
                    widget.toggle_mute().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.unblock-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    if let model::ChatType::Private(user) = chat.chat_type() {
                        let message_sender =
                            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                                user_id: user.id(),
                            });
                        let result = tdlib::functions::set_message_sender_block_list(
                            message_sender,
                            None,
                            chat.session_().client_().id(),
                        )
                        .await;
                        if let Err(e) = result {
                            log::warn!("Failed to unblock user: {:?}", e);
                        }
                    }
                },
            )
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatActionBar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<model::ForumTopic>("topic")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.obj().set_chat(value.get().unwrap()),
                "topic" => self.obj().set_topic(value.get().unwrap()),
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

            let obj = self.obj();

            obj.layout_manager()
                .and_then(|l| l.downcast::<gtk::BoxLayout>().ok())
                .unwrap()
                .set_orientation(gtk::Orientation::Vertical);

            self.message_entry.connect_formatted_text_notify(clone!(
                #[weak]
                obj,
                move |message_entry, _| {
                    // Enable the send-message action only when the message entry contains
                    // at least one non-whitespace character
                    let should_enable = message_entry
                        .formatted_text()
                        .map(|f| f.0.text.contains(|c: char| !c.is_whitespace()))
                        .unwrap_or_default();
                    obj.action_set_enabled("chat-action-bar.send-message", should_enable);

                    // Send typing action
                    utils::spawn(clone!(
                        #[weak]
                        obj,
                        async move {
                            obj.send_chat_action(tdlib::enums::ChatAction::Typing).await;
                        }
                    ));
                }
            ));

            self.message_entry.connect_paste_clipboard(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.handle_paste_action();
                }
            ));

            self.message_entry.connect_emoji_button_press(clone!(
                #[weak]
                obj,
                move |_, button| {
                    obj.show_emoji_chooser(&button);
                }
            ));

            let top_bar_message_label = ui::RichTextLabel::new();
            let inner = top_bar_message_label.inner();
            inner.set_ellipsize(pango::EllipsizeMode::End);
            inner.set_xalign(0.0);
            inner.set_single_line_mode(true);
            top_bar_message_label.set_hexpand(true);
            self.top_bar_message_label_box
                .append(&top_bar_message_label);
            self.top_bar_message_label
                .replace(Some(top_bar_message_label));

            // The message entry is always empty at this point, so disable the
            // send-message action
            obj.action_set_enabled("chat-action-bar.send-message", false);

            self.message_entry.connect_activate(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.activate_action("chat-action-bar.send-message", None)
                        .unwrap()
                }
            ));

            self.message_entry.connect_edit_last_message(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.edit_last_message();
                }
            ));

            obj.create_signal_groups();
        }

        fn dispose(&self) {
            self.top_bar_revealer.unparent();
            self.action_bar_stack.unparent();
            if let Some(emoji_chooser) = self.emoji_chooser.take() {
                emoji_chooser.unparent();
            }
        }
    }

    impl WidgetImpl for ChatActionBar {}
}

glib::wrapper! {
    pub(crate) struct ChatActionBar(ObjectSubclass<imp::ChatActionBar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatActionBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatActionBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn create_signal_groups(&self) {
        let imp = self.imp();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("notification-settings"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("block-list"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("permissions"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        imp.chat_signal_group.set(chat_signal_group).unwrap();

        let basic_group_signal_group = glib::SignalGroup::new::<model::BasicGroup>();
        basic_group_signal_group.connect_notify_local(
            Some("status"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        imp.basic_group_signal_group
            .set(basic_group_signal_group)
            .unwrap();

        let supergroup_signal_group = glib::SignalGroup::new::<model::Supergroup>();
        supergroup_signal_group.connect_notify_local(
            Some("status"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        imp.supergroup_signal_group
            .set(supergroup_signal_group)
            .unwrap();

        let topic_signal_group = glib::SignalGroup::new::<model::ForumTopic>();
        for property in ["is-closed", "is-created-by-me", "notification-settings"] {
            topic_signal_group.connect_notify_local(
                Some(property),
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| {
                        obj.update_stack_page();
                    }
                ),
            );
        }
        imp.topic_signal_group.set(topic_signal_group).unwrap();
    }

    fn cancel_action(&self) {
        use ChatActionBarState::*;

        if let Editing(..) = self.imp().state.get() {
            // If we were editing, go back to the previous state by loading the
            // draft message if we have one, otherwise just reset everything
            // and go back to the "Composing" state.
            if let Some(draft_message) = self.chat().and_then(|c| c.draft_message()) {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }
        } else {
            // We were probably replying, so just go back to "Composing" state
            self.set_state(Composing);
        }
    }

    fn set_state(&self, state: ChatActionBarState) {
        let imp = self.imp();
        if imp.state.get() == state {
            return;
        }

        // If we were editing, reset the message entry
        if let ChatActionBarState::Editing(..) = imp.state.get() {
            self.imp().message_entry.set_formatted_text(None);
        }

        // If the new state is "Editing", save the current
        // message composition state as draft message first
        if let ChatActionBarState::Editing(..) = state {
            if let Some(chat) = self.chat() {
                self.spawn_save_draft(&chat);
            }
        }

        imp.state.set(state);

        self.update_top_bar();
        self.update_send_button();

        if let ChatActionBarState::Editing(message_id, ..) = state {
            self.load_message_to_edit(message_id);
        }
    }

    fn update_top_bar(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Composing => {
                imp.top_bar_title_label.set_text(None);
                if let Some(label) = imp.top_bar_message_label.borrow().as_ref() {
                    label.set_plain_text(None);
                }
                imp.top_bar_revealer.set_reveal_child(false);
            }
            Replying(message_id) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    // TODO: Make these labels auto update
                    imp.top_bar_title_label
                        .set_text(Some(&strings::message_sender(&message.sender(), true)));
                    if let Some(label) = imp.top_bar_message_label.borrow().as_ref() {
                        let preview = strings::message_content_preview(&message);
                        label.set_preview(&preview);
                    }
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    if let Some(label) = imp.top_bar_message_label.borrow().as_ref() {
                        label.set_plain_text(Some(&gettext("Deleted Message")));
                    }
                }

                imp.top_bar_image
                    .set_icon_name(Some("mail-reply-sender-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
            Editing(message_id, ..) => {
                // TODO: Use TDLib to retrieve the message if we don't have it locally
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    imp.top_bar_title_label
                        .set_text(Some(&gettext("Edit Message")));
                    if let Some(label) = imp.top_bar_message_label.borrow().as_ref() {
                        let preview = strings::message_content_preview(&message);
                        label.set_preview(&preview);
                    }
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    if let Some(label) = imp.top_bar_message_label.borrow().as_ref() {
                        label.set_plain_text(Some(&gettext("Deleted Message")));
                    }
                }

                imp.top_bar_image.set_icon_name(Some("edit-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
        }
    }

    fn update_send_button(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Editing(..) => {
                imp.send_message_button.set_icon_name("done-symbolic");
            }
            _ => {
                imp.send_message_button.set_icon_name("go-up-symbolic");
            }
        }
    }

    fn load_message_to_edit(&self, id: MessageId) {
        if let Some(chat) = self.chat() {
            let client_id = chat.session_().client_().id();

            if let Some(message) = chat.message(id) {
                let Some(editable_text) = message.editable_text() else {
                    log::warn!("Message {id} cannot be edited");
                    return;
                };

                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        match tdlib::functions::get_markdown_text(editable_text, client_id).await {
                            Ok(tdlib::enums::FormattedText::FormattedText(markdown_text)) => {
                                // Ignore the result if the chat or state changed while
                                // the text was being fetched.
                                if obj.chat().as_ref() == Some(&chat)
                                    && matches!(
                                        obj.imp().state.get(),
                                        ChatActionBarState::Editing(message_id, ..)
                                            if message_id == id
                                    )
                                {
                                    obj.imp().message_entry.set_formatted_text(Some(
                                        model::BoxedFormattedText(markdown_text),
                                    ));
                                    obj.imp().message_entry.grab_focus();
                                    obj.imp().message_entry.place_cursor_at_end();
                                }
                            }
                            Err(e) => {
                                log::warn!("Failed to get markdown text: {:?}", e);
                            }
                        }
                    }
                ));
            }
        }
    }

    fn reset(&self) {
        self.set_state(ChatActionBarState::Composing);
        self.imp().message_entry.set_formatted_text(None);
    }

    async fn compose_text_message(&self) -> Option<tdlib::enums::InputMessageContent> {
        if let Some(formatted_text) = self.imp().message_entry.as_markdown().await {
            let content = tdlib::types::InputMessageText {
                text: formatted_text,
                link_preview_options: None,
                clear_draft: true,
            };

            Some(tdlib::enums::InputMessageContent::InputMessageText(content))
        } else {
            None
        }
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
                    obj.imp().message_entry.insert_at_cursor(emoji);
                }
            ));
            chooser.connect_hide(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.imp().message_entry.grab_focus();
                }
            ));
            *emoji_chooser = Some(chooser);
        }
        emoji_chooser.as_ref().unwrap().popup();
    }

    async fn attach(&self, media_only: bool) {
        let Some(chat) = self.chat() else {
            return;
        };
        let Some(parent) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };

        let dialog = gtk::FileDialog::new();

        if media_only {
            let filter = gtk::FileFilter::new();
            let filters = gio::ListStore::new::<gtk::FileFilter>();

            filter.set_name(Some(&gettext("Images and Videos")));
            for mime in PHOTO_MIME_TYPES.iter().chain(VIDEO_MIME_TYPES) {
                filter.add_mime_type(mime);
            }
            for suffix in MEDIA_SUFFIXES {
                filter.add_suffix(suffix);
            }

            filters.append(&filter);
            dialog.set_filters(Some(&filters));
            dialog.set_default_filter(Some(&filter));
        }

        let Ok(model) = dialog.open_multiple_future(Some(&parent)).await else {
            return;
        };

        let mut items = Vec::new();
        for file in model.iter::<gio::File>().flatten() {
            let Some(path) = file.path() else {
                continue;
            };
            let display_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file")
                .to_string();

            let Some(staged_path) = self.stage_file(&path, &display_name).await else {
                continue;
            };

            let kind = if media_only {
                let content_type = gio::File::for_path(&staged_path)
                    .query_info_future(
                        "standard::content-type",
                        gio::FileQueryInfoFlags::NONE,
                        glib::Priority::DEFAULT,
                    )
                    .await
                    .ok()
                    .and_then(|info| info.content_type())
                    .unwrap_or_else(|| gio::content_type_guess(Some(&display_name), None).0);

                if PHOTO_MIME_TYPES.contains(&content_type.as_str()) {
                    ui::SendMediaKind::Photo
                } else if content_type.starts_with("video/") {
                    ui::SendMediaKind::Video
                } else {
                    ui::SendMediaKind::Document
                }
            } else {
                ui::SendMediaKind::Document
            };

            items.push(ui::SendMediaItem {
                path: staged_path.to_string_lossy().into_owned(),
                kind,
            });
        }

        if items.is_empty() {
            return;
        }

        ui::SendMediaWindow::new(
            &parent,
            &chat,
            self.topic().as_ref(),
            items,
            self.imp().state.get().replying(),
        )
        .present();
    }

    /// Copies the selected file into the application temporary directory.
    ///
    /// TDLib needs a real local file path it can resolve, while files chosen
    /// through the document portal can live in locations that are only
    /// accessible while the portal mount is valid for the application.
    async fn stage_file(
        &self,
        source_path: &std::path::Path,
        display_name: &str,
    ) -> Option<std::path::PathBuf> {
        let Some(temp_dir) = utils::temp_dir() else {
            utils::show_toast(self, gettext("Couldn't access the temporary directory"));
            return None;
        };

        let id = UPLOAD_COUNTER.fetch_add(1, Ordering::Relaxed);
        let timestamp = glib::DateTime::now_local()
            .ok()
            .map(|date_time| date_time.to_unix())
            .unwrap_or(0);
        let destination_dir = temp_dir.join("uploads").join(format!("{timestamp}-{id}"));
        if let Err(err) = std::fs::create_dir_all(&destination_dir) {
            log::warn!("Failed to create an upload directory: {err:?}");
            utils::show_toast(self, gettext("Couldn't access the temporary directory"));
            return None;
        }

        let file_name = source_path
            .file_name()
            .filter(|name| !name.is_empty())
            .map(std::ffi::OsStr::to_os_string)
            .unwrap_or_else(|| std::ffi::OsString::from("file"));
        let destination_path = destination_dir.join(file_name);
        let destination = gio::File::for_path(&destination_path);
        let source = gio::File::for_path(source_path);

        let (copy_future, _progress) = source.copy_future(
            &destination,
            gio::FileCopyFlags::NONE,
            glib::Priority::DEFAULT,
        );
        if let Err(err) = copy_future.await {
            log::warn!(
                "Failed to read selected file {}: {err:?}",
                source_path.display()
            );
            utils::show_toast(
                self,
                gettext_f("Couldn't read {file_name}", &[("file_name", display_name)]),
            );
            return None;
        }

        Some(destination_path)
    }

    fn edit_last_message(&self) {
        if self.imp().state.get() != ChatActionBarState::Composing {
            return;
        }

        let Some(chat) = self.chat() else {
            return;
        };
        let topic = self.topic();
        if !chat.can_send_messages() || !topic.as_ref().is_none_or(|t| t.can_send_messages()) {
            return;
        }
        let topic_weak = topic.as_ref().map(|topic| topic.downgrade());

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                let topic = topic_weak.as_ref().and_then(|weak| weak.upgrade());
                let Some(message) = chat.latest_editable_message(topic.as_ref()).await else {
                    return;
                };

                // Ignore the result if the chat, topic, state or message entry
                // changed while the message was being looked up.
                if obj.chat().as_ref() != Some(&chat)
                    || obj.topic().as_ref() != topic.as_ref()
                    || obj.imp().state.get() != ChatActionBarState::Composing
                    || obj.imp().message_entry.formatted_text().is_some()
                {
                    return;
                }

                obj.edit_message_id(message.id());
            }
        ));
    }

    async fn edit_message(&self) {
        if let Some(chat) = self.chat() {
            if let ChatActionBarState::Editing(message_id, edit_kind, show_caption_above_media) =
                self.imp().state.get()
            {
                if let Some(input_content) = self.compose_text_message().await {
                    let client_id = chat.session_().client_().id();
                    let chat_id = chat.id();

                    let result = match edit_kind {
                        model::MessageEditKind::Text => {
                            tdlib::functions::edit_message_text(
                                chat_id,
                                message_id,
                                input_content,
                                client_id,
                            )
                            .await
                        }
                        model::MessageEditKind::Caption => {
                            let tdlib::enums::InputMessageContent::InputMessageText(data) =
                                input_content
                            else {
                                unreachable!();
                            };
                            tdlib::functions::edit_message_caption(
                                chat_id,
                                message_id,
                                Some(data.text),
                                show_caption_above_media,
                                client_id,
                            )
                            .await
                        }
                    };
                    if let Err(e) = result {
                        log::warn!("Error editing a message: {:?}", e);
                    }

                    self.cancel_action();
                }
            }
        }
    }

    async fn send_text_message(&self) {
        if let Some(chat) = self.chat() {
            if let Some(message) = self.compose_text_message().await {
                let client_id = chat.session_().client_().id();
                let chat_id = chat.id();
                let message_id = match self.imp().state.get() {
                    ChatActionBarState::Replying(id) => id,
                    _ => 0,
                };
                let reply_to = if message_id != 0 {
                    Some(tdlib::enums::InputMessageReplyTo::Message(
                        tdlib::types::InputMessageReplyToMessage {
                            message_id,
                            quote: None,
                            checklist_task_id: 0,
                        },
                    ))
                } else {
                    None
                };

                // Send the message
                let topic_id = self.topic().map(|topic| topic.message_topic());
                let result = tdlib::functions::send_message(
                    chat_id, topic_id, reply_to, None, message, client_id,
                )
                .await;
                if let Err(e) = result {
                    log::warn!("Error sending a message: {:?}", e);
                }

                self.reset();
            }
        }
    }

    fn is_chat_muted(&self) -> bool {
        let chat = self.chat().unwrap();
        let notifications = chat.notification_settings().0;
        if notifications.use_default_mute_for {
            chat.session_()
                .channel_chats_notification_settings()
                .0
                .mute_for
                != 0
        } else {
            notifications.mute_for != 0
        }
    }

    async fn toggle_mute(&self) {
        let chat = self.chat().unwrap();
        let mut notifications = chat.clone().notification_settings().0;
        let default = chat.session_().channel_chats_notification_settings().0;
        if default.mute_for == notifications.mute_for {
            notifications.use_default_mute_for = false;
            if notifications.mute_for == 0 {
                let now = glib::DateTime::now_utc().unwrap().to_unix() as i32;
                notifications.mute_for = i32::MAX - now
            } else {
                notifications.mute_for = 0
            }
        } else {
            notifications.use_default_mute_for = true;
        }

        let result = tdlib::functions::set_chat_notification_settings(
            chat.id(),
            notifications.clone(),
            chat.session_().client_().id(),
        )
        .await;
        if let Err(e) = result {
            log::warn!("Failed to unmute/mute chat: {:?}", e);
        }
    }

    fn draft_snapshot(&self, chat: &model::Chat) -> Option<DraftSnapshot> {
        let topic = self.topic();
        let can_send = topic.as_ref().map_or_else(
            || chat.can_send_messages(),
            |topic| topic.can_send_messages(),
        );
        if !can_send {
            return None;
        }

        let formatted_text = self
            .imp()
            .message_entry
            .formatted_text()
            .map(|formatted_text| formatted_text.0);
        let reply_to_message_id = if let ChatActionBarState::Replying(id) = self.imp().state.get() {
            id
        } else {
            0
        };
        let had_draft = match &topic {
            Some(topic) => topic.draft_message().is_some(),
            None => chat.draft_message().is_some(),
        };

        Some(DraftSnapshot {
            chat: chat.clone(),
            topic,
            reply_to_message_id,
            formatted_text,
            had_draft,
        })
    }

    fn spawn_save_draft(&self, chat: &model::Chat) {
        if let Some(snapshot) = self.draft_snapshot(chat) {
            Self::save_draft(snapshot);
        }
    }

    fn save_draft(snapshot: DraftSnapshot) {
        utils::spawn(async move {
            let DraftSnapshot {
                chat,
                topic,
                reply_to_message_id,
                formatted_text,
                had_draft,
            } = snapshot;
            let client_id = chat.session_().client_().id();
            let reply_to = if reply_to_message_id != 0 {
                Some(tdlib::enums::InputMessageReplyTo::Message(
                    tdlib::types::InputMessageReplyToMessage {
                        message_id: reply_to_message_id,
                        quote: None,
                        checklist_task_id: 0,
                    },
                ))
            } else {
                None
            };

            let message = match formatted_text {
                Some(text) => {
                    let text = tdlib::functions::parse_markdown(text.clone(), client_id)
                        .await
                        .map(|text| {
                            let tdlib::enums::FormattedText::FormattedText(text) = text;
                            text
                        })
                        .unwrap_or(text);

                    Some(tdlib::enums::InputMessageContent::InputMessageText(
                        tdlib::types::InputMessageText {
                            text,
                            link_preview_options: None,
                            clear_draft: true,
                        },
                    ))
                }
                None => None,
            };
            let draft_message = message.map(|input_message_text| tdlib::types::DraftMessage {
                reply_to,
                date: glib::DateTime::now_local().unwrap().to_unix() as i32,
                input_message_text,
                effect_id: 0,
                suggested_post_info: None,
            });

            // There is nothing to save if the entry is empty and there is no
            // draft to clear, so avoid the request.
            if draft_message.is_none() && !had_draft {
                return;
            }

            // Save draft message
            let topic_id = topic.map(|topic| topic.message_topic());
            let result = tdlib::functions::set_chat_draft_message(
                chat.id(),
                topic_id,
                draft_message,
                client_id,
            )
            .await;
            if let Err(e) = result {
                log::warn!("Error setting a draft message: {:?}", e);
            }
        });
    }

    fn load_draft_message(&self, message: model::BoxedDraftMessage) {
        let imp = self.imp();

        if let Some(tdlib::enums::InputMessageReplyTo::Message(reply_to)) = &message.0.reply_to {
            self.set_state(ChatActionBarState::Replying(reply_to.message_id));
        } else {
            self.set_state(ChatActionBarState::Composing);
        }

        if let tdlib::enums::InputMessageContent::InputMessageText(content) =
            message.0.input_message_text
        {
            imp.message_entry
                .set_formatted_text(Some(model::BoxedFormattedText(content.text)));
        } else {
            log::warn!(
                "Unexpected draft message type: {:?}",
                message.0.input_message_text
            );
            imp.message_entry.set_formatted_text(None);
        }
    }

    async fn send_chat_action(&self, action: tdlib::enums::ChatAction) {
        let imp = self.imp();
        if imp.chat_action_in_cooldown.get() {
            return;
        }

        if let Some(chat) = self.chat() {
            let client_id = chat.session_().client_().id();
            let chat_id = chat.id();

            // Enable chat action cooldown right away
            imp.chat_action_in_cooldown.set(true);

            // Send typing action
            let result = tdlib::functions::send_chat_action(
                chat_id,
                self.topic().map(|topic| topic.message_topic()),
                Some(action),
                client_id,
            )
            .await;
            if result.is_ok() {
                glib::timeout_add_seconds_local_once(
                    5,
                    clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move || {
                            obj.imp().chat_action_in_cooldown.set(false);
                        }
                    ),
                );
            } else {
                imp.chat_action_in_cooldown.set(false);
            }
        }
    }

    pub(crate) fn handle_paste_action(&self) {
        if let Some(chat) = self.chat() {
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    if let Err(e) = obj.handle_image_clipboard(chat).await {
                        log::warn!("Error on pasting an image: {:?}", e);
                    }
                }
            ));
        }
    }

    async fn handle_image_clipboard(&self, chat: model::Chat) -> Result<(), anyhow::Error> {
        if let Ok((stream, mime)) = self
            .clipboard()
            .read_future(PHOTO_MIME_TYPES, glib::Priority::DEFAULT)
            .await
        {
            let extension = match mime.as_str() {
                "image/png" => "png",
                "image/jpeg" | "image/jpg" => "jpg",
                _ => "png",
            };

            let temp_dir = utils::temp_dir()
                .ok_or_else(|| anyhow!("The temporary directory doesn't exist"))?;
            let path = temp_dir.join("clipboard").with_extension(extension);

            save_stream_to_file(stream, &path).await?;

            let parent = self.root().and_downcast().unwrap();
            let item = ui::SendMediaItem {
                path: path.to_string_lossy().into_owned(),
                kind: ui::SendMediaKind::Photo,
            };
            ui::SendMediaWindow::new(
                &parent,
                &chat,
                self.topic().as_ref(),
                vec![item],
                self.imp().state.get().replying(),
            )
            .present();
        }

        Ok(())
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    pub(crate) fn topic(&self) -> Option<model::ForumTopic> {
        self.imp().topic.upgrade()
    }

    fn set_chat(&self, chat: Option<&model::Chat>) {
        let old_chat = self.chat();
        if old_chat.as_ref() == chat {
            return;
        }

        // Save the draft of the chat (or topic) we are leaving, while the
        // message entry still holds its content and before it is replaced
        // with the draft of the new chat below.
        if let Some(old_chat) = old_chat {
            self.spawn_save_draft(&old_chat);
        }

        let imp = self.imp();
        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        imp.chat.set(chat);
        imp.topic.set(None);

        if let Some(chat) = chat {
            if let Some(draft_message) = chat.draft_message() {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }

            imp.chat_action_in_cooldown.set(false);
        }

        self.update_stack_page();
        self.update_signal_groups();

        self.notify("chat");
    }

    fn set_topic(&self, topic: Option<&model::ForumTopic>) {
        let old_topic = self.topic();
        if old_topic.as_ref() == topic {
            return;
        }

        // Save the draft of the topic we are leaving before replacing the
        // message entry with the draft of the new topic.
        if let (Some(chat), Some(_)) = (self.chat(), old_topic.as_ref()) {
            self.spawn_save_draft(&chat);
        }

        let imp = self.imp();
        imp.topic.set(topic);

        if let Some(topic) = topic {
            if let Some(draft_message) = topic.draft_message() {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }
        } else if let Some(chat) = self.chat() {
            if let Some(draft_message) = chat.draft_message() {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }
        } else {
            self.reset();
        }

        self.update_stack_page();
        self.update_signal_groups();

        self.notify("topic");
    }

    pub(crate) fn reply_to_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Replying(id));
    }

    pub(crate) fn edit_message_id(&self, id: MessageId) {
        let Some(chat) = self.chat() else {
            return;
        };
        let Some(message) = chat.message(id) else {
            return;
        };

        // If the message is the representative of a media album, edit the
        // album member that actually holds the displayed caption.
        let target = message
            .media_album()
            .and_then(|album| album.caption_message())
            .unwrap_or(message);
        let Some(edit_kind) = target.edit_kind() else {
            return;
        };

        self.set_state(ChatActionBarState::Editing(
            target.id(),
            edit_kind,
            target.show_caption_above_media(),
        ));
    }

    fn update_stack_page(&self) {
        if let Some(chat) = self.chat() {
            let imp = self.imp();
            let topic = self.topic();

            imp.restriction_label
                .set_label(&expressions::restriction_label(&chat, topic.as_ref()));

            if let Some(topic) = &topic {
                if !topic.can_send_messages() {
                    imp.action_bar_stack.set_visible_child_name("restricted");
                    return;
                }
            }

            match chat.chat_type() {
                model::ChatType::Private(user) => {
                    let is_deleted = matches!(user.user_type().0, tdlib::enums::UserType::Deleted);
                    let is_blocked = chat.is_blocked();
                    if is_deleted {
                        // TODO: Add delete chat button
                        imp.action_bar_stack.set_visible_child_name("entry");
                    } else if is_blocked {
                        imp.action_bar_stack.set_visible_child_name("unblock");
                    } else {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                }
                model::ChatType::Secret(secret) => {
                    let is_closed = matches!(secret.state(), model::SecretChatState::Closed);
                    let is_blocked = chat.is_blocked();
                    if is_closed {
                        // TODO: Add delete chat button
                        imp.action_bar_stack.set_visible_child_name("entry");
                    } else if is_blocked {
                        imp.action_bar_stack.set_visible_child_name("unblock");
                    } else {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                }
                model::ChatType::Supergroup(data) if data.is_channel() => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Creator(_)
                    | tdlib::enums::ChatMemberStatus::Administrator(_) => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("mute");

                        if self.is_chat_muted() {
                            imp.mute_button.set_label(&gettext("Unmute"));
                        } else {
                            imp.mute_button.set_label(&gettext("Mute"));
                        }
                    }
                },
                model::ChatType::Supergroup(data) => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Restricted(data)
                        if !data.permissions.can_send_basic_messages =>
                    {
                        imp.action_bar_stack.set_visible_child_name("restricted");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                },
                model::ChatType::BasicGroup(data) => match data.status().0 {
                    tdlib::enums::ChatMemberStatus::Restricted(_) => {
                        imp.action_bar_stack.set_visible_child_name("restricted");
                    }
                    tdlib::enums::ChatMemberStatus::Left => {
                        imp.action_bar_stack.set_visible_child_name("join");
                    }
                    _ => {
                        imp.action_bar_stack.set_visible_child_name("entry");
                    }
                },
            }
        }
    }

    fn update_signal_groups(&self) {
        let imp = self.imp();

        let chat = self.chat();
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(chat.as_ref());

        let basic_group = chat
            .as_ref()
            .and_then(|c| c.chat_type().basic_group().cloned());
        imp.basic_group_signal_group
            .get()
            .unwrap()
            .set_target(basic_group.as_ref());

        let supergroup = chat.and_then(|c| c.chat_type().supergroup().cloned());
        imp.supergroup_signal_group
            .get()
            .unwrap()
            .set_target(supergroup.as_ref());

        let topic = self.topic();
        imp.topic_signal_group
            .get()
            .unwrap()
            .set_target(topic.as_ref());
    }
}

async fn save_stream_to_file(
    stream: gio::InputStream,
    path: impl AsRef<std::path::Path>,
) -> Result<(), glib::Error> {
    let file = gio::File::for_path(path);
    let file_stream = file
        .replace_future(
            None,
            false,
            gio::FileCreateFlags::REPLACE_DESTINATION,
            glib::Priority::DEFAULT,
        )
        .await?;

    file_stream
        .splice_future(
            &stream,
            gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
            glib::Priority::DEFAULT,
        )
        .await?;

    Ok(())
}
