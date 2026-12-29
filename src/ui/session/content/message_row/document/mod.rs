mod status_indicator;

use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

pub(crate) use self::status_indicator::StatusIndicator;
pub(crate) use super::FileStatus;
use crate::model;
use crate::model::MediaType;
use crate::rich_text;
use crate::ui;
use crate::ui::MessageBodyExt;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/document/mod.ui")]
    pub(crate) struct MessageDocument {
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        pub(super) handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) click_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) loader_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) message: glib::WeakRef<model::Message>,
        /// The shared model of the thumbnail file, if any.
        pub(super) thumbnail_file: RefCell<Option<model::File>>,
        pub(super) thumbnail_handler_id: RefCell<Option<glib::SignalHandlerId>>,
        /// The low-resolution thumbnail shown while the file is unavailable.
        pub(super) thumbnail_placeholder: RefCell<Option<gdk::Texture>>,
        pub(super) loader: super::super::MediaLoader,
        #[template_child]
        pub(super) file_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) click: TemplateChild<gtk::GestureClick>,
        #[template_child]
        pub(super) file_thumbnail_picture: TemplateChild<ui::BlurredPicture>,
        #[template_child]
        pub(super) status_indicator: TemplateChild<ui::MessageDocumentStatusIndicator>,
        #[template_child]
        pub(super) file_name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) file_size_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageDocument {
        const NAME: &'static str = "PaplMessageDocument";
        type Type = super::MessageDocument;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageDocument {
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
            match pspec.name() {
                "message" => self.message.upgrade().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let handler_id = self.loader.connect_status_notify(clone!(
                #[weak(rename_to = obj)]
                self.obj(),
                move |_| {
                    obj.update_status_ui();
                }
            ));
            *self.loader_handler_id.borrow_mut() = Some(handler_id);
        }

        fn dispose(&self) {
            if let Some(handler_id) = self.loader_handler_id.borrow_mut().take() {
                self.loader.disconnect(handler_id);
            }
            self.obj().disconnect_thumbnail_file();
            utils::unparent_children(&*self.obj());
        }
    }

    impl WidgetImpl for MessageDocument {
        fn map(&self) {
            self.parent_map();

            self.obj().maybe_download_thumbnail();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageDocument(ObjectSubclass<imp::MessageDocument>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBodyExt for MessageDocument {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        let mut bindings = imp.bindings.borrow_mut();

        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_document(message);
            }
        ));
        imp.handler_id.replace(Some(handler_id));

        imp.message.set(Some(message));
        self.update_document(message);

        self.notify("message");
    }

    fn clear(&self) {
        let imp = self.imp();

        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }
        if let Some(old_message) = imp.message.upgrade() {
            if let Some(handler_id) = imp.handler_id.take() {
                old_message.disconnect(handler_id);
            }
        }
        self.disconnect_thumbnail_file();
        imp.thumbnail_placeholder.borrow_mut().take();
        self.disconnect_click_handler();
        imp.message.set(None);
    }
}

impl MessageDocument {
    /// Requests the thumbnail download, if the widget is shown, the thumbnail
    /// is unavailable and the auto-download settings allow it.
    fn maybe_download_thumbnail(&self) {
        let imp = self.imp();

        if !self.is_mapped() {
            return;
        }

        let Some(file) = imp.thumbnail_file.borrow().clone() else {
            return;
        };
        if file.status() != model::FileStatus::CanBeDownloaded {
            return;
        }

        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let session = message.chat_().session_();
        if session
            .media_manager()
            .should_auto_download(MediaType::Photo, file.size())
        {
            session.media_manager().download_file(file.id());
        }
    }

    fn disconnect_thumbnail_file(&self) {
        let imp = self.imp();
        if let Some(file) = imp.thumbnail_file.borrow_mut().take() {
            if let Some(handler_id) = imp.thumbnail_handler_id.borrow_mut().take() {
                file.disconnect(handler_id);
            }
        }
    }

    fn sync_document_thumbnail(&self) {
        let imp = self.imp();
        let Some(file) = imp.thumbnail_file.borrow().clone() else {
            return;
        };

        if file.status() == model::FileStatus::Downloaded {
            if let Some(path) = file.path() {
                imp.file_thumbnail_picture.set_filename(Some(path.as_str()));
                imp.file_thumbnail_picture.set_blurred(false);
                return;
            }
        }

        let placeholder = imp.thumbnail_placeholder.borrow().clone();
        imp.file_thumbnail_picture
            .set_paintable(placeholder.as_ref());
        imp.file_thumbnail_picture
            .set_blurred(placeholder.is_some());
    }

