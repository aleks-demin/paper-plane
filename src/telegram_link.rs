/// Returns whether `url` points to a Telegram resource via the `tg:`
/// scheme or one of Telegram's HTTPS domains.
pub(crate) fn is_telegram_url(url: &str) -> bool {
    let url = url.trim();

    if url
        .get(..3)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("tg:"))
    {
        return true;
    }

    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }

    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port.split(':').next().unwrap_or(host_port);

    matches!(
        host.to_ascii_lowercase().as_str(),
        "t.me"
            | "www.t.me"
            | "telegram.me"
            | "www.telegram.me"
            | "telegram.dog"
            | "www.telegram.dog"
    )
}

#[cfg(test)]
mod tests {
    use super::is_telegram_url;

    #[test]
    fn recognizes_telegram_urls() {
        for url in [
            "tg://resolve?domain=paperplanechat",
            "TG://openmessage?chat_id=1&message_id=2",
            "tg:resolve?domain=paperplanechat",
            "https://t.me/paperplanechat",
            "http://t.me/paperplanechat/123",
            "https://www.t.me/paperplanechat",
            "https://telegram.me/paperplanechat",
            "https://telegram.dog/paperplanechat",
            "https://t.me:443/paperplanechat",
            "https://t.me/paperplanechat?foo=bar",
        ] {
            assert!(is_telegram_url(url), "{url}");
        }
    }

    #[test]
    fn rejects_non_telegram_urls() {
        for url in [
            "https://example.com/t.me",
            "https://example.com/",
            "https://t.me.example.com/chat",
            "https://not-t.me/chat",
            "mailto:user@example.com",
            "file:///tmp/tg://resolve",
            "tg",
            "",
        ] {
            assert!(!is_telegram_url(url), "{url}");
        }
    }
}
