//! Server-profile credentials: the OS keychain, and the explicit fallback.
//!
//! ADR-0014. The password for a server profile lives in the OS keychain
//! (Windows Credential Manager, macOS Keychain, Linux Secret Service) and the
//! config file holds only a `credential_ref` - the profile name. The two rules
//! this module exists to enforce:
//!
//! 1. **No silent fallback.** If the keychain cannot be used, the caller is
//!    handed a [`Fault`] telling the user how to fix it or how to opt into
//!    config storage deliberately. Never "just" write the password to the YAML.
//! 2. **Every failure is actionable.** A keychain error is an OS error number
//!    to an engineer and a dead end to a user, so [`map_keyring_error`] turns
//!    each variant into a fault with a remediation.
//!
//! Storage is behind [`CredentialStore`] so the rest of the app never names
//! `keyring`, and so the contract can be tested against an in-memory store
//! without writing to anyone's real credential manager.

use crate::fault::Fault;

/// The service name every entry is filed under.
///
/// One namespace means the app's entries are findable and removable as a group
/// in Credential Manager rather than scattered under unrelated names.
pub const KEYRING_SERVICE: &str = "com.rolap.assist.server";

/// Prefix distinguishing per-database keyring entries from server profile entries.
pub const DB_KEYRING_PREFIX: &str = "db:";

/// Build the OS keychain account identifier for a database connection.
pub fn db_keyring_account(db_name: &str) -> String {
    format!("{DB_KEYRING_PREFIX}{}", db_name.trim())
}

/// Where a server profile's password is kept.
pub trait CredentialStore {
    /// Store (or replace) the password for `profile`.
    fn set(&self, profile: &str, password: &str) -> Result<(), Fault>;
    /// Read the password for `profile`.
    fn get(&self, profile: &str) -> Result<String, Fault>;
    /// Forget `profile`. Deleting a profile must delete its credential too, or
    /// the keychain accumulates entries nothing references.
    fn delete(&self, profile: &str) -> Result<(), Fault>;
}

/// Passwords in the OS keychain, keyed by profile name.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainStore;

impl KeychainStore {
    pub fn new() -> Self {
        Self
    }

    fn entry(&self, profile: &str) -> Result<keyring::Entry, Fault> {
        keyring::Entry::new(KEYRING_SERVICE, profile)
            .map_err(|e| map_keyring_error(&e, "open", profile))
    }
}

impl CredentialStore for KeychainStore {
    fn set(&self, profile: &str, password: &str) -> Result<(), Fault> {
        self.entry(profile)?
            .set_password(password)
            .map_err(|e| map_keyring_error(&e, "store", profile))
    }

    fn get(&self, profile: &str) -> Result<String, Fault> {
        self.entry(profile)?
            .get_password()
            .map_err(|e| map_keyring_error(&e, "read", profile))
    }

    fn delete(&self, profile: &str) -> Result<(), Fault> {
        match self.entry(profile)?.delete_credential() {
            // Already gone is the state the caller wanted; treating it as an
            // error would make "delete profile" fail on a second attempt.
            Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring_error(&e, "delete", profile)),
            Ok(()) => Ok(()),
        }
    }
}

/// Turn a `keyring` error into a fault the user can act on.
///
/// The `op` argument is only logged: it says which call failed, which is the
/// difference between "the keychain is locked" and "the entry was deleted",
/// without either leaking into the message the user reads.
pub fn map_keyring_error(err: &keyring::Error, op: &str, profile: &str) -> Fault {
    let detail = format!("{op} failed for profile '{profile}': {err}");
    match err {
        // Not a failure of the keychain: the profile simply has no entry yet.
        // Surfacing this as "keychain unavailable" would send the user to
        // unlock a keyring that is perfectly fine.
        keyring::Error::NoEntry => Fault::credential_missing(profile).with_detail(detail),
        // Locked, headless, no D-Bus Secret Service, or the OS refused access.
        // This is the case the plan calls out: it must be explained, never
        // silently downgraded to config storage. The payload is the platform
        // error; it is already spelled out by `Display`, so the log's `detail`
        // line carries it and the user's sentence does not change.
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            Fault::keychain_unavailable(detail)
        }
        // Two entries where one was expected - a half-finished migration.
        keyring::Error::Ambiguous(_) => Fault::keychain_unavailable(detail),
        // Everything else: still a keychain problem, still with the same
        // remediation, but the raw text is kept for the log.
        other => Fault::keychain_unavailable(format!("{detail} ({other:?})")),
    }
}

