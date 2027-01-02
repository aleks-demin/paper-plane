// TODO: This has been added because of the gettext macros. Remove this
// when the macros are either fixed or removed (check #94).
#![allow(clippy::format_push_string)]

mod application;
mod autostart;
mod ui;
#[rustfmt::skip]
#[allow(clippy::all)]
mod config;
mod expressions;
mod i18n;
mod model;
mod rich_text;
mod strings;
mod telegram_link;
mod types;
mod utils;

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::OnceLock;

use gettextrs::gettext;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use temp_dir::TempDir;

use self::application::Application;

pub(crate) static APPLICATION_OPTS: OnceLock<ApplicationOptions> = OnceLock::new();
pub(crate) static TEMP_DIR: OnceLock<PathBuf> = OnceLock::new();

fn main() -> glib::ExitCode {
    let app = setup_cli(Application::default());

    // Command line handling
    app.connect_handle_local_options(|_, dict| {
        if dict.contains("version") {
            // Print version ...
            println!("paper-plane {}", config::VERSION);
            // ... and exit application.
            std::ops::ControlFlow::Break(glib::ExitCode::new(1))
        } else {
            adw::init().expect("Failed to init GTK/libadwaita");
            ui::init();

            // Prepare i18n
            gettextrs::bindtextdomain(config::GETTEXT_PACKAGE, config::LOCALEDIR)
                .expect("Unable to bind the text domain");
            gettextrs::textdomain(config::GETTEXT_PACKAGE)
                .expect("Unable to switch to the text domain");

            glib::set_application_name("Paper Plane");

            gio::resources_register(
                &gio::Resource::load(config::RESOURCES_FILE)
                    .expect("Could not load gresource file"),
            );
            gio::resources_register(
                &gio::Resource::load(config::UI_RESOURCES_FILE)
                    .expect("Could not load UI gresource file"),
            );

            let log_level = match dict.lookup::<String>("log-level").unwrap() {
                Some(level) => log::Level::from_str(&level).expect("Error on parsing log-level"),
                // Standard log levels if not specified by user
                None => log::Level::Warn,
            };

            let mut application_opts = ApplicationOptions::default();

            std::env::set_var("RUST_LOG", log_level.as_str());
            pretty_env_logger::init();

            if dict.contains("test-dc") {
                application_opts.test_dc = true;
            }

            if dict.contains("background") {
                application_opts.background = true;
            }

            let client_id: Option<i32> = dict.lookup("client-id").unwrap();
            let client_secret: Option<String> = dict.lookup("client-secret").unwrap();

            match (client_id, client_secret) {
                (Some(client_id), Some(client_secret)) => {
                    application_opts.client_id = Some(client_id);
                    application_opts.client_secret = Some(client_secret);
                }
                (None, None) => (),
                _ => {
                    log::error!("Both client-id and client-secret must be set together");
                    return std::ops::ControlFlow::Break(glib::ExitCode::new(1));
                }
            };

            APPLICATION_OPTS.set(application_opts).unwrap();

            std::ops::ControlFlow::Continue(())
        }
    });

    // Create temp directory.
    // This value must live during the entire execution of the app.
    let temp_dir = TempDir::with_prefix("paper-plane");
    match &temp_dir {
        Ok(temp_dir) => {
            TEMP_DIR.set(temp_dir.path().to_path_buf()).unwrap();
        }
        Err(e) => {
            log::warn!("Error creating temp directory: {e:?}");
        }
    }

    let exit_code = app.run();

    // libtdjson destroys its global client manager through C++ static
    // destructors during process teardown, which races against its
    // still-running worker threads, leaving the process hanging or
    // segfaulting after the window is closed. Everything is already
    // persisted at this point (tdlib writes its database incrementally),
    // so terminate the process without running any destructors.
    drop(temp_dir);
    unsafe { libc::_exit(exit_code.get().into()) }
}

/// Global options for the application
#[derive(Debug)]
pub(crate) struct ApplicationOptions {
    pub(crate) data_dir: PathBuf,
    pub(crate) test_dc: bool,
    pub(crate) background: bool,
    pub(crate) client_id: Option<i32>,
    pub(crate) client_secret: Option<String>,
}
impl Default for ApplicationOptions {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::from(glib::user_data_dir().to_str().unwrap()).join("paper-plane"),
            test_dc: Default::default(),
            background: false,
            client_id: None,
            client_secret: None,
        }
    }
}

fn setup_cli<A: IsA<gio::Application>>(app: A) -> A {
    app.add_main_option(
        "version",
        b'v'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        &gettext("Prints application version"),
        None,
    );

    app.add_main_option(
        "log-level",
        b'l'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        &gettext("Specify the minimum log level"),
        Some("error|warn|info|debug|trace"),
    );

    app.add_main_option(
        "client-id",
        b'c'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::Int,
        &gettext("Override the builtin client id"),
        None,
    );

    app.add_main_option(
        "client-secret",
        b's'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        &gettext("Override the builtin client secret"),
        None,
    );

    app.add_main_option(
        "test-dc",
        b't'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        &gettext("Whether to use a test data center on first account"),
        None,
    );

    app.add_main_option(
        "background",
        b'b'.into(),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        &gettext("Start in the background without showing the main window"),
        None,
    );

    app
}
