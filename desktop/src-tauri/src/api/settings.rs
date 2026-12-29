mod secrets;

use super::{ApiError, ApiResult};
use crate::providers::{
    ollama, resolve_route, valid_upstream, ProviderSettings, DEEPSEEK_MODELS, DEFAULT_MODEL, SUPPORTED_MODELS,
};
use axum::http::StatusCode;
use secrets::{NativeStore, SecretStore, NAMES};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(super) const WHISPER_MODELS: [&str; 2] =
    ["openai/whisper-large-v3-turbo", "openai/whisper-large-v3"];
const REASONING: &[&str] = &["auto", "off", "low", "high"];

pub(super) struct Settings {
    path: PathBuf,
    state: Mutex<SettingsState>,
    secrets: Box<dyn SecretStore>,
    secure: bool,
}

struct SettingsState {
    values: BTreeMap<String, String>,
    // Consent is valid only for this process and this in-memory account configuration.
    // Keychain and the settings file cannot be updated in one atomic transaction.
    route_revision: uuid::Uuid,
    #[cfg(test)]
    test_provider_endpoint: Option<String>,
}

#[derive(Clone)]
pub(super) struct Config {
    pub provider: ProviderSettings,
    pub analysis_model: String,
    pub chat_model: String,
    pub transcription_model: String,
    pub local_asr: String,
    pub tinyasr_language: String,
    github_token: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct CloudAudioRoute {
    pub provider: String,
    pub model: String,
    pub endpoint: String,
    pub revision: String,
}

impl Config {
    pub(super) fn cloud_audio_route(&self) -> Option<CloudAudioRoute> {
        (!self.provider.openrouter_api_key.trim().is_empty()).then(|| CloudAudioRoute {
            provider: "openrouter".into(),
            model: self.transcription_model.clone(),
            endpoint: "https://openrouter.ai/api/v1/audio/transcriptions".into(),
            revision: self.provider.route_revision.clone(),
        })
    }

    fn available_models(&self) -> Vec<&str> {
        match self.provider.text_provider.as_str() {
            "ollama" => vec![self.provider.ollama_model.as_str()],
            "deepseek" => DEEPSEEK_MODELS.to_vec(),
            _ => SUPPORTED_MODELS.to_vec(),
        }
    }

    pub fn model(&self, requested: Option<&str>) -> ApiResult<String> {
        let model = requested
            .filter(|value| !value.is_empty())
            .unwrap_or(&self.analysis_model);
        if self.provider.text_provider == "ollama" {
            resolve_route(&self.provider, model).map_err(ApiError::bad_request)?;
            return Ok(model.into());
        }
        if !SUPPORTED_MODELS.contains(&model) && !DEEPSEEK_MODELS.contains(&model) {
            return Err(ApiError::bad_request("Unsupported analysis model"));
        }
        Ok(model.into())
    }
}

impl Settings {
    pub(super) fn open(data: &Path) -> ApiResult<Self> {
        let store = Box::new(NativeStore::new(data));
        Self::open_with_store(
            data,
            store,
            cfg!(any(test, target_os = "macos", target_os = "windows")),
        )
    }

