use std::collections::BTreeMap;
#[cfg(windows)]
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use thiserror::Error;

use crate::ai::provider::ProviderKind;
use crate::app_info::KEYRING_SERVICE;

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("credential store error: {0}")]
    Store(String),
}

/// Serializes access to the Windows Credential Manager entries.
/// `windows-native-keyring-store` documents that concurrent operations across threads may not
/// sequence reliably, so all reads/writes pass through this lock.
fn secret_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Initializes the platform credential store once at startup.
pub fn init_store() -> Result<(), SecretError> {
    #[cfg(windows)]
    {
        let store = windows_native_keyring_store::Store::new()
            .map_err(|err| SecretError::Store(err.to_string()))?;
        keyring_core::set_default_store(store);
        Ok(())
    }

    #[cfg(not(windows))]
    {
        keyring_core::set_default_store(keyring_core::mock::Store::new());
        Ok(())
    }
}

fn open_entry(user: &str) -> Result<keyring_core::Entry, SecretError> {
    #[cfg(windows)]
    {
        // Use LocalMachine persistence (`CRED_PERSIST_LOCAL_MACHINE`) instead of Enterprise
        // roaming so API keys stay bound to this Windows machine.
        let modifiers = HashMap::from([("persistence", "local")]);
        keyring_core::Entry::new_with_modifiers(KEYRING_SERVICE, user, &modifiers)
            .map_err(|err| SecretError::Store(err.to_string()))
    }

    #[cfg(not(windows))]
    {
        keyring_core::Entry::new(KEYRING_SERVICE, user)
            .map_err(|err| SecretError::Store(err.to_string()))
    }
}

pub fn has_api_key_for(provider: ProviderKind) -> Result<bool, SecretError> {
    if provider.is_local() {
        return Ok(true);
    }
    Ok(get_api_key_for(provider)?.is_some())
}

pub fn get_api_key_for(provider: ProviderKind) -> Result<Option<String>, SecretError> {
    let Some(user) = provider.keyring_user() else {
        return Ok(None);
    };
    let _guard = secret_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = open_entry(user)?;
    match entry.get_password() {
        Ok(secret) => {
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(err) => Err(SecretError::Store(err.to_string())),
    }
}

pub fn set_api_key_for(provider: ProviderKind, key: &str) -> Result<(), SecretError> {
    let Some(user) = provider.keyring_user() else {
        return Ok(());
    };
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return delete_api_key_for(provider);
    }
    let _guard = secret_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = open_entry(user)?;
    entry
        .set_password(trimmed)
        .map_err(|err| SecretError::Store(err.to_string()))
}

pub fn delete_api_key_for(provider: ProviderKind) -> Result<(), SecretError> {
    let Some(user) = provider.keyring_user() else {
        return Ok(());
    };
    let _guard = secret_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = open_entry(user)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(err) => Err(SecretError::Store(err.to_string())),
    }
}

/// Returns whether each supported provider has a stored API key (local providers are always true).
pub fn provider_key_status() -> BTreeMap<String, bool> {
    let mut map = BTreeMap::new();
    for provider in ProviderKind::ALL {
        let ready = has_api_key_for(provider).unwrap_or(false);
        map.insert(provider.as_str().to_string(), ready);
    }
    map
}

pub fn get_api_key() -> Result<Option<String>, SecretError> {
    get_api_key_for(ProviderKind::OpenRouter)
}
