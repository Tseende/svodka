//! Native credential storage. Plaintext settings are migrated only after successful writes.
#[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) const NAMES: [&str; 3] = ["OPENROUTER_API_KEY", "DEEPSEEK_API_KEY", "GITHUB_TOKEN"];

pub(super) trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
}

#[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
pub(super) struct NativeStore {
    service: String,
}
#[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
impl NativeStore {
    pub fn new(path: &Path) -> Self {
        let digest = Sha256::digest(path.to_string_lossy().as_bytes());
        Self {
            service: format!("OpenSpeek.{digest:x}"),
        }
    }
    fn entry(&self, name: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.service, name).map_err(|e| e.to_string())
    }
}
#[cfg(all(not(test), any(target_os = "macos", target_os = "windows")))]
impl SecretStore for NativeStore {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        match self.entry(name)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        let entry = self.entry(name)?;
        if value.is_empty() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        } else {
            entry.set_password(value).map_err(|e| e.to_string())
        }
    }
}

// Linux retains the existing settings behavior until a native secret backend is supported.
#[cfg(all(not(test), not(any(target_os = "macos", target_os = "windows"))))]
pub(super) struct NativeStore;
#[cfg(all(not(test), not(any(target_os = "macos", target_os = "windows"))))]
impl NativeStore {
    pub fn new(_: &Path) -> Self {
        Self
    }
}
#[cfg(all(not(test), not(any(target_os = "macos", target_os = "windows"))))]
impl SecretStore for NativeStore {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("Native credential storage is unavailable on this platform".into())
    }
}

#[cfg(test)]
pub(super) struct NativeStore {
    service: String,
}
#[cfg(test)]
fn memory() -> &'static std::sync::Mutex<std::collections::BTreeMap<(String, String), String>> {
    static VALUES: std::sync::OnceLock<
        std::sync::Mutex<std::collections::BTreeMap<(String, String), String>>,
    > = std::sync::OnceLock::new();
    VALUES.get_or_init(Default::default)
}
#[cfg(test)]
impl NativeStore {
    pub fn new(path: &Path) -> Self {
        Self {
            service: path.to_string_lossy().into_owned(),
        }
    }
}
#[cfg(test)]
impl SecretStore for NativeStore {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        Ok(memory()
            .lock()
            .unwrap()
            .get(&(self.service.clone(), name.into()))
            .cloned())
    }
    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        let mut values = memory().lock().unwrap();
        let key = (self.service.clone(), name.into());
        if value.is_empty() {
            values.remove(&key);
        } else {
            values.insert(key, value.into());
        }
        Ok(())
    }
}
