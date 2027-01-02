use std::cell::RefCell;

use glib::clone;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::CompositeTemplate;

use crate::i18n::gettext_f;
use crate::model;
use crate::types::ChatId;
use crate::types::ClientId;
use crate::ui;
use crate::utils;
use crate::APPLICATION_OPTS;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::ClientManagerView)]
    #[template(resource = "/app/drey/paper-plane/ui/client_manager_view.ui")]
    pub(crate) struct ClientManagerView {
        pub(super) settings: utils::PaperPlaneSettings,
        #[property(get, nullable)]
        pub(super) client_manager: model::ClientManager,
        /// The client from `client_manager` we currently show to the user
        #[property(get, set = Self::set_active_client, explicit_notify)]
        pub(super) active_client: glib::WeakRef<model::Client>,
        #[property(get)]
        pub(super) last_used_session: RefCell<Option<String>>,
        pub(super) active_client_credentials_handler:
            RefCell<Option<(model::Client, glib::SignalHandlerId)>>,
        /// Links received during application startup, before TDLib has
        /// restored the active session.
        pub(super) startup_links: RefCell<Vec<String>>,
        #[template_child]
        pub(super) animated_bin: TemplateChild<ui::AnimatedBin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientManagerView {
        const NAME: &'static str = "PaplClientManagerView";
        type Type = super::ClientManagerView;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ClientManagerView {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }
        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }
        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            self.client_manager.connect_client_removed(clone!(
                #[weak]
                obj,
                move |_, client| {
                    if Some(client) == obj.active_client().as_ref() {
                        obj.restore_last_session()
                    }
                }
            ));

            obj.restore_last_session();
        }

        fn dispose(&self) {
            self.animated_bin.unparent();
        }
    }

    impl WidgetImpl for ClientManagerView {}

    #[gtk::template_callbacks]
    impl ClientManagerView {
        pub(super) fn set_active_client(&self, client: &model::Client) {
            let obj = &*self.obj();

            let old_active_client = obj.active_client();
            if old_active_client.as_ref() == Some(client) {
                return;
            }

            if let Some(client) = old_active_client {
                if let Some((old_client, handler)) =
                    self.active_client_credentials_handler.borrow_mut().take()
                {
                    old_client.disconnect(handler);
                }

                client.set_active(false);
                utils::spawn(async move {
                    client.set_online(false).await;
                });
            }

            let handler = client.connect_credentials_error(clone!(
                #[weak]
                obj,
                move |_, message| {
                    utils::show_toast(
                        &obj,
                        gettext_f(
                            "Failed to access API credentials: {error}",
                            &[("error", message)],
                        ),
                    );
                }
            ));
            self.active_client_credentials_handler
                .replace(Some((client.clone(), handler)));

            self.active_client.set(Some(client));
            obj.notify_active_client();
        }

        #[template_callback]
        fn on_notify_active_client(&self) {
            let obj = &*self.obj();

            let client = obj.active_client().unwrap();

            client.set_active(true);
            obj.set_active_client_online();

            if client.is_logged_in() {
                if let Err(e) = self.settings.set_string(
                    "last-used-session",
                    &client.database_info().0.directory_base_name,
                ) {
                    log::warn!("Could not save setting 'last-used-session': {e}");
                }
            }

            self.animated_bin.set_child(&ui::ClientView::from(&client));
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientManagerView(ObjectSubclass<imp::ClientManagerView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ClientManagerView {
    pub(crate) fn add_new_client(&self, use_test_dc: bool) {
        self.set_active_client(self.client_manager().add_new_client(use_test_dc));
    }

    /// Restarts the active client if it is still in the authentication flow,
    /// so that it picks up changed API credentials.
    pub(crate) fn restart_active_auth_client(&self) {
        let Some(active_client) = self.active_client() else {
            return;
        };

        if active_client
            .state()
            .and_downcast::<model::ClientStateAuth>()
            .is_none()
        {
            return;
        }

        let use_test_dc = active_client.database_info().0.use_test_dc;
        let new_client = self.client_manager().add_new_client(use_test_dc);
        self.set_active_client(&new_client);

        utils::spawn(clone!(
            #[weak]
            active_client,
            async move {
                if let Err(e) = active_client.log_out().await {
                    log::warn!("Failed to log out client while restarting login: {e:?}");
                    active_client.remove();
                }
            }
        ));
    }

    fn restore_last_session(&self) {
        let imp = self.imp();

        let active_client = imp.client_manager.first_client().and_then(|first_client| {
            let directory_base_name = imp.settings.string("last-used-session");
            imp.client_manager
                .client_by_directory_base_name(directory_base_name.as_str())
                .or(Some(first_client))
        });

        match active_client {
            Some(client) => self.set_active_client(&client),
            None => self.add_new_client(APPLICATION_OPTS.get().unwrap().test_dc),
        }
    }

    /// Sets the online status for the active logged in client. This will be called from the
    /// application `Window` when its active state has changed.
    pub(crate) fn set_active_client_online(&self) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Some(client) = obj.active_client() {
                    client
                        .set_online(
                            obj.root()
                                .and_downcast::<gtk::Window>()
                                .unwrap()
                                .is_active(),
                        )
                        .await;
                }
            }
        ));
    }

    /// Opens the given Telegram link in the active session, ignoring it if no
    /// session is currently open.
    pub(crate) fn open_telegram_link(&self, url: &str) {
        if let Some(session) = self.active_session() {
            session.open_telegram_link(url);
        } else {
            log::debug!("Ignoring Telegram link without an open session: {url}");
        }
    }

    /// Opens a link passed to the application on startup. If TDLib is still
    /// restoring the active session, the link is kept until the session is
    /// ready, and discarded if the client turns out to require authentication.
    pub(crate) fn open_telegram_link_on_startup(&self, url: &str) {
        if let Some(session) = self.active_session() {
            session.open_telegram_link(url);
            return;
        }

        let should_watch = {
            let mut links = self.imp().startup_links.borrow_mut();
            let was_empty = links.is_empty();
            links.push(url.to_string());
            was_empty
        };

        if should_watch {
            self.watch_startup_links();
        }
    }

    fn watch_startup_links(&self) {
        let Some(client) = self.active_client() else {
            self.discard_startup_links("no active client");
            return;
        };

        self.handle_startup_client_state(&client);

        if self.imp().startup_links.borrow().is_empty() {
            return;
        }

        client.connect_state_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |client| {
                obj.handle_startup_client_state(client);
            }
        ));

        if let Some(auth) = client.state().and_downcast::<model::ClientStateAuth>() {
            auth.connect_state_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |auth| {
                    if auth.state().is_some() {
                        obj.discard_startup_links("authentication required");
                    }
                }
            ));
        }
    }

    fn handle_startup_client_state(&self, client: &model::Client) {
        if self.imp().startup_links.borrow().is_empty() {
            return;
        }

        let Some(state) = client.state() else {
            return;
        };

        if state.is::<model::ClientStateSession>() {
            glib::idle_add_local_once(clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.flush_startup_links();
                }
            ));
        } else if let Some(auth) = state.downcast_ref::<model::ClientStateAuth>() {
            if auth.state().is_some() {
                self.discard_startup_links("authentication required");
            }
        } else {
            self.discard_startup_links("active client is not in a session");
        }
    }

    fn flush_startup_links(&self) {
        let links = std::mem::take(&mut *self.imp().startup_links.borrow_mut());
        if links.is_empty() {
            return;
        }

        let Some(session) = self.active_session() else {
            for link in links {
                log::debug!("Ignoring Telegram link without an open session: {link}");
            }
            return;
        };

        for link in links {
            session.open_telegram_link(&link);
        }
    }

    fn discard_startup_links(&self, reason: &str) {
        for link in std::mem::take(&mut *self.imp().startup_links.borrow_mut()) {
            log::debug!("Ignoring Telegram link without an open session ({reason}): {link}");
        }
    }

    fn active_session(&self) -> Option<ui::Session> {
        let client = self.active_client()?;
        client
            .state()?
            .downcast::<model::ClientStateSession>()
            .ok()?;

        let mut child = self.first_child();
        while let Some(ref c) = child {
            if let Some(session) = c.downcast_ref::<ui::Session>() {
                return Some(session.clone());
            }

            child = c.first_child();
        }

        None
    }

    pub(crate) fn select_chat(&self, client_id: ClientId, chat_id: ChatId) {
        if self
            .active_client()
            .filter(|client| client.id() == client_id)
            .is_some()
        {
            let mut child = self.first_child();
            while let Some(ref c) = child {
                if let Some(session) = c.downcast_ref::<ui::Session>() {
                    session.select_chat(chat_id);
                    break;
                }

                child = c.first_child();
            }
        }
    }

    /// Opens or closes the currently viewed chat of the active session in
    /// TDLib. While a chat is closed, TDLib creates notifications for it.
    pub(crate) fn set_chats_open(&self, open: bool) {
        let mut child = self.first_child();
        while let Some(ref c) = child {
            if let Some(session) = c.downcast_ref::<ui::Session>() {
                session.set_chat_open(open);
                break;
            }

            child = c.first_child();
        }
    }
}
