use std::future::Future;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::OnceLock;

use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use regex::Regex;

use crate::config;
use crate::i18n::gettext_f;
use crate::APPLICATION_OPTS;
use crate::TEMP_DIR;

fn protocol_re() -> &'static Regex {
    static PROTOCOL_RE: OnceLock<Regex> = OnceLock::new();
    PROTOCOL_RE.get_or_init(|| Regex::new(r"^\w+://").unwrap())
}

#[derive(Debug)]
pub(crate) struct PaperPlaneSettings(gio::Settings);

impl Default for PaperPlaneSettings {
    fn default() -> Self {
        Self(gio::Settings::new(config::APP_ID))
    }
}

impl Deref for PaperPlaneSettings {
    type Target = gio::Settings;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&apos;")
        .replace('"', "&quot;")
}

/// Replace variables in the given string with the given dictionary.
///
/// The expected format to replace is `{name}`, where `name` is the first string
/// in the dictionary entry tuple.
// Function taken from Fractal: https://gitlab.gnome.org/GNOME/fractal/-/blob/main/src/utils.rs
pub(crate) fn freplace(s: String, args: &[(&str, &str)]) -> String {
    let mut s = s;
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// Forces emoji presentation for the given emoji by appending the variation
/// selector-16 (U+FE0F) if the emoji doesn't already have an explicit
/// presentation.
///
/// Some emoji like ❤ (U+2764) default to text presentation and would otherwise
/// be rendered as monochrome glyphs by Pango.
pub(crate) fn emoji_string(emoji: &str) -> String {
    if emoji.contains('\u{FE0E}') || emoji.contains('\u{FE0F}') {
        emoji.to_string()
    } else {
        format!("{emoji}\u{FE0F}")
    }
}

pub(crate) fn linkify(text: &str) -> String {
    if !protocol_re().is_match(text) {
        format!("http://{text}")
    } else {
        text.to_string()
    }
}

pub(crate) fn parse_formatted_text(formatted_text: tdlib::types::FormattedText) -> String {
    crate::rich_text::parse(&formatted_text).to_markup()
}

pub(crate) fn human_friendly_duration(mut seconds: i32) -> String {
    let hours = seconds / (60 * 60);
    if hours > 0 {
        seconds %= 60 * 60;
        let minutes = seconds / 60;
        if minutes > 0 {
            seconds %= 60;
            gettext_f(
                "{hours} h {minutes} min {seconds} s",
                &[
                    ("hours", &hours.to_string()),
                    ("minutes", &minutes.to_string()),
                    ("seconds", &seconds.to_string()),
                ],
            )
        } else {
            gettext_f(
                "{hours} h {seconds} s",
                &[
                    ("hours", &hours.to_string()),
                    ("seconds", &seconds.to_string()),
                ],
            )
        }
    } else {
        let minutes = seconds / 60;
        if minutes > 0 {
            seconds %= 60;
            if seconds > 0 {
                gettext_f(
                    "{minutes} min {seconds} s",
                    &[
                        ("minutes", &minutes.to_string()),
                        ("seconds", &seconds.to_string()),
                    ],
                )
            } else {
                gettext_f("{minutes} min", &[("minutes", &minutes.to_string())])
            }
        } else {
            gettext_f("{seconds} s", &[("seconds", &seconds.to_string())])
        }
    }
}

/// Returns the Paper Plane data directory (e.g. /home/bob/.local/share/paper-plane).
pub(crate) fn data_dir() -> &'static PathBuf {
    &APPLICATION_OPTS.get().unwrap().data_dir
}

/// Returns the Paper Plane temp directory (e.g. /tmp/paper-plane2-0).
pub(crate) fn temp_dir() -> Option<&'static PathBuf> {
    TEMP_DIR.get()
}

/// Spawn a future on the default `MainContext`
pub(crate) fn spawn<F: Future<Output = ()> + 'static>(fut: F) {
    let ctx = glib::MainContext::default();
    ctx.spawn_local(fut);
}

/// Returns a texture for the given minithumbnail, or `None` if it could not
/// be decoded.
pub(crate) fn texture_from_minithumbnail(
    minithumbnail: &tdlib::types::Minithumbnail,
) -> Option<gdk::Texture> {
    gdk::Texture::from_bytes(&glib::Bytes::from_owned(glib::base64_decode(
        &minithumbnail.data,
    )))
    .ok()
}

/// Returns the photo size that should be loaded for the given scale factor.
///
/// See https://core.telegram.org/api/files#image-thumbnail-types for more
/// information about photo sizes.
pub(crate) fn photo_size_for_scale_factor(
    sizes: &[tdlib::types::PhotoSize],
    scale_factor: i32,
) -> Option<tdlib::types::PhotoSize> {
    let last = || sizes.last().cloned();

    if scale_factor > 2 {
        return last();
    }

    let type_ = if scale_factor > 1 { "y" } else { "x" };

    sizes
        .iter()
        .find(|s| s.r#type == type_)
        .cloned()
        .or_else(last)
}

/// Opens the given URI with the default application.
pub(crate) fn open_uri(uri: &str) {
    gtk::UriLauncher::new(uri).launch(gtk::Window::NONE, gio::Cancellable::NONE, |_| {});
}

pub(crate) fn show_toast<W: IsA<gtk::Widget>>(widget: &W, title: impl Into<glib::GString>) {
    widget
        .ancestor(adw::ToastOverlay::static_type())
        .unwrap()
        .downcast::<adw::ToastOverlay>()
        .unwrap()
        .add_toast(
            adw::Toast::builder()
                .title(title)
                .timeout(3)
                .priority(adw::ToastPriority::High)
                .build(),
        );
}

pub(crate) fn ancestor<W: IsA<gtk::Widget>, T: IsA<gtk::Widget>>(widget: &W) -> T {
    widget
        .ancestor(T::static_type())
        .and_downcast::<T>()
        .unwrap()
}

pub(crate) fn unparent_children<W: IsA<gtk::Widget>>(widget: &W) {
    let mut child = widget.first_child();
    while let Some(child_) = child {
        child = child_.next_sibling();
        child_.unparent();
    }
}