/// Store a profile's password in the OS keychain.
///
/// A free function so no caller has to construct a store, and so the default
/// path is one call rather than a choice.
pub fn save_password(profile: &str, password: &str) -> Result<(), Fault> {
    KeychainStore::new().set(profile, password)
}

/// Forget a profile's keychain entry.
pub fn forget_password(profile: &str) -> Result<(), Fault> {
    KeychainStore::new().delete(profile)
}

/// Whether the OS keychain can actually be used *right now*.
///
/// Presence of the crate says nothing about the state of the store: a locked
/// keyring, a container with no D-Bus session and a disabled Credential Manager
/// all fail only when something is written. So this round-trips a probe entry
/// and deletes it — the alternative is the Settings page offering "save" and
/// then failing with a remediation the user could have been shown up front.
///
/// The probe name is fixed, so a crash mid-check leaves at most one entry, and
/// it is never a profile name a user can create (leading `__`).
pub fn check_available() -> Result<(), Fault> {
    const PROBE: &str = "__rolap_keychain_probe__";
    let store = KeychainStore::new();
    store.set(PROBE, "probe")?;
    let read_back = store.get(PROBE);
    let _ = store.delete(PROBE);
    read_back.map(|_| ())
}

/// Resolve the credentials for a profile from wherever they live now.
///
/// Three sources, in order, and the order matters:
///
/// 1. **The keychain**, when the profile has a `credential_ref`. Its failure is
///    propagated: a locked keychain is a user action, not a "no credential".
/// 2. **The config file**, when it actually holds a password. Two legitimate
///    cases reach this: the user's explicit opt-in, and a config written before
///    R5 whose password was migrated into the `default` profile. Neither may be
///    an error, or an upgrade would break every existing install.
/// 3. **Nothing**, which is a fault that says which of the two things to fill
///    in.
pub fn resolve(
    profile: &crate::config::ServerProfile,
) -> Result<crate::config::ServerCredentials, Fault> {
    resolve_with(&KeychainStore::new(), profile)
}

/// [`resolve`] against an explicit store, so the ordering can be tested without
/// reading (or writing) a real credential manager.
pub fn resolve_with(
    store: &dyn CredentialStore,
    profile: &crate::config::ServerProfile,
) -> Result<crate::config::ServerCredentials, Fault> {
    if profile.credential_ref.is_some() {
        match store.get(&profile.name) {
            Ok(password) => {
                return Ok(crate::config::ServerCredentials {
                    username: profile.credentials.username.clone(),
                    password,
                })
            }
            // A deleted entry is not a broken keychain, and the file may still
            // hold the password for a legacy profile.
            Err(fault) if fault.code == "keychain.missing_credential" => {}
            // Locked, headless, refused: the user has to do something, so it
            // stops here rather than silently answering "no credentials".
            Err(fault) => return Err(fault),
        }
    }

    if !profile.credentials.password.is_empty() {
        return Ok(profile.credentials.clone());
    }

    if profile.credentials.username.is_empty() {
        return Err(Fault::credential_not_configured());
    }
    Err(Fault::credential_missing(&profile.name))
}

/// Store a database password in the OS keychain under `db:<name>`.
pub fn save_database_password(db_name: &str, password: &str) -> Result<(), Fault> {
    let key = db_keyring_account(db_name);
    KeychainStore::new().set(&key, password)
}