    fn update_document(&self, message: &model::Message) {
        if let tdlib::enums::MessageContent::MessageDocument(data) = message.content().0 {
            let imp = self.imp();

            let message_text = rich_text::parse(&data.caption);
            let bubble = utils::ancestor::<_, ui::MessageBubble>(self);
            bubble.set_rich_text(message_text);

            imp.file_name_label.set_label(&data.document.file_name);

            self.try_load_thumbnail(message);

            imp.loader.bind(
                &message.chat_().session_(),
                MediaType::File,
                &data.document.document,
            );

            // In contrast to photos and videos, documents are downloaded as
            // soon as they are shown in the history, even if the widget is
            // not mapped yet.
            imp.loader.maybe_start_auto_download();

            self.update_status_ui();
        }
    }

    /// Replaces the click gesture handler of the file box.
    fn replace_click_handler<F: Fn(&gtk::GestureClick, i32, f64, f64) + 'static>(&self, f: F) {
        let imp = self.imp();
        let click = &*imp.click;

        let handler_id = click.connect_released(f);

        if let Some(handler_id) = imp.click_handler_id.borrow_mut().replace(handler_id) {
            click.disconnect(handler_id);
        }
    }

    fn disconnect_click_handler(&self) {
        let imp = self.imp();

        if let Some(handler_id) = imp.click_handler_id.borrow_mut().take() {
            imp.click.disconnect(handler_id);
        }
    }

    /// Updates the widgets according to the status of the loader.
    fn update_status_ui(&self) {
        let imp = self.imp();
        let status = imp.loader.status();

        imp.status_indicator.set_status(status);
        self.update_size_label(status, imp.loader.size());

        match status {
            FileStatus::Downloading(_) => {
                if imp.loader.is_auto() {
                    // Ignore clicks while the file is downloading
                    // automatically.
                    self.disconnect_click_handler();
                } else {
                    // Clicking again cancels the download.
                    self.replace_click_handler(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move |_, _, _, _| {
                            obj.imp().loader.cancel_download();
                        }
                    ));
                }
            }
            // Uploads are driven by the sender side, so there is nothing to
            // react to.
            FileStatus::Uploading(_) => self.disconnect_click_handler(),
            FileStatus::CanBeDownloaded => {
                self.replace_click_handler(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _, _, _| {
                        obj.imp().loader.request_download();
                    }
                ));
            }
            FileStatus::Downloaded => {
                // Open file
                if imp.file_thumbnail_picture.paintable().is_some() {
                    imp.status_indicator.set_visible(false);
                }

                let Some(path) = imp.loader.path() else {
                    self.disconnect_click_handler();
                    return;
                };

                let gio_file = gio::File::for_path(path.as_str());
                self.replace_click_handler(move |_, _, _, _| {
                    if let Err(err) = gio::AppInfo::launch_default_for_uri(
                        &gio_file.uri(),
                        gio::AppLaunchContext::NONE,
                    ) {
                        log::error!("Error: {}", err);
                    }
                });
            }
        }
    }

    fn update_size_label(&self, status: FileStatus, size: u64) {
        let size_label = &self.imp().file_size_label;

        match status {
            FileStatus::Downloading(progress) | FileStatus::Uploading(progress) => {
                let downloaded = glib::format_size((size as f64 * progress) as u64);
                let full_size = glib::format_size(size);

                size_label.set_label(&format!("{downloaded} / {full_size}"));
            }
            FileStatus::CanBeDownloaded | FileStatus::Downloaded => {
                size_label.set_label(&glib::format_size(size));
            }
        }
    }

    /// Binds the document thumbnail to its shared file model.
    fn try_load_thumbnail(&self, message: &model::Message) {
        let imp = self.imp();

        self.disconnect_thumbnail_file();
        imp.thumbnail_placeholder.borrow_mut().take();

        if let tdlib::enums::MessageContent::MessageDocument(data) = message.content().0 {
            if let Some(thumbnail) = data.document.thumbnail {
                imp.status_indicator.set_masked(false);
                imp.file_thumbnail_picture.set_visible(true);
                imp.file_box.add_css_class("with-thumbnail");

                if let Some(minithumbnail) = data.document.minithumbnail {
                    let placeholder = gdk::Texture::from_bytes(&glib::Bytes::from_owned(
                        glib::base64_decode(&minithumbnail.data),
                    ))
                    .ok();
                    imp.thumbnail_placeholder.replace(placeholder);
                }

                let file = message.chat_().session_().file(&thumbnail.file);
                let handler_id = file.connect_status_notify(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| {
                        obj.sync_document_thumbnail();
                    }
                ));
                imp.thumbnail_file.replace(Some(file));
                imp.thumbnail_handler_id.replace(Some(handler_id));

                self.sync_document_thumbnail();
                if self.is_mapped() {
                    self.maybe_download_thumbnail();
                }
            } else {
                imp.status_indicator.set_masked(true);
                imp.file_thumbnail_picture.set_visible(false);
                imp.file_thumbnail_picture
                    .set_paintable(None::<&gdk::Paintable>);
                imp.file_thumbnail_picture.set_blurred(false);
            }
        }
    }
}