    fn open_with_store(
        data: &Path,
        secrets: Box<dyn SecretStore>,
        secure: bool,
    ) -> ApiResult<Self> {
        let path = data.join(".env");
        let mut values = BTreeMap::new();
        if path.exists() {
            for entry in dotenvy::from_path_iter(&path).map_err(ApiError::internal)? {
                match entry {
                    Ok((name, value)) => {
                        values.insert(name, value);
                    }
                    Err(_) => log::warn!(
                        "OpenSpeek backend: skipped an invalid entry in the settings file"
                    ),
                }
            }
        }
        if secure {
            // Retain the complete file if any credential cannot be read or migrated.
            let mut migrated = true;
            for name in NAMES {
                match secrets.get(name) {
                    Ok(Some(value)) => {
                        values.insert(name.into(), value);
                    }
                    Ok(None) => {
                        if let Some(value) = values.get(name).filter(|v| !v.is_empty()) {
                            if secrets.set(name, value).is_err() {
                                migrated = false;
                            }
                        }
                    }
                    Err(_) => migrated = false,
                }
            }
            if migrated && path.exists() {
                let cleanup = std::fs::read_to_string(&path)
                    .map_err(ApiError::internal)
                    .and_then(|source| {
                        let cleaned = strip_secrets(&source);
                        if cleaned == source {
                            return Ok(());
                        }
                        write_settings(&path, &cleaned)
                    });
                if cleanup.is_err() {
                    log::warn!("Could not remove migrated credentials from the settings file; will retry on startup");
                }
            } else if !migrated {
                log::warn!("Credential store unavailable; retaining existing settings for a later migration");
            }
        }
        for name in NAMES {
            if values.contains_key(&disabled_credential(name)) {
                values.entry(name.into()).or_default();
            } else if let Ok(value) = std::env::var(name) {
                values.entry(name.into()).or_insert(value);
            }
        }
        for key in [
            "ANALYSIS_MODEL",
            "CHAT_MODEL",
            "TRANSCRIPTION_MODEL",
            "ANALYSIS_REASONING",
        ] {
            if let Ok(value) = std::env::var(key) {
                // An inherited default must not override a route saved by the user.
                values.entry(key.into()).or_insert(value);
            }
        }
        Ok(Self {
            path,
            state: Mutex::new(SettingsState {
                values,
                route_revision: uuid::Uuid::new_v4(),
                #[cfg(test)]
                test_provider_endpoint: None,
            }),
            secrets,
            secure,
        })
    }

    fn config_from(state: &SettingsState) -> Config {
        let values = &state.values;
        let value = |key| values.get(key).cloned().unwrap_or_default();
        let choice = |name, allowed: &[&str], default: &str| {
            let item = value(name);
            let item = item.trim();
            if allowed.contains(&item) {
                item.to_owned()
            } else {
                default.to_owned()
            }
        };
        // Keep a saved model even if it is retired. Never silently pick DEFAULT_MODEL in its place.
        let text_provider = value("TEXT_PROVIDER");
        let saved_model = |name| {
            if text_provider == "ollama" {
                value("OLLAMA_MODEL")
            } else {
                values.get(name).cloned().unwrap_or_else(|| DEFAULT_MODEL.into())
            }
        };
        Config {
            provider: ProviderSettings {
                text_provider: text_provider.clone(),
                ollama_url: values.get("OLLAMA_URL").cloned().unwrap_or_else(|| ollama::DEFAULT_URL.into()),
                ollama_model: value("OLLAMA_MODEL"),
                openrouter_upstream: value("OPENROUTER_UPSTREAM"),
                cleanup_model: saved_model("ANALYSIS_MODEL"),
                route_revision: state.route_revision.to_string(),
                #[cfg(test)]
                test_provider_endpoint: state.test_provider_endpoint.clone(),
                openrouter_api_key: value("OPENROUTER_API_KEY"),
                deepseek_api_key: value("DEEPSEEK_API_KEY"),
                analysis_reasoning: choice("ANALYSIS_REASONING", REASONING, "high"),
            },
            analysis_model: saved_model("ANALYSIS_MODEL"),
            chat_model: saved_model("CHAT_MODEL"),
            transcription_model: choice("TRANSCRIPTION_MODEL", &WHISPER_MODELS, WHISPER_MODELS[0]),
            local_asr: choice("LOCAL_ASR", &["gigaam", "tinyasr"], "gigaam"),
            tinyasr_language: choice("TINYASR_LANGUAGE", &["ru", "en", "uk"], "ru"),
            github_token: value("GITHUB_TOKEN"),
        }
    }

    pub(super) fn config(&self) -> ApiResult<Config> {
        let state = self.state.lock().map_err(ApiError::internal)?;
        Ok(Self::config_from(&state))
    }

    #[cfg(test)]
    #[allow(dead_code)] // Integration tests can configure their own independent HTTP fake.
    pub(super) fn set_test_endpoint(&self, url: String) {
        let parsed = reqwest::Url::parse(&url).expect("valid fake provider URL");
        assert!(
            parsed.scheme() == "http" && parsed.host_str() == Some("127.0.0.1") && parsed.port().is_some(),
            "a fake provider URL must use a loopback listener"
        );
        self.state.lock().unwrap().test_provider_endpoint = Some(url);
    }

