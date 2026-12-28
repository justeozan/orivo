//! macOS credential store backed by Apple's Data Protection Keychain when the
//! running bundle has a provisioning profile, with transparent migration from
//! — and automatic fallback to — the legacy login keychain.
//!
//! Why: macOS's legacy login keychain enforces per-item binary ACLs and shows
//! password prompts when an app's code signature changes or is ad-hoc signed.
//! Apple's Data Protection Keychain (`kSecUseDataProtectionKeychain`, the same
//! store iOS uses) grants silent access through the signed app's access group
//! with zero password prompts, but requires an embedded provisioning profile
//! (otherwise macOS returns `errSecMissingEntitlement`, `-34018`).
//!
//! At startup we probe the Data Protection Keychain without showing any UI:
//! - When available (Mac App Store builds, and Developer ID or Xcode builds
//!   carrying a provisioning profile), we install [`HybridStore`]: writes land
//!   exclusively in Data Protection, reads check Data Protection first (zero
//!   legacy touch once present) and transparently migrate any pre-existing
//!   legacy entry on first read.
//! - When unavailable (`-34018` on dev / ad-hoc builds or Developer ID builds
//!   without a provisioning profile), we fall back to the legacy keychain.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use keyring_core::api::{
    Credential, CredentialApi, CredentialPersistence, CredentialStore, CredentialStoreApi,
};
use keyring_core::{Entry, Error as KeyringError, Result as KeyringResult};

const PROBE_SERVICE: &str = "io.orivo.desktop.dpk-probe";
const PROBE_ACCOUNT: &str = "probe";
const PROBE_VALUE: &[u8] = b"orivo-dpk-probe";
const INIT_SENTINEL_SERVICE: &str = "io.orivo.desktop.keyring-init";
const INIT_SENTINEL_ACCOUNT: &str = "init";

/// Install the best credential store available on this macOS build.
///
/// Must run once during app setup before any store sync or sign-in reads or
/// writes credentials.
pub fn install() {
    let legacy = match apple_native_keyring_store::keychain::Store::new() {
        Ok(store) => store,
        Err(error) => {
            eprintln!("[macos] legacy keychain unavailable: {error}");
            return;
        }
    };

    let protected = match apple_native_keyring_store::protected::Store::new() {
        Ok(store) => store,
        Err(error) => {
            eprintln!("[macos] data-protection keychain unavailable ({error}); using legacy keychain");
            install_store(legacy);
            return;
        }
    };

    if probe_protected_available(protected.as_ref()) {
        install_store(HybridStore::new(protected, legacy));
        eprintln!("[macos] credential store: data-protection keychain (with legacy migration)");
    } else {
        install_store(legacy);
        eprintln!("[macos] credential store: legacy keychain");
    }
}

/// Install `store` as the global `keyring_core` default without letting
/// `keyring`'s v1 lazy bootstrap overwrite it on the first `keyring::Entry::new`.
///
/// `keyring::Entry::new` runs a one-shot `compare_exchange` that unconditionally
/// replaces the default store with the legacy macOS keychain the first time it
/// is called. Triggering that bootstrap first (creating an `Entry` touches no OS
/// keychain API) and installing our store immediately afterward ensures every
/// later `keyring::Entry::new` uses `store`.
fn install_store(store: Arc<CredentialStore>) {
    let _ = keyring::Entry::new(INIT_SENTINEL_SERVICE, INIT_SENTINEL_ACCOUNT);
    keyring_core::set_default_store(store);
}

/// Probe whether Data Protection Keychain is actually writable for the running
/// binary.
///
/// A read-only probe is not enough on macOS: `SecItemCopyMatching` with
/// `kSecUseDataProtectionKeychain` returns `errSecItemNotFound` (`-25300`)
/// even when the bundle has no provisioning profile or keychain access-group
/// entitlement, and `secd` only rejects with `errSecMissingEntitlement`
/// (`-34018`) on `SecItemAdd` / `SecItemDelete`. Writing, reading back, and
/// immediately deleting a probe item exercises the real entitlement check
/// without ever showing UI (Data Protection items use access groups, never
/// legacy ACL prompts).
fn probe_protected_available(store: &CredentialStore) -> bool {
    let Ok(entry) = store.build(PROBE_SERVICE, PROBE_ACCOUNT, None) else {
        return false;
    };
    if entry.set_secret(PROBE_VALUE).is_err() {
        return false;
    }
    let readable = entry.get_secret().ok().as_deref() == Some(PROBE_VALUE);
    let _ = entry.delete_credential();
    readable
}

