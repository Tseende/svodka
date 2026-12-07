#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod asr;
mod audio;
mod diarization;
mod export;
mod glossary;
#[cfg(target_os = "macos")]
mod macos_paste;
mod process;
mod windows_gpu;
#[cfg(windows)]
mod windows_paste;
#[cfg(target_os = "macos")]
use macos_paste as platform_paste;
#[cfg(windows)]
use windows_paste as platform_paste;
mod providers;
mod stats;
mod store;
mod updater;

use serde::Serialize;
use std::{net::TcpListener, path::PathBuf, sync::Mutex, time::Duration};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use uuid::Uuid;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BackendInfo {
    base_url: String,
    token: String,
}
struct Backend {
    running: Mutex<Option<(BackendInfo, tauri::async_runtime::JoinHandle<()>)>>,
    data_dir: PathBuf,
    ffmpeg: PathBuf,
    ort_path: Option<PathBuf>,
    nemo_speech: PathBuf,
    audio: audio::AudioState,
}

impl Backend {
    fn start(&self) -> Result<BackendInfo, String> {
        let mut running = self.running.lock().map_err(|e| e.to_string())?;
        if let Some((info, task)) = running.as_ref() {
            if !task.inner().is_finished() {
                return Ok(info.clone());
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let info = BackendInfo {
            base_url: format!(
                "http://{}",
                listener.local_addr().map_err(|e| e.to_string())?
            ),
            token: Uuid::new_v4().to_string(),
        };
        let router = api::router(
            &self.data_dir,
            self.ffmpeg.clone(),
            self.ort_path.clone(),
            self.nemo_speech.clone(),
            &info.token,
            self.audio.clone(),
        )?;
        let task = tauri::async_runtime::spawn(async move {
            let result = async {
                let listener = tokio::net::TcpListener::from_std(listener)?;
                axum::serve(listener, router).await
            }
            .await;
            if result.is_err() {
                log::error!("Backend server stopped unexpectedly");
            }
        });
        *running = Some((info.clone(), task));
        Ok(info)
    }

    fn stop(&self) {
        if let Ok(mut running) = self.running.lock() {
            if let Some((_, task)) = running.take() {
                task.abort();
            }
        }
    }
}

fn ffmpeg_path(resource_dir: &std::path::Path) -> PathBuf {
    let binary = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let bundled = resource_dir.join("bin").join(binary);
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("runtime/bin")
        .join(binary);
    if let Some(path) = std::env::var_os("RMBOT_FFMPEG_PATH") {
        path.into()
    } else if bundled.is_file() {
        bundled
    } else if cfg!(debug_assertions) && dev.is_file() {
        dev
    } else {
        binary.into()
    }
}

fn ort_path(resource_dir: &std::path::Path) -> Option<PathBuf> {
    let binary = if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.1.23.2.dylib"
    } else {
        "libonnxruntime.so.1"
    };
    let bundled = resource_dir.join("bin").join(binary);
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("runtime/bin")
        .join(binary);
    std::env::var_os("ORT_DYLIB_PATH")
        .map(PathBuf::from)
        .or_else(|| bundled.is_file().then_some(bundled))
        .or_else(|| (cfg!(debug_assertions) && dev.is_file()).then_some(dev))
}

fn nemo_speech_path(resource_dir: &std::path::Path) -> PathBuf {
    let binary = if cfg!(windows) {
        "nemo-speech.exe"
    } else {
        "nemo-speech"
    };
    let bundled = resource_dir.join("nemo-speech/bin").join(binary);
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("runtime/nemo-speech/bin")
        .join(binary);
    std::env::var_os("OPENSPEEK_NEMO_SPEECH_PATH")
        .or_else(|| std::env::var_os("RMBOT_NEMO_SPEECH_PATH"))
        .map(PathBuf::from)
        .or_else(|| bundled.is_file().then_some(bundled))
        .or_else(|| (cfg!(debug_assertions) && dev.is_file()).then_some(dev))
        .unwrap_or_else(|| binary.into())
}

#[tauri::command]
async fn get_backend_info(app: tauri::AppHandle) -> Result<BackendInfo, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Backend>().start())
        .await
        .map_err(|e| e.to_string())?
}

const SETTINGS_WINDOW: &str = "settings";

#[derive(Default)]
struct SettingsWindowOpening(tokio::sync::Mutex<()>);

#[derive(Default)]
struct SettingsExitGuard {
    dirty: std::sync::atomic::AtomicBool,
    prompt_open: std::sync::atomic::AtomicBool,
    confirmed: std::sync::atomic::AtomicBool,
}

