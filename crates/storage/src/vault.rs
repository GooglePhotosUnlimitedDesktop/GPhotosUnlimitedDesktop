use crate::{Result, StorageError};
use domain::AccountId;
use std::collections::HashMap;
use std::sync::Mutex;

/// Keeps one secret per account.
pub trait SecretVault: Send + Sync {
    fn store(&self, account: &AccountId, secret: &str) -> Result<()>;
    fn load(&self, account: &AccountId) -> Result<Option<String>>;
    fn delete(&self, account: &AccountId) -> Result<()>;
}

/// Windows Credential Manager, macOS Keychain or Linux Secret Service.
pub struct SystemVault {
    service: String,
}

impl SystemVault {
    pub fn new(service: impl Into<String>) -> Self {
        Self { service: service.into() }
    }

    fn entry(&self, account: &AccountId) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, account.as_str()).map_err(vault_error)
    }
}

/// Keeps the kind of failure and nothing the store may have echoed.
fn vault_error(error: keyring::Error) -> StorageError {
    StorageError::Vault(
        match error {
            keyring::Error::NoStorageAccess(_) => "access was denied",
            keyring::Error::TooLong(..) => "the secret is too long",
            keyring::Error::PlatformFailure(_) => "the operating system reported a failure",
            _ => "unexpected failure",
        }
        .into(),
    )
}

impl SecretVault for SystemVault {
    fn store(&self, account: &AccountId, secret: &str) -> Result<()> {
        self.entry(account)?.set_secret(secret.as_bytes()).map_err(vault_error)
    }

    fn load(&self, account: &AccountId) -> Result<Option<String>> {
        match self.entry(account)?.get_secret() {
            Ok(secret) => String::from_utf8(secret).map(Some).map_err(|_| StorageError::Vault("the secret is damaged".into())),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(vault_error(error)),
        }
    }

    fn delete(&self, account: &AccountId) -> Result<()> {
        match self.entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(vault_error(error)),
        }
    }
}

/// Reads what another vault still keeps and takes it over.
pub struct MovedVault<N, F> {
    now: N,
    former: F,
}

impl<N: SecretVault, F: SecretVault> MovedVault<N, F> {
    pub fn new(now: N, former: F) -> Self {
        Self { now, former }
    }
}

impl<N: SecretVault, F: SecretVault> SecretVault for MovedVault<N, F> {
    fn store(&self, account: &AccountId, secret: &str) -> Result<()> {
        self.now.store(account, secret)?;
        self.former.delete(account)
    }

    fn load(&self, account: &AccountId) -> Result<Option<String>> {
        if let Some(secret) = self.now.load(account)? {
            return Ok(Some(secret));
        }
        let Some(secret) = self.former.load(account)? else { return Ok(None) };
        self.now.store(account, &secret)?;
        // The only other copy goes once the new one was read back.
        if self.now.load(account)?.as_deref() == Some(secret.as_str()) {
            self.former.delete(account)?;
        }
        Ok(Some(secret))
    }

    fn delete(&self, account: &AccountId) -> Result<()> {
        self.now.delete(account).and(self.former.delete(account))
    }
}

/// For tests.
#[derive(Default)]
pub struct MemoryVault(Mutex<HashMap<AccountId, String>>);

impl SecretVault for MemoryVault {
    fn store(&self, account: &AccountId, secret: &str) -> Result<()> {
        self.0.lock().expect("vault lock").insert(account.clone(), secret.into());
        Ok(())
    }

    fn load(&self, account: &AccountId) -> Result<Option<String>> {
        Ok(self.0.lock().expect("vault lock").get(account).cloned())
    }

    fn delete(&self, account: &AccountId) -> Result<()> {
        self.0.lock().expect("vault lock").remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_moves_when_it_is_read() {
        let account = crate::Db::in_memory().unwrap().add_profile("a@example.com").unwrap().id;
        let vault = MovedVault::new(MemoryVault::default(), MemoryVault::default());
        assert_eq!(vault.load(&account).unwrap(), None);
        vault.former.store(&account, "old").unwrap();
        assert_eq!(vault.load(&account).unwrap().as_deref(), Some("old"));
        assert_eq!(vault.former.load(&account).unwrap(), None);
        assert_eq!(vault.now.load(&account).unwrap().as_deref(), Some("old"));
        vault.former.store(&account, "stale").unwrap();
        vault.store(&account, "new").unwrap();
        assert_eq!(vault.load(&account).unwrap().as_deref(), Some("new"));
        vault.former.store(&account, "stale").unwrap();
        vault.delete(&account).unwrap();
        assert_eq!(vault.load(&account).unwrap(), None);
    }
}