/// Credential store that prefers `primary` (Data Protection Keychain) and reads
/// `legacy` (login keychain) only to migrate pre-existing entries once.
struct HybridStore {
    id: String,
    primary: Arc<CredentialStore>,
    legacy: Arc<CredentialStore>,
}

impl std::fmt::Debug for HybridStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HybridStore")
            .field("id", &self.id)
            .field("primary", &self.primary.vendor())
            .field("legacy", &self.legacy.vendor())
            .finish()
    }
}

impl HybridStore {
    fn new(primary: Arc<CredentialStore>, legacy: Arc<CredentialStore>) -> Arc<Self> {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs_f64())
            .unwrap_or_default();
        Arc::new(Self {
            id: format!("Orivo macOS Hybrid Keychain, Instantiated at {elapsed}"),
            primary,
            legacy,
        })
    }
}

impl CredentialStoreApi for HybridStore {
    fn vendor(&self) -> String {
        "Orivo macOS Data Protection + Legacy Migration Store".to_string()
    }

    fn id(&self) -> String {
        self.id.clone()
    }

    fn build(
        &self,
        service: &str,
        user: &str,
        modifiers: Option<&HashMap<&str, &str>>,
    ) -> KeyringResult<Entry> {
        let primary = self.primary.build(service, user, modifiers)?;
        let legacy = self.legacy.build(service, user, modifiers)?;
        Ok(Entry::new_with_credential(Arc::new(HybridCred {
            service: service.to_string(),
            user: user.to_string(),
            primary,
            legacy,
        })))
    }

    fn search(&self, spec: &HashMap<&str, &str>) -> KeyringResult<Vec<Entry>> {
        self.primary.search(spec)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn persistence(&self) -> CredentialPersistence {
        CredentialPersistence::UntilDelete
    }

    fn debug_fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

struct HybridCred {
    service: String,
    user: String,
    primary: Entry,
    legacy: Entry,
}

impl std::fmt::Debug for HybridCred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HybridCred")
            .field("service", &self.service)
            .field("user", &self.user)
            .finish()
    }
}

impl CredentialApi for HybridCred {
    fn set_secret(&self, secret: &[u8]) -> KeyringResult<()> {
        // Write to Data Protection first. Deleting an old legacy item on
        // success would call `find_generic_password` in the legacy store and
        // could trigger a Keychain password prompt on an entry we no longer
        // read once `primary` holds the credential.
        //
        // If Data Protection refuses the write anyway (for example a missing
        // entitlement or a transient `secd` failure), fall back to the legacy
        // keychain rather than breaking sign-in or token refreshes. Clear any
        // stale primary item best-effort first so a later read cannot shadow
        // the freshly written legacy credential.
        match self.primary.set_secret(secret) {
            Ok(()) => Ok(()),
            Err(primary_error) => {
                eprintln!(
                    "[macos] data-protection write failed ({primary_error}); falling back to legacy keychain"
                );
                let _ = self.primary.delete_credential();
                self.legacy.set_secret(secret)
            }
        }
    }

    fn get_secret(&self) -> KeyringResult<Vec<u8>> {
        match self.primary.get_secret() {
            Ok(secret) => Ok(secret),
            // Any primary failure — not just a missing item — must fall back to
            // the legacy keychain. A denied Data Protection ACL, a locked
            // keychain or a transient missing entitlement otherwise turns a
            // credential that is still readable into a false "keychain access"
            // error that tells the user to reconnect a working account.
            Err(primary_error) => match self.legacy.get_secret() {
                Ok(secret) => {
                    // Best-effort one-way migration into Data Protection so future
                    // runs never touch the legacy keychain again. Leave the legacy
                    // item alone here rather than deleting it, because a legacy
                    // delete reads the item again and would prompt a second time if
                    // the user clicked "Allow" instead of "Always Allow".
                    let _ = self.primary.set_secret(&secret);
                    Ok(secret)
                }
                // No legacy copy either: report the primary failure, which is
                // the actionable one (denied ACL, locked keychain, entitlement).
                Err(KeyringError::NoEntry) => Err(primary_error),
                Err(error) => Err(error),
            },
        }
    }