#[tauri::command]
fn set_settings_dirty(window: tauri::WebviewWindow, dirty: bool) {
    if window.label() == SETTINGS_WINDOW {
        window
            .state::<SettingsExitGuard>()
            .dirty
            .store(dirty, std::sync::atomic::Ordering::Release);
    }
}

fn settings_block_exit(app: &tauri::AppHandle, code: Option<i32>) -> bool {
    use std::sync::atomic::Ordering;
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

    let guard = app.state::<SettingsExitGuard>();
    if guard.confirmed.swap(false, Ordering::AcqRel) || !guard.dirty.load(Ordering::Acquire) {
        return false;
    }
    if !guard.prompt_open.swap(true, Ordering::AcqRel) {
        let handle = app.clone();
        let mut prompt = app.dialog()
            .message("Закрыть приложение без сохранения изменений в настройках?")
            .title("Несохранённые настройки")
            .buttons(MessageDialogButtons::OkCancelCustom("Выйти".into(), "Остаться".into()));
        if let Some(window) = app.get_webview_window(SETTINGS_WINDOW) {
            prompt = prompt.parent(&window);
        }
        prompt.show(move |confirmed| {
            let guard = handle.state::<SettingsExitGuard>();
            guard.prompt_open.store(false, Ordering::Release);
            if confirmed {
                guard.confirmed.store(true, Ordering::Release);
                handle.exit(code.unwrap_or(0));
            }
        });
    }
    true
}

fn window_appearance(dark: bool) -> (tauri::Theme, tauri::window::Color) {
    if dark {
        (tauri::Theme::Dark, tauri::window::Color(29, 30, 39, 255))
    } else {
        (tauri::Theme::Light, tauri::window::Color(251, 251, 254, 255))
    }
}

