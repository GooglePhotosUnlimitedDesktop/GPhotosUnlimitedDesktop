use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

/// Stable identifier of a Google account.
///
/// It is derived from the normalized address, so it can be written to logs and
/// used as a database key without revealing the address.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountId(String);

impl AccountId {
    pub fn from_email(email: &str) -> Self {
        let digest = Sha256::digest(normalize_email(email).as_bytes());
        Self(hex::encode(&digest[..16]))
    }

    /// Rebuilds an identifier that was previously persisted.
    pub fn from_stored(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Canonical spelling of a mailbox. Gmail ignores dots and `+suffix`.
pub fn normalize_email(email: &str) -> String {
    let address = email.trim().to_lowercase();
    match address.rsplit_once('@') {
        Some((local, "gmail.com" | "googlemail.com")) => {
            let local = local.split('+').next().unwrap_or_default().replace('.', "");
            format!("{local}@gmail.com")
        }
        _ => address,
    }
}

/// A signed-in account as shown to the user. Never carries credentials.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: AccountId,
    pub email: String,
    pub display_name: String,
    /// Index into the UI's avatar palette.
    pub avatar_color: u8,
    pub is_default: bool,
    pub needs_sign_in: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmail_spellings_are_one_account() {
        assert_eq!(AccountId::from_email("J.Doe+x@Gmail.com"), AccountId::from_email("jdoe@googlemail.com"));
        assert_ne!(AccountId::from_email("j.doe@example.com"), AccountId::from_email("jdoe@example.com"));
    }

    #[test]
    fn identifier_does_not_contain_the_address() {
        assert!(!AccountId::from_email("someone@example.com").as_str().contains("someone"));
    }
}