    pub(super) fn snapshot(&self) -> ApiResult<Value> {
        let config = self.config()?;
        let deepseek = &config.provider.deepseek_api_key;
        let openrouter = &config.provider.openrouter_api_key;
        Ok(json!({
            "status":"success", "settings": {
                "openrouter_configured": !openrouter.is_empty(), "openrouter_key_masked": mask(openrouter),
                "deepseek_configured": !deepseek.is_empty(), "deepseek_key_masked": mask(deepseek),
                "settings_file": self.path, "data_dir": self.path.parent(),
                "text_provider": config.provider.text_provider, "openrouter_upstream": config.provider.openrouter_upstream,
                "ollama_url": config.provider.ollama_url, "ollama_model": config.provider.ollama_model,
                "analysis_model": config.analysis_model, "chat_model": config.chat_model,
                "analysis_route": resolve_route(&config.provider, &config.analysis_model).ok(),
                "chat_route": resolve_route(&config.provider, &config.chat_model).ok(),
                "models_by_provider": {"deepseek": DEEPSEEK_MODELS, "openrouter": SUPPORTED_MODELS},
                "analysis_models": config.available_models(),
                "transcription_model": config.transcription_model, "transcription_models": WHISPER_MODELS,
                "local_asr": config.local_asr, "tinyasr_language": config.tinyasr_language,
                "cloud_audio_route": config.cloud_audio_route(),
                "analysis_reasoning": config.provider.analysis_reasoning, "reasoning_levels": REASONING,
                "app_version": env!("CARGO_PKG_VERSION"), "github_token_configured": !config.github_token.is_empty(),
                "github_token_masked": mask(&config.github_token),
            }
        }))
    }

    fn restore_secrets(&self, previous: &[(&str, Option<String>)]) {
        for (name, value) in previous.iter().rev() {
            if self
                .secrets
                .set(name, value.as_deref().unwrap_or(""))
                .is_err()
            {
                log::warn!("Could not roll back a credential update");
            }
        }
    }