#[tauri::command]
fn sync_window_theme(window: tauri::WebviewWindow, dark: Option<bool>) -> Result<(), String> {
    window
        .set_theme(dark.map(|dark| window_appearance(dark).0))
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn open_settings_window(
    app: tauri::AppHandle,
    dark: bool,
    follow_system: bool,
) -> Result<(), String> {
    let opening = app.state::<SettingsWindowOpening>();
    let _guard = opening.0.lock().await;
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> tauri::Result<()> {
        if let Some(window) = handle.get_webview_window(SETTINGS_WINDOW) {
            if window.is_minimized()? {
                window.unminimize()?;
            }
            return if window.is_visible()? { window.set_focus() } else { Ok(()) };
        }
        let main = handle
            .get_webview_window("main")
            .ok_or(tauri::Error::WindowNotFound)?;
        let (theme, color) = window_appearance(dark);
        tauri::WebviewWindowBuilder::new(
            &handle,
            SETTINGS_WINDOW,
            tauri::WebviewUrl::App("settings".into()),
        )
        .title("Настройки — svodka")
        .inner_size(900.0, 690.0)
        .min_inner_size(620.0, 460.0)
        .theme((!follow_system).then_some(theme))
        .background_color(color)
        .visible(false)
        .on_page_load(|window, event| {
            if event.event() == tauri::webview::PageLoadEvent::Finished {
                if let Err(error) = window.show().and_then(|_| window.set_focus()) {
                    log::warn!("Could not show settings window: {error}");
                }
            }
        })
        .parent(&main)?
        .center()
        .build()?;
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

fn copy_text(app: tauri::AppHandle, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

struct ShortcutSetting(Mutex<String>);

#[tauri::command]
fn get_dictation_shortcut(state: tauri::State<'_, ShortcutSetting>) -> Result<String, String> {
    Ok(state.0.lock().map_err(|e| e.to_string())?.clone())
}

#[tauri::command]
fn set_dictation_shortcut(app: tauri::AppHandle, shortcut: String) -> Result<String, String> {
    if shortcut.len() > 80 || shortcut.is_empty() {
        return Err("Введите сочетание клавиш.".into());
    }
    let parsed = shortcut
        .parse::<Shortcut>()
        .map_err(|error| format!("Некорректное сочетание клавиш: {error}"))?;
    let state = app.state::<ShortcutSetting>();
    let mut previous = state.0.lock().map_err(|e| e.to_string())?;
    if previous.parse::<Shortcut>().ok() == Some(parsed) {
        return Ok(previous.clone());
    }
    if parsed.mods.is_empty() {
        return Err("Добавьте Ctrl, Alt, Shift или ⌘.".into());
    }
    app.global_shortcut()
        .register(parsed)
        .map_err(|e| e.to_string())?;
    if let Err(e) = app.global_shortcut().unregister(previous.as_str()) {
        let _ = app.global_shortcut().unregister(parsed);
        return Err(e.to_string());
    }
    *previous = shortcut.clone();
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    std::fs::write(data.join("shortcut.txt"), &shortcut).map_err(|e| e.to_string())?;
    Ok(shortcut)
}

fn folder_file(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("recording-folder.txt"))
}
#[tauri::command]
fn recording_folder(app: tauri::AppHandle) -> Result<String, String> {
    match std::fs::read_to_string(folder_file(&app)?) {
        Ok(folder) => Ok(folder),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}
#[tauri::command]
async fn choose_recording_folder(window: tauri::WebviewWindow) -> Result<String, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let app = window.app_handle().clone();
        let selected = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Папка для аудиозаписей")
            .blocking_pick_folder();
        if let Some(selected) = selected {
            let path = selected.into_path().map_err(|e| e.to_string())?;
            let destination = folder_file(&app)?;
            std::fs::create_dir_all(destination.parent().ok_or("Missing app data directory")?)
                .map_err(|e| e.to_string())?;
            std::fs::write(destination, path.to_string_lossy().as_bytes())
                .map_err(|e| e.to_string())?;
        }
        recording_folder(app)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn clear_recording_folder(app: tauri::AppHandle) -> Result<(), String> {
    match std::fs::remove_file(folder_file(&app)?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
async fn archive_recording(
    app: tauri::AppHandle,
    state: tauri::State<'_, audio::AudioState>,
    recording_id: String,
) -> Result<Option<String>, String> {
    let audio = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let folder = recording_folder(app)?;
        if folder.is_empty() {
            return Ok(None);
        }
        let path = audio::archive_recording(&audio, &recording_id, std::path::Path::new(&folder))?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn open_external(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !(url == "https://openrouter.ai"
        || url.starts_with("https://openrouter.ai/")
        || url == "https://platform.deepseek.com"
        || url.starts_with("https://platform.deepseek.com/"))
    {
        return Err("Unsupported external URL".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

#[derive(Default)]
struct PasteState(Mutex<Option<std::sync::mpsc::Sender<String>>>);
fn auto_paste_file(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("auto-paste.txt"))
}
#[tauri::command]
fn get_auto_paste(app: tauri::AppHandle) -> bool {
    auto_paste_file(&app)
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .as_deref()
        == Some("1")
}
#[tauri::command]
fn set_auto_paste(app: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    let path = auto_paste_file(&app)?;
    std::fs::create_dir_all(path.parent().ok_or("Missing app data directory")?)
        .map_err(|e| e.to_string())?;
    std::fs::write(path, if enabled { "1" } else { "0" }).map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    if enabled {
        macos_paste::request_permission();
    }
    if !enabled {
        if let Ok(mut pending) = app.state::<PasteState>().0.lock() {
            pending.take();
        }
    }
    Ok(enabled)
}
fn prepare_paste(app: &tauri::AppHandle) {
    if !get_auto_paste(app.clone()) {
        return;
    }
    let state = app.state::<PasteState>();
    let Ok(mut pending) = state.0.lock() else {
        return;
    };
    if pending.is_some() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    *pending = Some(tx);
    let app = app.clone();
    std::thread::spawn(move || {
        let result = paste_in_external_app(rx);
        if result != "cancelled" {
            let _ = app.emit("dictation-paste-result", result);
        }
    });
}

#[cfg(any(windows, target_os = "macos"))]
fn paste_in_external_app(text: std::sync::mpsc::Receiver<String>) -> String {
    let target = platform_paste::capture();
    let Ok(text) = text.recv_timeout(Duration::from_secs(3600)) else {
        return "cancelled".into();
    };
    target.map_or_else(|reason| reason, |target| target.complete(&text)).to_owned()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn paste_in_external_app(_text: std::sync::mpsc::Receiver<String>) -> String {
    "skipped".into()
}

#[tauri::command]
fn prepare_dictation_paste(app: tauri::AppHandle) {
    prepare_paste(&app);
}
#[tauri::command]
fn complete_dictation(app: tauri::AppHandle, text: String) -> Result<(), String> {
    copy_text(app.clone(), text.clone())?;
    if let Ok(mut pending) = app.state::<PasteState>().0.lock() {
        if let Some(sender) = pending.take() {
            let _ = sender.send(text);
        }
    }
    Ok(())
}
#[tauri::command]
fn cancel_dictation_paste(app: tauri::AppHandle) {
    if let Ok(mut pending) = app.state::<PasteState>().0.lock() {
        pending.take();
    }
}

fn recording_blocks_exit(app: &tauri::AppHandle) -> bool {
    if !audio::is_recording(&app.state::<audio::AudioState>()) {
        return false;
    }
    use tauri_plugin_dialog::DialogExt;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    app.dialog()
        .message("A recording is in progress. Stop the recording before closing svodka.")
        .title("Recording in progress")
        .show(|_| {});
    true
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|arg| arg == asr::GPU_WORKER_ARG) {
        let code = match asr::run_gpu_worker(args) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("{error}");
                1
            }
        };
        std::process::exit(code);
    }
    tauri::Builder::default()
        // This must be the first plugin so a second process exits before opening resources.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_log::Builder::new()
                .targets([tauri_plugin_log::Target::new(
                    tauri_plugin_log::TargetKind::LogDir {
                        file_name: Some("openspeek".into()),
                    },
                )])
                .filter(|metadata| metadata.target().starts_with("openspeek"))
                .level(log::LevelFilter::Info)
                .build(),
        )
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state() == ShortcutState::Pressed
                        && !app
                            .get_webview_window(SETTINGS_WINDOW)
                            .is_some_and(|window| window.is_focused().unwrap_or(false))
                    {
                        let _ = app.emit("dictation-toggle", ());
                    }
                })
                .build(),
        )
        .manage(audio::AudioState::default())
        .manage(SettingsWindowOpening::default())
        .manage(SettingsExitGuard::default())
        .manage(updater::Updates::default())
        .manage(PasteState::default())
        .setup(|app| {
            let data_dir = if cfg!(debug_assertions) {
                std::env::var_os("OPENSPEEK_DATA_DIR")
                    .map(PathBuf::from)
                    .unwrap_or(app.path().app_data_dir()?)
            } else {
                app.path().app_data_dir()?
            };
            let resource_dir = app.path().resource_dir()?;
            let backend = Backend {
                running: Mutex::new(None),
                data_dir,
                ffmpeg: ffmpeg_path(&resource_dir),
                ort_path: ort_path(&resource_dir),
                nemo_speech: nemo_speech_path(&resource_dir),
                audio: app.state::<audio::AudioState>().inner().clone(),
            };
            app.manage(backend);
            updater::start(app.handle())?;
            log::info!("Desktop application started");
            let show = MenuItem::with_id(app, "show", "Open svodka", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            let mut tray =
                TrayIconBuilder::new()
                    .menu(&menu)
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(window) = app.get_webview_window("main") {
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                        "quit" => app.exit(0),
                        _ => {}
                    });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            let default_shortcut = "CommandOrControl+Shift+Space".to_string();
            let stored = std::fs::read_to_string(app.path().app_data_dir()?.join("shortcut.txt"))
                .unwrap_or_default();
            let shortcut =
                if !stored.is_empty() && app.global_shortcut().register(stored.as_str()).is_ok() {
                    stored
                } else {
                    app.global_shortcut().register(default_shortcut.as_str())?;
                    default_shortcut
                };
            app.manage(ShortcutSetting(Mutex::new(shortcut)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_backend_info,
            open_settings_window,
            set_settings_dirty,
            sync_window_theme,
            open_external,
            get_auto_paste,
            set_auto_paste,
            prepare_dictation_paste,
            complete_dictation,
            cancel_dictation_paste,
            get_dictation_shortcut,
            set_dictation_shortcut,
            recording_folder,
            choose_recording_folder,
            clear_recording_folder,
            archive_recording,
            export::export_transcription,
            export::export_report,
            updater::update_state,
            updater::prepare_update,
            updater::install_update,
            audio::audio_devices,
            audio::start_recording,
            audio::call_recording_status,
            audio::set_call_recording_paused,
            audio::stop_recording,
            audio::discard_recording
        ])
        .build(tauri::generate_context!())
        .expect("Failed to build OpenSpeek desktop")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "main" => {
                if recording_blocks_exit(app) {
                    api.prevent_close();
                } else if let Some(settings) = app.get_webview_window(SETTINGS_WINDOW) {
                    let _ = settings.close();
                }
            }
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Destroyed,
                ..
            } if label == SETTINGS_WINDOW => {
                let guard = app.state::<SettingsExitGuard>();
                guard.dirty.store(false, std::sync::atomic::Ordering::Release);
            }
            tauri::RunEvent::ExitRequested { api, code, .. }
                if code != Some(tauri::RESTART_EXIT_CODE) =>
            {
                if recording_blocks_exit(app) {
                    app.state::<SettingsExitGuard>()
                        .confirmed.store(false, std::sync::atomic::Ordering::Release);
                    api.prevent_exit();
                } else if settings_block_exit(app, code) {
                    api.prevent_exit();
                }
            }
            tauri::RunEvent::Exit => {
                log::info!("Desktop application stopped");
                app.state::<Backend>().stop();
            }
            _ => {}
        });
}
