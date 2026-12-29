use std::cell::RefCell;

use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use gtk::prelude::*;
use gtk::CompositeTemplate;

use crate::model;
use crate::rich_text::PreviewText;
use crate::strings;
use crate::utils;

/// Maximum number of characters shown in a search result excerpt.
const EXCERPT_MAX_CHARS: usize = 180;

/// Number of characters kept before the first match in an excerpt.
const EXCERPT_CONTEXT_BEFORE: usize = 60;

/// Sender colors matching the message bubbles.
const SENDER_COLOR_CLASSES: &[&str] = &[
    "sender-text-red",
    "sender-text-orange",
    "sender-text-violet",
    "sender-text-green",
    "sender-text-cyan",
    "sender-text-blue",
    "sender-text-pink",
];

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/chat_search/row.ui")]
    pub(crate) struct ChatSearchResultRow {
        pub(super) message: RefCell<Option<model::Message>>,
        #[template_child]
        pub(super) sender_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) timestamp_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) media_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) snippet_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatSearchResultRow {
        const NAME: &'static str = "PaplChatSearchResultRow";
        type Type = super::ChatSearchResultRow;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("chatsearchresultrow");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatSearchResultRow {
        fn dispose(&self) {
            utils::unparent_children(&*self.obj());
        }
    }
    impl WidgetImpl for ChatSearchResultRow {}
}

glib::wrapper! {
    pub(crate) struct ChatSearchResultRow(ObjectSubclass<imp::ChatSearchResultRow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChatSearchResultRow {
    pub(crate) fn new(message: &model::Message, query: &str) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_message(message, query);
        obj
    }

    pub(crate) fn message(&self) -> model::Message {
        self.imp().message.borrow().clone().unwrap()
    }

    fn set_message(&self, message: &model::Message, query: &str) {
        let imp = self.imp();

        let sender = if message.is_outgoing() {
            gettext("You")
        } else {
            strings::message_sender(&message.sender(), false)
        };
        imp.sender_label.set_label(&sender);

        let sender_color =
            SENDER_COLOR_CLASSES[message.sender().id() as usize % SENDER_COLOR_CLASSES.len()];
        imp.sender_label.add_css_class(sender_color);

        let timestamp = search_result_timestamp(message.date());
        imp.timestamp_label.set_label(&timestamp);

        if let Some(symbol) = media_symbol(message) {
            imp.media_label.set_label(symbol);
            imp.media_label.set_visible(true);
        } else {
            imp.media_label.set_label("");
            imp.media_label.set_visible(false);
        }

        let content = message_preview_text(message);
        let markup = excerpt_markup(&content, query);
        if markup.is_empty() {
            imp.snippet_label.set_text("");
        } else {
            imp.snippet_label.set_markup(&markup);
        }

        imp.message.replace(Some(message.clone()));
    }
}

/// Formats the date of a search result compactly, keeping recent dates
/// relative and using the full date for older messages.
fn search_result_timestamp(date: i32) -> String {
    let Some(datetime_now) = glib::DateTime::now_local().ok() else {
        return String::new();
    };
    let Some(datetime) = glib::DateTime::from_unix_utc(date as i64)
        .and_then(|datetime| datetime.to_local())
        .ok()
    else {
        return String::new();
    };

    let difference = datetime_now.difference(&datetime);
    let hours_difference = difference.as_hours();
    let days_difference = difference.as_days();

    let format = if hours_difference <= 16 {
        // Translators: This is a time representation, without seconds.
        gettext("%l:%M %p")
    } else if days_difference < 6 {
        // Show the day of the week.
        "%a".to_owned()
    } else if days_difference < 364 {
        // Show the day and the month.
        "%d %b".to_owned()
    } else {
        gettext("%x")
    };

    datetime.format(&format).unwrap_or_default().to_string()
}

/// Returns the message text to preview in search results. For visual media the
/// caption is shown directly, since the media symbol already replaces the
/// "Photo"/"Video" prefix.
fn message_preview_text(message: &model::Message) -> String {
    use tdlib::enums::MessageContent::*;

    match &message.content().0 {
        MessagePhoto(data) => PreviewText::from_formatted_text(&data.caption).redacted(),
        MessageVideo(data) => PreviewText::from_formatted_text(&data.caption).redacted(),
        MessageAnimation(data) => PreviewText::from_formatted_text(&data.caption).redacted(),
        MessageExpiredPhoto | MessageExpiredVideo | MessageVideoNote(_) => String::new(),
        _ => strings::message_content(message),
    }
}

/// Returns an emoji representing the visual media of the message, if any.
fn media_symbol(message: &model::Message) -> Option<&'static str> {
    use tdlib::enums::MessageContent::*;

    match message.content().0 {
        MessagePhoto(_) | MessageExpiredPhoto => Some("🖼️"),
        MessageVideo(_) | MessageExpiredVideo | MessageVideoNote(_) | MessageAnimation(_) => {
            Some("🎬")
        }
        _ => None,
    }
}