    pub(super) fn update(&self, payload: &Value) -> ApiResult<Value> {
        let mut state = self.state.lock().map_err(ApiError::internal)?;
        let mut updates = BTreeMap::new();
        for (field, name) in [
            ("openrouter_api_key", "OPENROUTER_API_KEY"),
            ("deepseek_api_key", "DEEPSEEK_API_KEY"),
            ("github_token", "GITHUB_TOKEN"),
        ] {
            let Some(input) = payload.get(field).filter(|v| !v.is_null()) else {
                continue;
            };
            let raw = input
                .as_str()
                .ok_or_else(|| invalid(format!("Некорректное поле: {field}")))?;
            let key = raw.trim();
            if field == "deepseek_api_key" {
                if !raw
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                {
                    return Err(invalid("Проверьте формат ключа DeepSeek."));
                }
            } else if key.is_empty() {
                continue;
            } else if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(invalid("API key must not contain spaces"));
            }
            updates.insert(name, key.to_owned());
        }
        if payload.get("disconnect_openrouter").and_then(Value::as_bool) == Some(true) {
            updates.insert("OPENROUTER_API_KEY", String::new());
        }
        let current = Self::config_from(&state);
        for (field, name) in [("text_provider", "TEXT_PROVIDER"), ("openrouter_upstream", "OPENROUTER_UPSTREAM")] {
            if let Some(raw) = payload.get(field) {
                let v = raw.as_str().ok_or_else(|| invalid("Неверный формат маршрута"))?.trim();
                if (field == "text_provider" && !matches!(v, "" | "deepseek" | "openrouter" | "ollama"))
                    || (field == "openrouter_upstream" && !v.is_empty() && !valid_upstream(v)) {
                    return Err(invalid("Укажите один поддерживаемый маршрут."));
                }
                updates.insert(name, v.to_owned());
            }
        }
        let target = updates.get("TEXT_PROVIDER").unwrap_or(&current.provider.text_provider).clone();
        if let Some(raw) = payload.get("ollama_url") {
            let url = ollama::base_url(raw.as_str().unwrap_or_default()).map_err(invalid)?;
            updates.insert("OLLAMA_URL", url);
        }
        if let Some(raw) = payload.get("ollama_model") {
            let model = raw.as_str().unwrap_or_default();
            if !ollama::valid_model(model) {
                return Err(invalid("Выберите локальную модель Ollama."));
            }
            updates.insert("OLLAMA_MODEL", model.into());
        }
        if target == "ollama" {
            let model = updates.get("OLLAMA_MODEL").unwrap_or(&current.provider.ollama_model);
            if !ollama::valid_model(model) || ["analysis_model", "chat_model"].iter()
                .any(|key| payload.get(*key).is_some_and(|v| v.as_str() != Some(model))) {
                return Err(invalid("Выберите одну локальную модель для отчётов и чата."));
            }
            ollama::base_url(updates.get("OLLAMA_URL").unwrap_or(&current.provider.ollama_url))
                .map_err(invalid)?;
        }
        let text_models = if target == "deepseek" { DEEPSEEK_MODELS } else { SUPPORTED_MODELS };
        for (field, name, allowed) in [
            ("analysis_model", "ANALYSIS_MODEL", text_models),
            ("chat_model", "CHAT_MODEL", text_models),
            (
                "transcription_model",
                "TRANSCRIPTION_MODEL",
                &WHISPER_MODELS,
            ),
            ("analysis_reasoning", "ANALYSIS_REASONING", REASONING),
            ("local_asr", "LOCAL_ASR", &["gigaam", "tinyasr"]),
            ("tinyasr_language", "TINYASR_LANGUAGE", &["ru", "en", "uk"]),
        ] {
            if target == "ollama" && matches!(field, "analysis_model" | "chat_model") {
                continue;
            }
            let Some(choice) = payload
                .get(field)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if !allowed.contains(&choice) {
                return Err(invalid(format!("{field}: unsupported value {choice:?}")));
            }
            updates.insert(name, choice.into());
        }
        if updates.contains_key("TEXT_PROVIDER") && !target.is_empty() && target != "ollama" {
            if target == "openrouter" && !valid_upstream(updates.get("OPENROUTER_UPSTREAM").unwrap_or(&current.provider.openrouter_upstream)) {
                return Err(invalid("Укажите одного исполнителя OpenRouter."));
            }
            if [updates.get("ANALYSIS_MODEL").unwrap_or(&current.analysis_model),
                updates.get("CHAT_MODEL").unwrap_or(&current.chat_model)].iter().any(|m| !text_models.contains(&m.as_str())) {
                return Err(invalid("Укажите модели отчёта и чата для выбранного подключения."));
            }
        }
        if updates.is_empty() {
            return Err(invalid("Nothing to save"));
        }
        // A newly configured account is a different destination, even if its model/URL match.
        // Share the revision across text and audio so a saved Whisper consent cannot survive
        // change of the OpenRouter account even if text is sent directly to DeepSeek.
        let route_changed = [
            "TEXT_PROVIDER", "ANALYSIS_MODEL", "CHAT_MODEL", "TRANSCRIPTION_MODEL",
            "OLLAMA_URL", "OLLAMA_MODEL", "OPENROUTER_UPSTREAM", "DEEPSEEK_API_KEY", "OPENROUTER_API_KEY",
        ].iter().any(|k| updates.get(k).is_some_and(|v| state.values.get(*k) != Some(v)));
        let mut next = state.values.clone();
        let mut source = if self.path.exists() {
            std::fs::read_to_string(&self.path).map_err(ApiError::internal)?
        } else {
            String::new()
        };
        // Store credentials before replacing the settings file. On error, the old file
        // and in-memory configuration remain intact.
        let mut previous = Vec::new();
        if self.secure {
            for (name, value) in &updates {
                if NAMES.contains(name) {
                    let old = match self.secrets.get(name) {
                        Ok(old) => old,
                        Err(error) => {
                            self.restore_secrets(&previous);
                            return Err(ApiError::internal(error));
                        }
                    };
                    if let Err(error) = self.secrets.set(name, value) {
                        self.restore_secrets(&previous);
                        return Err(ApiError::internal(error));
                    }
                    previous.push((*name, old));
                }
            }
            let migrated_names: Vec<&str> = updates
                .keys()
                .copied()
                .filter(|name| NAMES.contains(name))
                .collect();
            source = strip_names(&source, &migrated_names);
        }
        for (name, value) in updates {
            if self.secure && NAMES.contains(&name) {
                let disabled = disabled_credential(name);
                source = strip_names(&source, &[&disabled]);
                if value.is_empty() {
                    if !source.is_empty() && !source.ends_with('\n') {
                        source.push('\n');
                    }
                    source.push_str(&format!("{disabled}=1\n"));
                }
                next.insert(name.into(), value);
                continue;
            }
            let prefix = format!("{name}=");
            let export = format!("export {prefix}");
            let serialized = format!("{name}='{}'", value.replace('\'', "\\'"));
            let mut lines: Vec<_> = source
                .lines()
                .filter(|line| {
                    let line = line.trim_start();
                    !line.starts_with(&prefix) && !line.starts_with(&export)
                })
                .collect();
            lines.push(&serialized);
            source = lines.join("\n") + "\n";
            next.insert(name.into(), value);
        }
        if let Err(error) = write_settings(&self.path, &source) {
            self.restore_secrets(&previous);
            return Err(error);
        }
        state.values = next;
        if route_changed {
            state.route_revision = uuid::Uuid::new_v4();
        }
        drop(state);
        self.snapshot()
    }
}

