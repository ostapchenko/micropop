//! API keys, kept in the macOS Keychain.

use std::error::Error;
use std::fmt;

/// The Keychain service every Micropop item is filed under.
const KEYCHAIN_SERVICE: &str = "com.ostapchen.micropop";

/// Why a key could not be read or saved. It never carries the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// The Keychain did not allow access, for example because it is locked.
    NoAccess(String),
    /// The saved item is not text.
    Unreadable,
    /// The Keychain reported another failure.
    Keychain(String),
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAccess(reason) => write!(f, "The Keychain did not allow access: {reason}"),
            Self::Unreadable => f.write_str("The saved key could not be read"),
            Self::Keychain(reason) => write!(f, "The Keychain failed: {reason}"),
        }
    }
}

impl Error for SecretError {}

/// An API key on its way between Settings, the Keychain and a service.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// The key in this text, without the spaces and line ends that copying can add.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.trim().to_owned())
    }

    /// Whether there is no key, which means deleting the saved one.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The key itself.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(hidden)")
    }
}

/// Where API keys are kept, one per service such as `stt.deepgram`.
pub trait Secrets {
    /// The saved key of a service, if there is one.
    ///
    /// # Errors
    /// When the store cannot be read.
    fn get(&self, service: &str) -> Result<Option<ApiKey>, SecretError>;

    /// Saves the key of a service; an empty key deletes it.
    ///
    /// # Errors
    /// When the store cannot be changed.
    fn set(&self, service: &str, key: &ApiKey) -> Result<(), SecretError>;
}

/// What saving a value means.
enum Change<'a> {
    Save(&'a ApiKey),
    Delete,
}

impl<'a> Change<'a> {
    fn of(key: &'a ApiKey) -> Self {
        if key.is_empty() {
            Self::Delete
        } else {
            Self::Save(key)
        }
    }
}

/// Keys in the owner's login Keychain.
#[derive(Debug, Default)]
pub struct KeychainSecrets;

impl KeychainSecrets {
    fn entry(service: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(KEYCHAIN_SERVICE, service).map_err(|error| failure(&error))
    }
}

impl Secrets for KeychainSecrets {
    fn get(&self, service: &str) -> Result<Option<ApiKey>, SecretError> {
        found(Self::entry(service)?.get_password())
    }

    fn set(&self, service: &str, key: &ApiKey) -> Result<(), SecretError> {
        let entry = Self::entry(service)?;
        match Change::of(key) {
            Change::Save(key) => entry
                .set_password(key.as_str())
                .map_err(|error| failure(&error)),
            Change::Delete => deleted(entry.delete_credential()),
        }
    }
}

fn found(read: keyring::Result<String>) -> Result<Option<ApiKey>, SecretError> {
    match read {
        Ok(key) => Ok(Some(ApiKey::new(&key))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(failure(&error)),
    }
}

fn deleted(delete: keyring::Result<()>) -> Result<(), SecretError> {
    match delete {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(failure(&error)),
    }
}

// The library's error is not kept: for unreadable data its `Debug` prints the stored bytes.
fn failure(error: &keyring::Error) -> SecretError {
    match error {
        keyring::Error::NoStorageAccess(reason) => SecretError::NoAccess(reason.to_string()),
        keyring::Error::BadEncoding(_) | keyring::Error::BadDataFormat(..) => {
            SecretError::Unreadable
        }
        other => SecretError::Keychain(other.to_string()),
    }
}

/// Keys held in memory, standing in for the Keychain.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemorySecrets {
    keys: std::cell::RefCell<std::collections::HashMap<String, ApiKey>>,
}

#[cfg(test)]
impl Secrets for MemorySecrets {
    fn get(&self, service: &str) -> Result<Option<ApiKey>, SecretError> {
        Ok(self.keys.borrow().get(service).cloned())
    }

    fn set(&self, service: &str, key: &ApiKey) -> Result<(), SecretError> {
        match Change::of(key) {
            Change::Save(key) => self
                .keys
                .borrow_mut()
                .insert(service.to_owned(), key.clone()),
            Change::Delete => self.keys.borrow_mut().remove(service),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_key_is_trimmed_and_never_shown_by_debug() {
        let key = ApiKey::new(" sk-secret\n");
        assert_eq!(key.as_str(), "sk-secret");
        assert!(!format!("{key:?}").contains("secret"));
        assert!(ApiKey::new(" \n").is_empty());
    }

    #[test]
    fn a_missing_key_is_none_and_a_saved_one_is_returned() {
        let secrets = MemorySecrets::default();
        assert_eq!(secrets.get("stt.deepgram").unwrap(), None);
        secrets.set("stt.deepgram", &ApiKey::new("abc")).unwrap();
        secrets.set("stt.deepgram", &ApiKey::new("def")).unwrap();
        assert_eq!(
            secrets.get("stt.deepgram").unwrap(),
            Some(ApiKey::new("def"))
        );
        assert_eq!(secrets.get("stt.other").unwrap(), None);
    }

    #[test]
    fn an_empty_key_deletes_and_deleting_a_missing_one_succeeds() {
        let secrets = MemorySecrets::default();
        secrets.set("stt.deepgram", &ApiKey::new("abc")).unwrap();
        secrets.set("stt.deepgram", &ApiKey::new("")).unwrap();
        assert_eq!(secrets.get("stt.deepgram").unwrap(), None);
        secrets.set("stt.deepgram", &ApiKey::new("")).unwrap();
    }

    #[test]
    fn a_missing_keychain_item_is_not_an_error() {
        assert_eq!(found(Err(keyring::Error::NoEntry)).unwrap(), None);
        assert_eq!(found(Ok("abc".into())).unwrap(), Some(ApiKey::new("abc")));
        assert!(deleted(Err(keyring::Error::NoEntry)).is_ok());
        assert!(deleted(Ok(())).is_ok());
    }

    #[test]
    fn keychain_failures_are_passed_on() {
        let denied = keyring::Error::NoStorageAccess("locked".into());
        assert_eq!(
            found(Err(denied)),
            Err(SecretError::NoAccess("locked".into()))
        );
        let broken = keyring::Error::PlatformFailure("boom".into());
        assert_eq!(
            deleted(Err(broken)),
            Err(SecretError::Keychain("Platform failure: boom".into()))
        );
    }

    #[test]
    fn an_error_about_unreadable_data_does_not_carry_the_key() {
        let bytes = b"sk-secret".to_vec();
        for source in [
            keyring::Error::BadEncoding(bytes.clone()),
            keyring::Error::BadDataFormat(bytes, "bad".into()),
        ] {
            let error = found(Err(source)).unwrap_err();
            assert_eq!(error, SecretError::Unreadable);
            // 115, 107 are the bytes of "sk" as Debug would list them.
            let shown = format!("{error} {error:?}");
            assert!(
                !shown.contains("sk-") && !shown.contains("115, 107"),
                "{shown}"
            );
        }
    }
}
