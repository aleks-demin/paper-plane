use std::path::Path;

use ashpd::desktop::background::Background;
use gettextrs::gettext;
use gtk::gio;
use gtk::prelude::*;

use crate::config;
use crate::utils;

#[derive(Clone, Copy, Debug)]
pub(crate) struct BackgroundStatus {
    pub(crate) run_in_background: bool,
    pub(crate) auto_start: bool,
}

/// Returns whether the Background portal can be used.
///
/// The portal only allows autostart management for sandboxed applications.
pub(crate) fn is_supported() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// Requests background access and, if `auto_start` is enabled, automatic
/// startup at login through the Background portal.
pub(crate) async fn request_background(auto_start: bool) -> anyhow::Result<BackgroundStatus> {
    let reason = gettext("Start Paper Plane in the background when you log in");
    let mut request = Background::request()
        .auto_start(auto_start)
        .reason(reason.as_str());

    if auto_start {
        let exe = std::env::current_exe()?;
        request = request.command([
            exe.to_string_lossy().into_owned(),
            "--background".to_owned(),
        ]);
    }

    let response = request.send().await?.response()?;
    Ok(BackgroundStatus {
        run_in_background: response.run_in_background(),
        auto_start: response.auto_start(),
    })
}

/// Ensures the host autostart entry matches the stored preference.
pub(crate) fn reconcile() {
    if !is_supported() {
        return;
    }

    let settings = gio::Settings::new(config::APP_ID);
    if !settings.boolean("start-on-login") {
        return;
    }

    utils::spawn(async move {
        match request_background(true).await {
            Ok(status) => {
                if !status.auto_start {
                    log::warn!("Autostart was not granted by the Background portal");
                    if let Err(err) = settings.set_boolean("start-on-login", false) {
                        log::warn!("Failed to disable 'start-on-login': {err}");
                    }
                }
            }
            Err(err) => log::warn!("Failed to reconcile autostart: {err}"),
        }
    });
}
