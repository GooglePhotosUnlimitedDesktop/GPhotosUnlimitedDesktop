use crate::{Db, Result, StorageError, now_ms};
use domain::{AccountId, AccountSettings, BackupRule, Profile};
use rusqlite::{OptionalExtension as _, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

fn profile(row: &Row<'_>) -> rusqlite::Result<Profile> {
    Ok(Profile {
        id: AccountId::from_stored(row.get::<_, String>(0)?),
        email: row.get(1)?,
        display_name: row.get(2)?,
        avatar_color: row.get(3)?,
        is_default: row.get(4)?,
        needs_sign_in: row.get(5)?,
    })
}

impl Db {
    pub fn value<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let text: Option<String> = self.lock().query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
        Ok(text.map(|text| serde_json::from_str(&text)).transpose()?)
    }

    pub fn set_value<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let text = serde_json::to_string(value)?;
        self.lock().execute("INSERT INTO settings VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2", params![key, text])?;
        Ok(())
    }

    pub fn profiles(&self) -> Result<Vec<Profile>> {
        let db = self.lock();
        let mut statement =
            db.prepare("SELECT id, email, display_name, avatar_color, is_default, needs_sign_in FROM profiles ORDER BY created_at, id")?;
        let rows = statement.query_map([], profile)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Adds an account, or marks a known one as signed in again.
    pub fn add_profile(&self, email: &str) -> Result<Profile> {
        let id = AccountId::from_email(email);
        let db = self.lock();
        let count: i64 = db.query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0))?;
        db.execute(
            "INSERT INTO profiles (id, email, display_name, avatar_color, is_default, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET needs_sign_in = 0, email = excluded.email",
            params![id.as_str(), email, email.split('@').next().unwrap_or(email), count % 8, count == 0, now_ms()],
        )?;
        Ok(db.query_row(
            "SELECT id, email, display_name, avatar_color, is_default, needs_sign_in FROM profiles WHERE id = ?1",
            [id.as_str()],
            profile,
        )?)
    }

    pub fn rename_profile(&self, account: &AccountId, name: &str) -> Result<()> {
        self.lock().execute("UPDATE profiles SET display_name = ?2 WHERE id = ?1", params![account.as_str(), name.trim()])?;
        Ok(())
    }

    pub fn set_default_profile(&self, account: &AccountId) -> Result<()> {
        self.lock().execute("UPDATE profiles SET is_default = (id = ?1)", [account.as_str()])?;
        Ok(())
    }

    pub fn set_needs_sign_in(&self, account: &AccountId, needed: bool) -> Result<()> {
        self.lock().execute("UPDATE profiles SET needs_sign_in = ?2 WHERE id = ?1", params![account.as_str(), needed])?;
        Ok(())
    }

    /// Removes the account and everything stored for it on this computer.
    pub fn remove_profile(&self, account: &AccountId) -> Result<()> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        transaction.execute("DELETE FROM profiles WHERE id = ?1", [account.as_str()])?;
        transaction.execute(
            "UPDATE profiles SET is_default = 1 WHERE id = (SELECT id FROM profiles ORDER BY created_at LIMIT 1)
             AND NOT EXISTS (SELECT 1 FROM profiles WHERE is_default = 1)",
            [],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn account_settings(&self, account: &AccountId) -> Result<AccountSettings> {
        let text: Option<String> =
            self.lock().query_row("SELECT settings FROM profiles WHERE id = ?1", [account.as_str()], |r| r.get(0)).optional()?;
        Ok(serde_json::from_str(&text.ok_or(StorageError::Refused)?)?)
    }

    pub fn set_account_settings(&self, account: &AccountId, settings: &AccountSettings) -> Result<()> {
        let text = serde_json::to_string(settings)?;
        self.lock().execute("UPDATE profiles SET settings = ?2 WHERE id = ?1", params![account.as_str(), text])?;
        Ok(())
    }

    pub fn backup_rules(&self) -> Result<Vec<BackupRule>> {
        let db = self.lock();
        let mut statement = db.prepare("SELECT id, account_id, data FROM backup_rules ORDER BY id")?;
        let rows = statement.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        let mut rules = Vec::new();
        for row in rows {
            let (id, account, data) = row?;
            let rule: BackupRule = serde_json::from_str(&data)?;
            rules.push(BackupRule { id, account: AccountId::from_stored(account), ..rule });
        }
        Ok(rules)
    }

    /// Inserts when `rule.id` is zero. Returns the id.
    pub fn save_backup_rule(&self, rule: &BackupRule) -> Result<i64> {
        let data = serde_json::to_string(rule)?;
        let db = self.lock();
        if rule.id == 0 {
            db.execute("INSERT INTO backup_rules (account_id, data) VALUES (?1, ?2)", params![rule.account.as_str(), data])?;
            return Ok(db.last_insert_rowid());
        }
        db.execute("UPDATE backup_rules SET data = ?3 WHERE id = ?1 AND account_id = ?2", params![rule.id, rule.account.as_str(), data])?;
        Ok(rule.id)
    }

    pub fn delete_backup_rule(&self, id: i64) -> Result<()> {
        self.lock().execute("DELETE FROM backup_rules WHERE id = ?1", [id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_default_promotes_another() {
        let db = Db::in_memory().unwrap();
        let first = db.add_profile("a@example.com").unwrap();
        let second = db.add_profile("b@example.com").unwrap();
        assert!(first.is_default && !second.is_default);
        db.remove_profile(&first.id).unwrap();
        let left = db.profiles().unwrap();
        assert_eq!((left.len(), left[0].is_default), (1, true));
    }

    #[test]
    fn signing_in_again_keeps_the_profile() {
        let db = Db::in_memory().unwrap();
        let account = db.add_profile("a@example.com").unwrap().id;
        db.rename_profile(&account, "Family").unwrap();
        db.set_needs_sign_in(&account, true).unwrap();
        let again = db.add_profile("a@example.com").unwrap();
        assert_eq!((again.display_name.as_str(), again.needs_sign_in), ("Family", false));
        assert_eq!(db.profiles().unwrap().len(), 1);
    }
}