fn disabled_credential(name: &str) -> String {
    format!("OPENSPEEK_DISABLED_{name}")
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError(StatusCode::UNPROCESSABLE_ENTITY, message.into())
}

fn mask(key: &str) -> String {
    let chars: Vec<_> = key.chars().collect();
    if chars.len() < 20 {
        return "•".repeat(chars.len());
    }
    let start: String = chars[..6].iter().collect();
    let end: String = chars[chars.len() - 4..].iter().collect();
    format!("{start}…{end}")
}

fn strip_secrets(source: &str) -> String {
    strip_names(source, &NAMES)
}

fn strip_names(source: &str, names: &[&str]) -> String {
    source
        .split_inclusive('\n')
        .filter(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
            let name = line.split_once('=').map(|(name, _)| name.trim());
            !name.is_some_and(|name| names.contains(&name))
        })
        .collect()
}

fn write_settings(path: &Path, source: &str) -> ApiResult<()> {
    let dir = path.parent().expect("settings path has a parent");
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(ApiError::internal)?;
    temp.write_all(source.as_bytes())
        .map_err(ApiError::internal)?;
    temp.as_file().sync_all().map_err(ApiError::internal)?;
    temp.persist(path).map_err(ApiError::internal)?;
    Ok(())
}

#[cfg(test)]
mod secret_tests {
    use super::*;
    use std::sync::Arc;
    #[derive(Default)]
    struct Mock {
        values: Mutex<BTreeMap<String, String>>,
        fail: bool,
    }
    impl SecretStore for Arc<Mock> {
        fn get(&self, name: &str) -> Result<Option<String>, String> {
            Ok(self.values.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, value: &str) -> Result<(), String> {
            if self.fail {
                return Err("mock failure".into());
            }
            let mut values = self.values.lock().unwrap();
            if value.is_empty() {
                values.remove(name);
            } else {
                values.insert(name.into(), value.into());
            }
            Ok(())
        }
    }
    #[test]
    fn migrates_credentials_and_preserves_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".env"),
            "# keep\nOPENROUTER_API_KEY='old'\nANALYSIS_REASONING='low'\n",
        )
        .unwrap();
        let store = Arc::new(Mock::default());
        let settings =
            Settings::open_with_store(dir.path(), Box::new(store.clone()), true).unwrap();
        assert_eq!(
            store.get("OPENROUTER_API_KEY").unwrap().as_deref(),
            Some("old")
        );
        let file = std::fs::read_to_string(dir.path().join(".env")).unwrap();
        assert_eq!(file, "# keep\nANALYSIS_REASONING='low'\n");
        settings
            .update(&json!({"openrouter_api_key":"new"}))
            .unwrap();
        assert_eq!(
            store.get("OPENROUTER_API_KEY").unwrap().as_deref(),
            Some("new")
        );
        let removed = settings.update(&json!({"disconnect_openrouter": true})).unwrap();
        assert_eq!(removed["settings"]["openrouter_configured"], false);
        assert!(store.get("OPENROUTER_API_KEY").unwrap().is_none());
        assert!(!std::fs::read_to_string(dir.path().join(".env"))
            .unwrap()
            .contains("new"));
    }
    #[test]
    fn disabled_key_remains_disabled_after_restart_until_saved_again() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Mock::default());
        let open = || Settings::open_with_store(dir.path(), Box::new(store.clone()), true).unwrap();

        open().update(&json!({"deepseek_api_key":""})).unwrap();
        assert!(open()
            .config()
            .unwrap()
            .provider
            .deepseek_api_key
            .is_empty());
        assert!(std::fs::read_to_string(dir.path().join(".env"))
            .unwrap()
            .contains("OPENSPEEK_DISABLED_DEEPSEEK_API_KEY=1"));

        open().update(&json!({"deepseek_api_key":"saved"})).unwrap();
        assert_eq!(open().config().unwrap().provider.deepseek_api_key, "saved");
        assert!(!std::fs::read_to_string(dir.path().join(".env"))
            .unwrap()
            .contains("OPENSPEEK_DISABLED_DEEPSEEK_API_KEY"));
    }

    #[test]
    fn legacy_keys_never_choose_a_route_and_rekey_cannot_silently_change_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Mock::default());
        let open = || Settings::open_with_store(dir.path(), Box::new(store.clone()), true).unwrap();
        std::fs::write(dir.path().join(".env"), "OPENROUTER_API_KEY=mock-router\nDEEPSEEK_API_KEY=mock-direct\nANALYSIS_MODEL=qwen/qwen3.7-plus\nEXTRA=unchanged\n").unwrap();
        let settings = open();
        let snapshot = settings.snapshot().unwrap();
        assert_eq!(snapshot["settings"]["analysis_model"], "qwen/qwen3.7-plus");
        assert!(snapshot["settings"]["analysis_route"].is_null());
        for body in [json!({"text_provider":"deepseek"}),json!({"text_provider":"openrouter"}),
            json!({"text_provider":"openrouter", "openrouter_upstream":"upstream,second"})] {
            assert!(settings.update(&body).is_err());
        }
        let selected = settings.update(&json!({"text_provider":"openrouter","openrouter_upstream":"together/turbo"})).unwrap();
        let route = selected["settings"]["analysis_route"].clone();
        assert_eq!(route["model"],"qwen/qwen3.7-plus");
        assert_eq!(route["upstream"],"together/turbo");
        assert!(!route["revision"].as_str().unwrap().is_empty());
        assert_eq!(settings.snapshot().unwrap()["settings"]["analysis_route"],route);
        let unrelated = settings.update(&json!({"deepseek_api_key":"another-direct"})).unwrap();
        assert_eq!(unrelated["settings"]["analysis_route"]["provider"],route["provider"]);
        assert_eq!(unrelated["settings"]["analysis_route"]["model"],route["model"]);
        assert_ne!(unrelated["settings"]["analysis_route"]["revision"],route["revision"]);
        let rekey = settings.update(&json!({"openrouter_api_key":"another-router"})).unwrap();
        assert_ne!(rekey["settings"]["analysis_route"]["revision"],route["revision"]);
        let removed = settings.update(&json!({"disconnect_openrouter":true})).unwrap();
        assert_eq!(removed["settings"]["text_provider"],"openrouter");
        assert_eq!(removed["settings"]["deepseek_configured"],true);
        assert!(removed["settings"]["analysis_route"].is_null());
        let direct = settings.update(&json!({"text_provider":"deepseek","analysis_model":"deepseek-flash","chat_model":"deepseek-v4-pro"})).unwrap();
        assert_eq!(direct["settings"]["analysis_route"]["model"],"deepseek-flash");
        assert!(direct["settings"]["analysis_route"]["upstream"].is_null());
        let file = std::fs::read_to_string(dir.path().join(".env")).unwrap();
        assert!(file.contains("EXTRA=unchanged") && !file.contains("another-direct"));
    }

    #[test]
    fn reopening_settings_invalidates_consent_even_if_only_the_keychain_changed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Mock::default());
        let open = || Settings::open_with_store(dir.path(), Box::new(store.clone()), true).unwrap();
        let path = dir.path().join(".env");
        let file = "TEXT_PROVIDER=openrouter\nOPENROUTER_UPSTREAM=together/turbo\nANALYSIS_MODEL=qwen/qwen3.7-plus\nCHAT_MODEL=qwen/qwen3.7-plus\nTEXT_ROUTE_REVISION=old-disk-nonce\n";
        std::fs::write(&path, file).unwrap();
        store.set("OPENROUTER_API_KEY", "old-account").unwrap();
        let first = open();
        let route = |s: &Settings| s.snapshot().unwrap()["settings"]["analysis_route"].clone();
        let old_route = route(&first);
        assert_eq!(route(&first), old_route);
        assert_ne!(old_route["revision"], "old-disk-nonce");

        // Simulate interruption after the Keychain write and before the disk settings update.
        store.set("OPENROUTER_API_KEY", "new-account").unwrap();
        let second = open();
        assert_eq!(second.config().unwrap().provider.openrouter_api_key, "new-account");
        let new_route = route(&second);
        assert_eq!(route(&second), new_route);
        for key in ["provider", "model", "endpoint", "upstream"] {
            assert_eq!(old_route[key], new_route[key]);
        }
        assert_ne!(old_route["revision"], new_route["revision"]);
        // This is the same equality check used to bind a confirmation to the active route.
        assert_ne!(
            serde_json::from_value::<crate::providers::TextRoute>(old_route).unwrap(),
            serde_json::from_value::<crate::providers::TextRoute>(new_route).unwrap()
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), file);
    }

    #[test]
    fn cloud_audio_consent_binds_model_and_key_even_with_deepseek_selected_for_text() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Mock::default());
        let settings = Settings::open_with_store(dir.path(), Box::new(store), true).unwrap();
        let base = settings.update(&json!({
            "text_provider":"deepseek", "analysis_model":"deepseek-flash", "chat_model":"deepseek-v4-pro",
            "deepseek_api_key":"direct-account", "openrouter_api_key":"first-audio-account",
            "transcription_model":WHISPER_MODELS[0],
        })).unwrap();
        let audio = |snapshot: &Value| serde_json::from_value::<CloudAudioRoute>(snapshot["settings"]["cloud_audio_route"].clone()).unwrap();
        let original = audio(&base);
        assert_eq!(settings.config().unwrap().cloud_audio_route(), Some(original.clone()));
        let same = settings.update(&json!({"transcription_model": WHISPER_MODELS[0]})).unwrap();
        assert_eq!(audio(&same), original);
        let model_changed = settings.update(&json!({"transcription_model": WHISPER_MODELS[1]})).unwrap();
        let model_changed = audio(&model_changed);
        assert_eq!(model_changed.model, WHISPER_MODELS[1]);
        assert_ne!(model_changed.revision, original.revision);
        let key_changed = settings.update(&json!({"openrouter_api_key":"second-audio-account"})).unwrap();
        let key_changed = audio(&key_changed);
        assert_eq!(key_changed.model, model_changed.model);
        assert_ne!(key_changed.revision, model_changed.revision);
        let removed = settings.update(&json!({"disconnect_openrouter": true})).unwrap();
        assert!(removed["settings"]["cloud_audio_route"].is_null());
        assert_eq!(removed["settings"]["text_provider"], "deepseek");
    }

    #[test]
    fn failed_migration_does_not_remove_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let original = "OPENROUTER_API_KEY='old'\nANALYSIS_REASONING='low'\n";
        std::fs::write(dir.path().join(".env"), original).unwrap();
        let store = Arc::new(Mock {
            fail: true,
            ..Default::default()
        });
        let settings = Settings::open_with_store(dir.path(), Box::new(store), true).unwrap();
        assert_eq!(
            settings.config().unwrap().provider.openrouter_api_key,
            "old"
        );
        assert!(settings
            .update(&json!({"openrouter_api_key":"new"}))
            .is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".env")).unwrap(),
            original
        );
    }
}