    fn delete_credential(&self) -> KeyringResult<()> {
        let primary_result = self.primary.delete_credential();
        let legacy_result = self.legacy.delete_credential();
        match (primary_result, legacy_result) {
            (Ok(()), _) | (_, Ok(())) => Ok(()),
            (Err(KeyringError::NoEntry), Err(KeyringError::NoEntry)) => Err(KeyringError::NoEntry),
            (Err(error), Err(KeyringError::NoEntry)) => Err(error),
            (Err(KeyringError::NoEntry), Err(error)) => Err(error),
            (Err(primary_error), Err(_)) => Err(primary_error),
        }
    }

    fn get_credential(&self) -> KeyringResult<Option<Arc<Credential>>> {
        match self.primary.get_credential() {
            Ok(_) => Ok(None),
            Err(primary_error) => match self.legacy.get_credential() {
                Ok(_) => Ok(None),
                Err(KeyringError::NoEntry) => Err(primary_error),
                Err(error) => Err(error),
            },
        }
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        Some((self.service.clone(), self.user.clone()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn debug_fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct MemoryStore {
        items: Mutex<HashMap<(String, String), Vec<u8>>>,
        reads: AtomicUsize,
        writes: AtomicUsize,
        deletes: AtomicUsize,
        fail_all: bool,
        fail_writes: bool,
    }

    impl MemoryStore {
        fn new() -> Arc<Self> {
            Arc::new(Self::default())
        }

        fn failing() -> Arc<Self> {
            Arc::new(Self {
                fail_all: true,
                ..Self::default()
            })
        }

        /// Mirrors macOS Data Protection Keychain on a binary without a
        /// provisioning profile: reads return `NoEntry`, while writes fail
        /// with `errSecMissingEntitlement` (`-34018`).
        fn failing_writes() -> Arc<Self> {
            Arc::new(Self {
                fail_writes: true,
                ..Self::default()
            })
        }

        fn with_item(self: Arc<Self>, service: &str, user: &str, secret: &[u8]) -> Arc<Self> {
            self.items
                .lock()
                .unwrap()
                .insert((service.to_string(), user.to_string()), secret.to_vec());
            self
        }

        fn read_count(&self) -> usize {
            self.reads.load(Ordering::SeqCst)
        }

        fn write_count(&self) -> usize {
            self.writes.load(Ordering::SeqCst)
        }

        fn delete_count(&self) -> usize {
            self.deletes.load(Ordering::SeqCst)
        }

        fn raw(&self, service: &str, user: &str) -> Option<Vec<u8>> {
            self.items
                .lock()
                .unwrap()
                .get(&(service.to_string(), user.to_string()))
                .cloned()
        }
    }

    struct MemoryCred {
        store: Arc<MemoryStore>,
        service: String,
        user: String,
    }

    impl CredentialApi for MemoryCred {
        fn set_secret(&self, secret: &[u8]) -> KeyringResult<()> {
            self.store.writes.fetch_add(1, Ordering::SeqCst);
            if self.store.fail_all || self.store.fail_writes {
                return Err(KeyringError::PlatformFailure("missing entitlement".into()));
            }
            self.store
                .items
                .lock()
                .unwrap()
                .insert((self.service.clone(), self.user.clone()), secret.to_vec());
            Ok(())
        }

        fn get_secret(&self) -> KeyringResult<Vec<u8>> {
            self.store.reads.fetch_add(1, Ordering::SeqCst);
            if self.store.fail_all {
                return Err(KeyringError::PlatformFailure("missing entitlement".into()));
            }
            self.store
                .items
                .lock()
                .unwrap()
                .get(&(self.service.clone(), self.user.clone()))
                .cloned()
                .ok_or(KeyringError::NoEntry)
        }

        fn delete_credential(&self) -> KeyringResult<()> {
            self.store.deletes.fetch_add(1, Ordering::SeqCst);
            if self.store.fail_all {
                return Err(KeyringError::PlatformFailure("missing entitlement".into()));
            }
            self.store
                .items
                .lock()
                .unwrap()
                .remove(&(self.service.clone(), self.user.clone()))
                .map(|_| ())
                .ok_or(KeyringError::NoEntry)
        }

        fn get_credential(&self) -> KeyringResult<Option<Arc<Credential>>> {
            self.get_secret().map(|_| None)
        }

        fn get_specifiers(&self) -> Option<(String, String)> {
            Some((self.service.clone(), self.user.clone()))
        }

        fn as_any(&self) -> &dyn Any {
            self
        }

        fn debug_fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("MemoryCred")
                .field("service", &self.service)
                .field("user", &self.user)
                .finish()
        }
    }

    impl CredentialStoreApi for MemoryStore {
        fn vendor(&self) -> String {
            "Test MemoryStore".to_string()
        }

        fn id(&self) -> String {
            "test-memory-store".to_string()
        }

        fn build(
            &self,
            _service: &str,
            _user: &str,
            _modifiers: Option<&HashMap<&str, &str>>,
        ) -> KeyringResult<Entry> {
            unreachable!("use ArcMemoryStore wrapper")
        }

        fn as_any(&self) -> &dyn Any {
            self
        }

        fn persistence(&self) -> CredentialPersistence {
            CredentialPersistence::UntilDelete
        }

        fn debug_fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("MemoryStore")
        }
    }

    struct ArcMemoryStore(Arc<MemoryStore>);

    impl CredentialStoreApi for ArcMemoryStore {
        fn vendor(&self) -> String {
            self.0.vendor()
        }

        fn id(&self) -> String {
            self.0.id()
        }

        fn build(
            &self,
            service: &str,
            user: &str,
            _modifiers: Option<&HashMap<&str, &str>>,
        ) -> KeyringResult<Entry> {
            Ok(Entry::new_with_credential(Arc::new(MemoryCred {
                store: Arc::clone(&self.0),
                service: service.to_string(),
                user: user.to_string(),
            })))
        }

        fn as_any(&self) -> &dyn Any {
            self
        }

        fn persistence(&self) -> CredentialPersistence {
            CredentialPersistence::UntilDelete
        }

        fn debug_fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("ArcMemoryStore")
        }
    }