/// Builds a short excerpt around the first query match, with matching terms
/// emphasized with Pango markup. The returned string is escaped and safe to
/// pass to `GtkLabel::set_markup`.
pub(super) fn excerpt_markup(text: &str, query: &str) -> String {
    let normalized = normalize_whitespace(text);
    let chars: Vec<char> = normalized.chars().collect();
    if chars.is_empty() {
        return String::new();
    }

    let ranges = highlight_ranges(&chars, query);
    let (start, end) = match ranges.first() {
        Some(&(first_start, _)) => {
            let start = first_start.saturating_sub(EXCERPT_CONTEXT_BEFORE);
            let end = (start + EXCERPT_MAX_CHARS).min(chars.len());
            (start, end)
        }
        None => (0, EXCERPT_MAX_CHARS.min(chars.len())),
    };

    let mut markup = String::new();
    if start > 0 {
        markup.push('…');
    }

    let mut cursor = start;
    for &(match_start, match_end) in &ranges {
        if match_end <= start || match_start >= end {
            continue;
        }
        let match_start = match_start.max(start);
        let match_end = match_end.min(end);

        if match_start > cursor {
            push_escaped(&mut markup, &chars[cursor..match_start]);
        }

        markup.push_str("<span weight=\"bold\">");
        push_escaped(&mut markup, &chars[match_start..match_end]);
        markup.push_str("</span>");
        cursor = match_end;
    }

    if cursor < end {
        push_escaped(&mut markup, &chars[cursor..end]);
    }
    if end < chars.len() {
        markup.push('…');
    }

    markup
}

fn normalize_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Finds all non-overlapping ranges of query terms in `chars`, in character
/// indices. Matching is case-insensitive and Unicode-aware.
fn highlight_ranges(chars: &[char], query: &str) -> Vec<(usize, usize)> {
    let terms: Vec<Vec<String>> = query
        .split_whitespace()
        .map(|term| {
            term.chars()
                .map(|c| c.to_lowercase().collect::<String>())
                .collect::<Vec<_>>()
        })
        .filter(|term| !term.is_empty())
        .collect();

    let mut ranges = Vec::new();
    for term in &terms {
        let mut index = 0;
        while index + term.len() <= chars.len() {
            let matches = term.iter().enumerate().all(|(offset, expected)| {
                chars[index + offset].to_lowercase().eq(expected.chars())
            });
            if matches {
                ranges.push((index, index + term.len()));
                index += term.len();
            } else {
                index += 1;
            }
        }
    }

    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut() {
            if range.0 <= last.1 {
                last.1 = last.1.max(range.1);
                continue;
            }
        }
        merged.push(range);
    }
    merged
}

fn push_escaped(out: &mut String, chars: &[char]) {
    let text: String = chars.iter().collect();
    out.push_str(&utils::escape(&text));
}
