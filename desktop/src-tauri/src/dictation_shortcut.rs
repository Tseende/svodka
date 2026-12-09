use crate::{audio, SETTINGS_WINDOW};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Mutex};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

const DEFAULT_SHORTCUT: &str = "CommandOrControl+Shift+Space";
const SETTINGS_FILE: &str = "dictation-shortcut.json";

#[derive(Clone, Deserialize, Serialize)]
pub struct Preferences {
    shortcut: String,
    enabled: bool,
}

struct ShortcutState {
    preferences: Preferences,
    registered: Option<Shortcut>,
}

impl ShortcutState {
    fn register(&mut self, app: &AppHandle, next: Option<Shortcut>) -> Result<(), String> {
        if self.registered == next {
            return Ok(());
        }
        let shortcuts = app.global_shortcut();
        if let Some(next) = next {
            shortcuts
                .register(next)
                .map_err(|error| error.to_string())?;
        }
        if let Some(previous) = self.registered {
            if let Err(error) = shortcuts.unregister(previous) {
                if let Some(next) = next {
                    let _ = shortcuts.unregister(next);
                }
                return Err(error.to_string());
            }
        }
        self.registered = next;
        Ok(())
    }

    fn register_for_focus(
        &mut self,
        app: &AppHandle,
        settings_focused: bool,
    ) -> Result<(), String> {
        let next = if self.preferences.enabled && !settings_focused {
            self.preferences.shortcut.parse().ok()
        } else {
            None
        };
        self.register(app, next)
    }
}

pub fn settings_focused(app: &AppHandle) -> bool {
    app.get_webview_window(SETTINGS_WINDOW)
        .is_some_and(|window| window.is_focused().unwrap_or(false))
}

fn read_preferences(dir: &Path) -> Preferences {
    if let Some(preferences) = std::fs::read(dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Preferences>(&bytes).ok())
        .filter(|preferences| preferences.shortcut.parse::<Shortcut>().is_ok())
    {
        return preferences;
    }
    let shortcut = std::fs::read_to_string(dir.join("shortcut.txt"))
        .ok()
        .filter(|value| value.parse::<Shortcut>().is_ok())
        .unwrap_or_else(|| DEFAULT_SHORTCUT.to_owned());
    Preferences {
        shortcut,
        enabled: false,
    }
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let preferences = read_preferences(&app.path().app_data_dir()?);
    let mut state = ShortcutState {
        preferences,
        registered: None,
    };
    if let Err(error) = state.register_for_focus(app, false) {
        log::warn!("Could not register dictation shortcut: {error}");
    }
    audio::set_dictation_enabled(&app.state(), state.preferences.enabled);
    app.manage(Mutex::new(state));
    Ok(())
}

pub fn settings_focus_changed(app: &AppHandle, focused: bool) {
    let state = app.state::<Mutex<ShortcutState>>();
    if let Ok(mut state) = state.try_lock() {
        if let Err(error) = state.register_for_focus(app, focused) {
            log::warn!("Could not update dictation shortcut registration: {error}");
        }
    };
}

#[tauri::command]
pub fn get_dictation_preferences(app: AppHandle) -> Result<Preferences, String> {
    let state = app.state::<Mutex<ShortcutState>>();
    let state = state.lock().map_err(|error| error.to_string())?;
    Ok(state.preferences.clone())
}

#[tauri::command]
pub async fn set_dictation_preferences(
    app: AppHandle,
    preferences: Preferences,
) -> Result<Preferences, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = send.send(save_preferences(&handle, preferences));
    })
    .map_err(|error| error.to_string())?;
    receive.await.map_err(|error| error.to_string())?
}

fn save_preferences(app: &AppHandle, mut preferences: Preferences) -> Result<Preferences, String> {
    let state = app.state::<Mutex<ShortcutState>>();
    let mut state = state.lock().map_err(|error| error.to_string())?;
    if preferences.shortcut.is_empty() || preferences.shortcut.len() > 80 {
        return Err("Введите сочетание клавиш.".into());
    }
    let shortcut = preferences
        .shortcut
        .parse::<Shortcut>()
        .map_err(|error| format!("Некорректное сочетание клавиш: {error}"))?;
    if state.preferences.shortcut.parse::<Shortcut>().ok() == Some(shortcut) {
        preferences.shortcut.clone_from(&state.preferences.shortcut);
    } else if shortcut.mods.is_empty() {
        return Err("Добавьте Ctrl, Alt, Shift или ⌘.".into());
    }

    let dir = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|error| error.to_string())?;
    serde_json::to_writer(&mut file, &preferences).map_err(|error| error.to_string())?;

    let focused = settings_focused(app);
    let previous = state.registered;
    let result = audio::configure_dictation(&app.state(), preferences.enabled, || {
        // Check the combination with the OS even when temporarily suspended for Settings.
        state.register(app, preferences.enabled.then_some(shortcut))?;
        if focused {
            state.register(app, None)?;
        }
        file.persist(dir.join(SETTINGS_FILE))
            .map_err(|error| error.to_string())?;
        Ok(())
    });
    if let Err(error) = result {
        if let Err(restore_error) = state.register(app, previous) {
            log::warn!("Could not restore dictation shortcut registration: {restore_error}");
        }
        return Err(error);
    }
    state.preferences = preferences.clone();
    Ok(preferences)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_and_legacy_settings_require_opt_in() {
        let dir = tempfile::tempdir().unwrap();
        let initial = read_preferences(dir.path());
        assert_eq!(initial.shortcut, DEFAULT_SHORTCUT);
        assert!(!initial.enabled);

        std::fs::write(dir.path().join("shortcut.txt"), "Ctrl+Alt+K").unwrap();
        let migrated = read_preferences(dir.path());
        assert_eq!(migrated.shortcut, "Ctrl+Alt+K");
        assert!(!migrated.enabled);

        let saved = Preferences {
            enabled: true,
            ..migrated
        };
        std::fs::write(
            dir.path().join(SETTINGS_FILE),
            serde_json::to_vec(&saved).unwrap(),
        )
        .unwrap();
        let restored = read_preferences(dir.path());
        assert_eq!(restored.shortcut, saved.shortcut);
        assert!(restored.enabled);
    }
}