    fn wrap(store: &Arc<MemoryStore>) -> Arc<CredentialStore> {
        Arc::new(ArcMemoryStore(Arc::clone(store)))
    }

    #[test]
    fn reads_from_primary_without_touching_legacy() {
        let primary = MemoryStore::new().with_item("svc", "epic", b"new-token");
        let legacy = MemoryStore::new().with_item("svc", "epic", b"old-token");
        let hybrid = HybridStore::new(wrap(&primary), wrap(&legacy));

        let entry = hybrid.build("svc", "epic", None).unwrap();
        assert_eq!(entry.get_secret().unwrap(), b"new-token");
        assert_eq!(primary.read_count(), 1);
        assert_eq!(legacy.read_count(), 0);
        assert_eq!(legacy.delete_count(), 0);
    }

    #[test]
    fn migrates_legacy_entry_on_first_read_and_never_touches_legacy_again() {
        let primary = MemoryStore::new();
        let legacy = MemoryStore::new().with_item("svc", "epic", b"legacy-token");
        let hybrid = HybridStore::new(wrap(&primary), wrap(&legacy));

        let entry = hybrid.build("svc", "epic", None).unwrap();
        assert_eq!(entry.get_secret().unwrap(), b"legacy-token");
        assert_eq!(primary.raw("svc", "epic").as_deref(), Some(&b"legacy-token"[..]));
        assert_eq!(legacy.read_count(), 1);
        // Must not delete legacy during migration (a legacy delete re-reads the item).
        assert_eq!(legacy.delete_count(), 0);

        // Second read must be served entirely by Data Protection without touching legacy.
        assert_eq!(entry.get_secret().unwrap(), b"legacy-token");
        assert_eq!(legacy.read_count(), 1);
        assert_eq!(primary.read_count(), 2);
    }

    #[test]
    fn primary_read_failure_still_serves_the_legacy_credential() {
        let primary = MemoryStore::failing();
        let legacy = MemoryStore::new().with_item("svc", "epic", b"legacy-token");
        let hybrid = HybridStore::new(wrap(&primary), wrap(&legacy));

        let entry = hybrid.build("svc", "epic", None).unwrap();
        // A denied ACL or a lost entitlement on the Data Protection Keychain
        // must not hide a credential the legacy keychain can still provide.
        assert_eq!(entry.get_secret().unwrap(), b"legacy-token");
        assert_eq!(legacy.read_count(), 1);
        assert_eq!(primary.write_count(), 1);
    }