/// Forget a database's OS keychain entry if present.
pub fn forget_database_password(db_name: &str) -> Result<(), Fault> {
    let key = db_keyring_account(db_name);
    KeychainStore::new().delete(&key)
}

/// Resolve a database connection's password from `env:VAR_NAME`, OS keychain, or YAML config.
pub fn resolve_database_password(db: &crate::config::DatabaseConfig) -> Result<String, Fault> {
    resolve_database_password_with(&KeychainStore::new(), db, |var| std::env::var(var).ok())
}

/// Testable implementation of [`resolve_database_password`].
pub fn resolve_database_password_with<F>(
    store: &dyn CredentialStore,
    db: &crate::config::DatabaseConfig,
    env_lookup: F,
) -> Result<String, Fault>
where
    F: Fn(&str) -> Option<String>,
{
    if crate::config::DatabaseConfig::is_env_password_ref(&db.password) {
        let Some(var_name) = db.env_password_var() else {
            return Err(Fault::env_secret_missing(&db.name, ""));
        };
        return env_lookup(var_name)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| Fault::env_secret_missing(&db.name, var_name));
    }

    if let Some(ref key) = db.credential_ref {
        let account = if key.trim().is_empty() {
            db_keyring_account(&db.name)
        } else {
            key.trim().to_string()
        };
        match store.get(&account) {
            Ok(password) => return Ok(password),
            Err(fault) if fault.code == "keychain.missing_credential" => {
                if !db.password.is_empty() {
                    return Ok(db.password.clone());
                }
                return Err(Fault::db_credential_missing(&db.name).with_detail(fault.detail));
            }
            Err(fault) => return Err(fault),
        }
    }

    Ok(db.password.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The contract every store must satisfy, exercised against memory so it
    /// runs without touching a real credential manager.
    #[derive(Default)]
    struct MemoryStore {
        entries: std::sync::Mutex<HashMap<String, String>>,
    }

    impl CredentialStore for MemoryStore {
        fn set(&self, profile: &str, password: &str) -> Result<(), Fault> {
            self.entries
                .lock()
                .unwrap()
                .insert(profile.to_string(), password.to_string());
            Ok(())
        }
        fn get(&self, profile: &str) -> Result<String, Fault> {
            self.entries
                .lock()
                .unwrap()
                .get(profile)
                .cloned()
                .ok_or_else(|| Fault::credential_missing(profile))
        }
        fn delete(&self, profile: &str) -> Result<(), Fault> {
            self.entries.lock().unwrap().remove(profile);
            Ok(())
        }
    }

    /// The behaviour the rest of the app relies on: round-trip, forget, and a
    /// missing profile naming *which* profile is missing.
    #[test]
    fn store_round_trips_and_forgets() {
        let store = MemoryStore::default();
        assert_eq!(store.get("prod"), Err(Fault::credential_missing("prod")));

        store.set("prod", "s3cret").unwrap();
        assert_eq!(store.get("prod").unwrap(), "s3cret");

        // Replacing is an update, not an error.
        store.set("prod", "new").unwrap();
        assert_eq!(store.get("prod").unwrap(), "new");

        store.delete("prod").unwrap();
        assert_eq!(store.get("prod"), Err(Fault::credential_missing("prod")));
    }

    /// Deleting an entry is the state a caller wants when it deletes a profile:
    /// a second delete must not fail, or "remove" cannot be retried.
    #[test]
    fn deleting_twice_is_not_an_error() {
        let store = MemoryStore::default();
        store.set("prod", "s3cret").unwrap();
        store.delete("prod").unwrap();
        store.delete("prod").unwrap();
        assert_eq!(store.get("prod"), Err(Fault::credential_missing("prod")));
    }

    /// The whole point of mapping: every keyring failure becomes a fault with
    /// a remediation, so no OS error reaches the user as bare text.
    #[test]
    fn every_keyring_error_becomes_an_actionable_fault() {
        // keyring 4 carries the platform error in a payload on most variants;
        // a boxed io::Error stands in for the real OS error. (The payload type
        // is keyring-core's own alias, so it is spelled out rather than named
        // through the re-export.)
        fn platform(detail: &str) -> Box<dyn std::error::Error + Send + Sync> {
            Box::new(std::io::Error::other(detail))
        }
        let cases = vec![
            (keyring::Error::NoEntry, "keychain.missing_credential"),
            (
                keyring::Error::NoStorageAccess(platform("store locked")),
                "keychain.unavailable",
            ),
            (
                keyring::Error::PlatformFailure(platform("os error 5")),
                "keychain.unavailable",
            ),
            (
                keyring::Error::Ambiguous(Vec::new()),
                "keychain.unavailable",
            ),
        ];
        for (err, expected_code) in cases {
            let fault = map_keyring_error(&err, "read", "prod");
            assert_eq!(fault.code, expected_code, "for {err:?}");
            assert!(!fault.remediation.is_empty(), "for {err:?}");
        }
    }

    /// `NoEntry` must NOT be reported as "the keychain is unavailable": the
    /// keychain is fine, the profile simply has no saved password. Sending the
    /// user to unlock a keyring that is already unlocked is how a message
    /// loses credibility.
    #[test]
    fn missing_entry_is_not_reported_as_a_keychain_failure() {
        let fault = map_keyring_error(&keyring::Error::NoEntry, "read", "prod");
        assert_eq!(fault.code, "keychain.missing_credential");
        assert!(
            !fault.message.to_lowercase().contains("keychain could not"),
            "{}",
            fault.message
        );
        assert!(
            fault.remediation.contains("Re-enter"),
            "{}",
            fault.remediation
        );
    }

    /// The operation that failed belongs in the log detail, not the message:
    /// "read failed" is for us, not for them.
    #[test]
    fn the_operation_is_logged_but_not_shown() {
        let platform = || -> Box<dyn std::error::Error + Send + Sync> {
            Box::new(std::io::Error::other("os error 5"))
        };
        let fault = map_keyring_error(
            &keyring::Error::PlatformFailure(platform()),
            "delete",
            "prod",
        );
        assert!(fault.detail.contains("delete failed"), "{}", fault.detail);
        assert!(fault.detail.contains("prod"), "{}", fault.detail);
        assert!(!fault.message.contains("delete"), "{}", fault.message);
    }

    /// The service name is a namespace: two apps filing under one name would
    /// overwrite each other's credentials.
    #[test]
    fn service_name_is_namespaced() {
        assert_eq!(KEYRING_SERVICE, "com.rolap.assist.server");
        assert!(KEYRING_SERVICE.starts_with("com."));
    }

    /// The resolution order is the contract the whole feature hangs on, so it is
    /// asserted against an in-memory store and `ServerProfile` values rather
    /// than through the real keychain (which would read and write the
    /// developer's credential manager).
    fn profile(
        name: &str,
        username: &str,
        password: &str,
        credential_ref: Option<&str>,
    ) -> crate::config::ServerProfile {
        crate::config::ServerProfile {
            name: name.to_string(),
            url: "http://localhost:8081".to_string(),
            credentials: crate::config::ServerCredentials {
                username: username.to_string(),
                password: password.to_string(),
            },
            credential_ref: credential_ref.map(str::to_string),
            store_password_in_config: !password.is_empty(),
            pinned_fingerprint: None,
        }
    }

    /// A profile whose password was migrated from a pre-R5 config must still
    /// authenticate. Breaking this breaks every existing install on upgrade.
    #[test]
    fn config_password_is_used_when_there_is_no_keychain_reference() {
        let p = profile("default", "studio", "s3cret", None);
        let creds = resolve_with(&MemoryStore::default(), &p).expect("legacy config password");
        assert_eq!(creds.username, "studio");
        assert_eq!(creds.password, "s3cret");
    }

    /// The keychain wins when it has an entry: that is the point of the
    /// reference, and the file's copy is only a migration artefact.
    #[test]
    fn the_keychain_wins_over_the_file() {
        let store = MemoryStore::default();
        store.set("prod", "from-keychain").unwrap();
        let p = profile("prod", "studio", "from-file", Some("prod"));
        let creds = resolve_with(&store, &p).unwrap();
        assert_eq!(creds.password, "from-keychain");
    }

    /// A `credential_ref` whose entry is gone falls back to what the file
    /// holds: that is the migration shape, and it must not fail.
    #[test]
    fn missing_keychain_entry_falls_back_to_the_config_password() {
        let store = MemoryStore::default();
        let p = profile("prod", "studio", "s3cret", Some("prod"));
        let creds = resolve_with(&store, &p).expect("file password must still work");
        assert_eq!(creds.password, "s3cret");
    }

    /// The empty profile is a configuration gap, and the message must name the
    /// profile so the user knows *which* server to fill in.
    #[test]
    fn a_profile_with_no_credentials_of_any_kind_is_a_fault() {
        let p = profile("prod", "", "", None);
        let fault = resolve_with(&MemoryStore::default(), &p).expect_err("no credentials at all");
        assert_eq!(fault.code, "credential.not_configured");
        assert!(
            fault.remediation.contains("Settings"),
            "{}",
            fault.remediation
        );
    }

    /// A username with no password is the half-filled case Basic Auth cannot
    /// use, and it must not be reported as "not configured": it is a saved
    /// password that went missing, which is a different fix.
    #[test]
    fn username_with_no_password_is_a_missing_credential() {
        let p = profile("prod", "studio", "", None);
        let fault = resolve_with(&MemoryStore::default(), &p).expect_err("password is gone");
        assert_eq!(fault.code, "keychain.missing_credential");
        assert!(fault.message.contains("prod"), "{}", fault.message);
        assert!(
            fault.remediation.contains("Re-enter"),
            "{}",
            fault.remediation
        );
    }

    fn db_cfg(name: &str, password: &str, credential_ref: Option<&str>) -> crate::config::DatabaseConfig {
        crate::config::DatabaseConfig {
            name: name.to_string(),
            db_type: "clickhouse".to_string(),
            host: "127.0.0.1".to_string(),
            port: 9000,
            user: "rolap".to_string(),
            password: password.to_string(),
            credential_ref: credential_ref.map(str::to_string),
            store_password_in_config: !password.is_empty()
                && !crate::config::DatabaseConfig::is_env_password_ref(password),
            database: "foodmart".to_string(),
            schema: None,
            options: Default::default(),
        }
    }

    #[test]
    fn db_password_resolves_from_keychain_and_env_ref() {
        let store = MemoryStore::default();
        store.set("db:analytics", "kc-secret").unwrap();

        let kc_db = db_cfg("analytics", "", Some("db:analytics"));
        assert_eq!(
            resolve_database_password_with(&store, &kc_db, |_| None).unwrap(),
            "kc-secret"
        );

        let missing_kc = db_cfg("missing", "", Some("db:missing"));
        let err = resolve_database_password_with(&store, &missing_kc, |_| None).unwrap_err();
        assert_eq!(err.code, "keychain.missing_db_credential");

        let env_db = db_cfg("envdb", "env:CH_PROD_PASS", None);
        assert_eq!(
            resolve_database_password_with(&store, &env_db, |k| {
                (k == "CH_PROD_PASS").then(|| "env-secret".to_string())
            })
            .unwrap(),
            "env-secret"
        );
        let env_err = resolve_database_password_with(&store, &env_db, |_| None).unwrap_err();
        assert_eq!(env_err.code, "credential.env_var_missing");

        let empty_db = db_cfg("local_dev", "", None);
        assert_eq!(
            resolve_database_password_with(&store, &empty_db, |_| None).unwrap(),
            ""
        );
    }
}
