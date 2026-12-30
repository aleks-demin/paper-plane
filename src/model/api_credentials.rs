use std::fmt;

use anyhow::Context;
use gtk::gio;
use gtk::prelude::SettingsExt;

use crate::config;
use crate::APPLICATION_OPTS;

const KEYRING_LABEL: &str = "Paper Plane Telegram API Hash";
const PURPOSE: &str = "telegram-api-credentials";
const SETTINGS_KEY_API_ID: &str = "api-id";

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ApiCredentials {
    pub(crate) id: i32,
    pub(crate) hash: String,
}

impl fmt::Debug for ApiCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiCredentials")
            .field("id", &self.id)
            .field("hash", &"[REDACTED]")
            .finish()
    }
}

impl ApiCredentials {
    fn builtin() -> Self {
        Self {
            id: config::TG_API_ID,
            hash: config::TG_API_HASH.to_owned(),
        }
    }

    /// Returns credentials stored by the user, if any.
    pub(crate) async fn load_default() -> Option<Self> {
        let id = stored_id()?;
        let hash = match load_hash_from_keyring().await {
            Ok(Some(hash)) => hash,
            Ok(None) => return None,
            Err(e) => {
                log::warn!("Could not load API credentials from the system keyring: {e}");
                return None;
            }
        };

        Some(Self { id, hash })
    }

    /// Stores credentials in GSettings and the system keyring.
    pub(crate) async fn store_default(id: i32, hash: String) -> anyhow::Result<()> {
        let hash = hash.trim().to_owned();
        if id <= 0 || hash.is_empty() {
            anyhow::bail!("Invalid API credentials");
        }

        store_hash_in_keyring(&hash).await?;

        let settings = gio::Settings::new(config::APP_ID);
        settings
            .set_int(SETTINGS_KEY_API_ID, id)
            .context("Failed to store API ID")?;

        Ok(())
    }

    /// Removes stored credentials.
    pub(crate) async fn clear_default() -> anyhow::Result<()> {
        clear_from_keyring().await?;

        let settings = gio::Settings::new(config::APP_ID);
        settings.reset(SETTINGS_KEY_API_ID);

        Ok(())
    }

    /// Resolves the credentials to use for a client.
    pub(crate) async fn resolve() -> Self {
        if let Some(credentials) = cli_credentials() {
            return credentials;
        }

        if let Some(credentials) = Self::load_default().await {
            return credentials;
        }

        Self::builtin()
    }
}

fn stored_id() -> Option<i32> {
    let id = gio::Settings::new(config::APP_ID).int(SETTINGS_KEY_API_ID);

    if id <= 0 {
        None
    } else {
        Some(id)
    }
}

fn cli_credentials() -> Option<ApiCredentials> {
    let opts = APPLICATION_OPTS.get()?;

    match (&opts.client_id, &opts.client_secret) {
        (Some(id), Some(hash)) => Some(ApiCredentials {
            id: *id,
            hash: hash.clone(),
        }),
        _ => None,
    }
}

fn attributes() -> [(&'static str, &'static str); 2] {
    [("application", config::APP_ID), ("purpose", PURPOSE)]
}

async fn open_keyring() -> anyhow::Result<oo7::Keyring> {
    oo7::Keyring::new()
        .await
        .context("Failed to connect to the system keyring")
}

async fn unlock_keyring(keyring: &oo7::Keyring) -> anyhow::Result<()> {
    if keyring
        .is_locked()
        .await
        .context("Failed to check the system keyring lock state")?
    {
        keyring
            .unlock()
            .await
            .context("Failed to unlock the system keyring")?;
    }

    Ok(())
}

async fn load_hash_from_keyring() -> anyhow::Result<Option<String>> {
    let keyring = open_keyring().await?;

    // Don't prompt to unlock the keyring just to look for optional credentials.
    if keyring
        .is_locked()
        .await
        .context("Failed to check the system keyring lock state")?
    {
        return Ok(None);
    }

    let items = keyring
        .search_items(&attributes())
        .await
        .context("Failed to search the system keyring")?;

    for item in items {
        let secret = match item.secret().await {
            Ok(secret) => secret,
            Err(e) => {
                log::warn!("Ignoring unreadable API credentials in the system keyring: {e}");
                continue;
            }
        };
        let Some(hash) = secret.as_str() else {
            log::warn!("Ignoring API credentials with invalid encoding in the system keyring");
            continue;
        };
        let hash = hash.trim();

        if !hash.is_empty() {
            return Ok(Some(hash.to_owned()));
        }

        log::warn!("Ignoring invalid API credentials in the system keyring");
    }

    Ok(None)
}

async fn store_hash_in_keyring(hash: &str) -> anyhow::Result<()> {
    let keyring = open_keyring().await?;
    unlock_keyring(&keyring).await?;
    keyring
        .create_item(KEYRING_LABEL, &attributes(), oo7::Secret::text(hash), true)
        .await
        .context("Failed to store API credentials in the system keyring")?;

    Ok(())
}

async fn clear_from_keyring() -> anyhow::Result<()> {
    let keyring = open_keyring().await?;
    unlock_keyring(&keyring).await?;
    keyring
        .delete(&attributes())
        .await
        .context("Failed to remove API credentials from the system keyring")?;

    Ok(())
}