    #[test]
    fn primary_read_failure_without_legacy_reports_the_primary_error() {
        let primary = MemoryStore::failing();
        let legacy = MemoryStore::new();
        let hybrid = HybridStore::new(wrap(&primary), wrap(&legacy));

        let entry = hybrid.build("svc", "epic", None).unwrap();
        assert!(matches!(
            entry.get_secret(),
            Err(KeyringError::PlatformFailure(_))
        ));
    }

    #[test]
    fn set_secret_writes_only_to_primary_and_never_touches_legacy() {
        let primary = MemoryStore::new();
        let legacy = MemoryStore::new().with_item("svc", "epic", b"old-token");
        let hybrid = HybridStore::new(wrap(&primary), wrap(&legacy));

        let entry = hybrid.build("svc", "epic", None).unwrap();
        entry.set_secret(b"fresh-token").unwrap();

        assert_eq!(primary.raw("svc", "epic").as_deref(), Some(&b"fresh-token"[..]));
        assert_eq!(primary.write_count(), 1);
        assert_eq!(legacy.read_count(), 0);
        assert_eq!(legacy.write_count(), 0);
        assert_eq!(legacy.delete_count(), 0);
    }

    #[test]
    fn primary_write_failure_falls_back_to_legacy_and_clears_stale_primary() {
        let primary = MemoryStore::failing_writes().with_item("svc", "epic", b"stale-primary");
        let legacy = MemoryStore::new();
        let hybrid = HybridStore::new(wrap(&primary), wrap(&legacy));

        let entry = hybrid.build("svc", "epic", None).unwrap();
        entry.set_secret(b"fresh-token").unwrap();

        assert!(primary.raw("svc", "epic").is_none());
        assert_eq!(
            legacy.raw("svc", "epic").as_deref(),
            Some(&b"fresh-token"[..])
        );
        assert_eq!(entry.get_secret().unwrap(), b"fresh-token");
    }

    #[test]
    fn delete_credential_removes_from_both_primary_and_legacy() {
        let primary = MemoryStore::new().with_item("svc", "epic", b"new-token");
        let legacy = MemoryStore::new().with_item("svc", "epic", b"old-token");
        let hybrid = HybridStore::new(wrap(&primary), wrap(&legacy));

        let entry = hybrid.build("svc", "epic", None).unwrap();
        entry.delete_credential().unwrap();
        assert!(primary.raw("svc", "epic").is_none());
        assert!(legacy.raw("svc", "epic").is_none());

        // Deleting again when absent in both reports NoEntry.
        assert!(matches!(entry.delete_credential(), Err(KeyringError::NoEntry)));
    }

    #[test]
    fn probe_requires_writable_store_and_cleans_up_probe_item() {
        let entitled_empty = MemoryStore::new();
        let unentitled_read_only = MemoryStore::failing_writes();
        let missing_entitlement = MemoryStore::failing();

        assert!(probe_protected_available(wrap(&entitled_empty).as_ref()));
        assert!(entitled_empty.raw(PROBE_SERVICE, PROBE_ACCOUNT).is_none());
        assert!(!probe_protected_available(wrap(&unentitled_read_only).as_ref()));
        assert!(!probe_protected_available(wrap(&missing_entitlement).as_ref()));
    }

    #[test]
    fn install_store_prevents_keyring_v1_from_clobbering_the_default_store() {
        let backing = MemoryStore::new();
        install_store(wrap(&backing));

        // Calling `keyring::Entry::new` must route through our installed store,
        // not overwrite it with `apple_native_keyring_store::keychain::Store`.
        let entry = keyring::Entry::new("orivo.test.service", "epic").unwrap();
        entry.set_password("secret-value").unwrap();
        assert_eq!(entry.get_password().unwrap(), "secret-value");
        assert_eq!(
            backing.raw("orivo.test.service", "epic").as_deref(),
            Some(&b"secret-value"[..])
        );

        // Restore the default macOS store after the test.
        if let Ok(legacy) = apple_native_keyring_store::keychain::Store::new() {
            keyring_core::set_default_store(legacy);
        }
    }

    #[test]
    fn real_protected_store_is_rejected_without_keychain_entitlements() {
        // The test binary has no provisioning profile or keychain access group
        // entitlement, just like Developer ID direct-download builds. macOS
        // returns `errSecItemNotFound` on a read-only probe, so the probe must
        // verify write access and report Data Protection unavailable here.
        let protected = apple_native_keyring_store::protected::Store::new().unwrap();
        assert!(!probe_protected_available(protected.as_ref()));
    }
}
