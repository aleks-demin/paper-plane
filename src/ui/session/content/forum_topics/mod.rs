mod dialog;
mod topic_bar;

use adw::prelude::*;
use gettextrs::gettext;

use crate::model;
use crate::utils;

pub(crate) use self::dialog::ForumTopicDialog;
pub(crate) use self::topic_bar::ForumTopicBar;

pub(crate) fn show_edit_dialog(parent: Option<&gtk::Window>, topic: &model::ForumTopic) {
    let dialog = ForumTopicDialog::new(&topic.chat_(), Some(topic));
    dialog.present(parent);
}

pub(crate) fn toggle_closed(topic: &model::ForumTopic, is_closed: bool) {
    let chat = topic.chat_();
    let topic_id = topic.id();
    let client_id = chat.session_().client_().id();
    utils::spawn(async move {
        if let Err(err) = tdlib::functions::toggle_forum_topic_is_closed(
            chat.id(),
            topic_id,
            is_closed,
            client_id,
        )
        .await
        {
            log::warn!("Failed to toggle topic closed state: {err:?}");
        }
    });
}

pub(crate) fn toggle_pinned(topic: &model::ForumTopic, is_pinned: bool) {
    let chat = topic.chat_();
    let topic_id = topic.id();
    let client_id = chat.session_().client_().id();
    utils::spawn(async move {
        if let Err(err) = tdlib::functions::toggle_forum_topic_is_pinned(
            chat.id(),
            topic_id,
            is_pinned,
            client_id,
        )
        .await
        {
            log::warn!("Failed to toggle topic pinned state: {err:?}");
        }
    });
}

pub(crate) async fn confirm_and_delete_topic(
    parent: Option<&gtk::Window>,
    topic: &model::ForumTopic,
) -> bool {
    let Some(parent) = parent else {
        return false;
    };

    let dialog = adw::AlertDialog::new(
        Some(&gettext("Delete topic?")),
        Some(&gettext(
            "Do you want to delete this topic? All its messages will be deleted.",
        )),
    );
    dialog.add_responses(&[("no", &gettext("_No")), ("yes", &gettext("_Yes"))]);
    dialog.set_default_response(Some("no"));
    dialog.set_close_response("no");
    dialog.set_response_appearance("yes", adw::ResponseAppearance::Destructive);

    if dialog.choose_future(Some(parent)).await != "yes" {
        return false;
    }

    let chat = topic.chat_();
    let topic_id = topic.id();
    let client_id = chat.session_().client_().id();
    match tdlib::functions::delete_forum_topic(chat.id(), topic_id, client_id).await {
        Ok(()) => {
            if let Some(list) = chat.forum_topic_list() {
                list.remove_topic(topic_id);
            }
            true
        }
        Err(err) => {
            log::warn!("Failed to delete topic: {err:?}");
            false
        }
    }
}


