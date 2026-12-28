mod chat_picker;
mod dialog;
mod icon_picker;
mod membership_dialog;

use gtk::glib;

pub(crate) use self::chat_picker::ChatFolderChatPicker;
pub(crate) use self::dialog::ChatFolderDialog;
pub(crate) use self::icon_picker::ChatFolderIconPicker;
pub(crate) use self::membership_dialog::ChatFolderMembershipDialog;

#[derive(Clone, Debug, Default, glib::Boxed)]
#[boxed_type(name = "BoxedChatIds")]
pub(crate) struct BoxedChatIds(pub(crate) Vec<i64>);

pub(crate) const FOLDER_ICON_NAMES: &[&str] = &[
    "All", "Unread", "Unmuted", "Bots", "Channels", "Groups", "Private", "Custom", "Setup", "Cat",
    "Crown", "Favorite", "Flower", "Game", "Home", "Love", "Mask", "Party", "Sport", "Study",
    "Trade", "Travel", "Work", "Airplane", "Book", "Light", "Like", "Money", "Note", "Palette",
];

pub(crate) fn folder_icon_name(icon: &str) -> &'static str {
    match icon {
        "Airplane" => "airplane-mode-symbolic",
        "All" => "all-chats-symbolic",
        "Book" => "accessories-dictionary-symbolic",
        "Bots" => "applications-engineering-symbolic",
        "Channels" => "chat-symbolic",
        "Crown" | "Favorite" => "starred-symbolic",
        "Custom" => "folder-symbolic",
        "Game" => "applications-games-symbolic",
        "Groups" => "system-users-symbolic",
        "Home" => "user-home-symbolic",
        "Light" => "weather-clear-symbolic",
        "Like" | "Love" => "emote-love-symbolic",
        "Note" => "accessories-text-editor-symbolic",
        "Palette" => "applications-graphics-symbolic",
        "Private" => "avatar-default-symbolic",
        "Setup" => "emblem-system-symbolic",
        "Study" => "accessories-dictionary-symbolic",
        "Travel" => "emoji-travel-symbolic",
        "Unmuted" => "preferences-system-notifications-symbolic",
        "Unread" => "mail-unread-symbolic",
        "Work" => "briefcase-symbolic",
        _ => "folder-symbolic",
    }
}
