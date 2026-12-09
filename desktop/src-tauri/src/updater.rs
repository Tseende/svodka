use crate::audio::{self, AudioState};
use serde::Serialize;
use std::{io, path::Path, sync::Mutex, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};
use tokio::{fs, io::AsyncWriteExt};

const UPDATE_CACHE_FILE: &str = "pending-update";

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Disabled,
    Idle,
    Checking,
    Available {
        version: String,
    },
    Downloading {
        version: String,
        percent: Option<u64>,
    },
    Ready {
        version: String,
    },
    Installing {
        version: String,
    },
    Error,
}

struct Pending {
    update: Update,
    bytes: Option<Vec<u8>>,
}

struct Inner {
    status: Status,
    pending: Option<Pending>,
}

pub struct Updates(Mutex<Inner>);

impl Default for Updates {
    fn default() -> Self {
        Self(Mutex::new(Inner {
            status: Status::Disabled,
            pending: None,
        }))
    }
}

#[derive(Serialize)]
pub struct UpdateState {
    #[serde(rename = "installedVersion")]
    installed_version: String,
    #[serde(flatten)]
    status: Status,
}

#[tauri::command]
pub fn update_state(app: AppHandle, state: State<'_, Updates>) -> Result<UpdateState, String> {
    let inner = state.0.lock().map_err(|error| error.to_string())?;
    Ok(UpdateState {
        installed_version: app.package_info().version.to_string(),
        status: inner.status.clone(),
    })
}

fn publish(app: &AppHandle, inner: &mut Inner, status: Status) {
    inner.status = status;
    let _ = app.emit("update-state", &inner.status);
}

pub fn start(app: &AppHandle) -> tauri::Result<()> {
    if !app.config().plugins.0.contains_key("updater") {
        return Ok(());
    }
    app.plugin(tauri_plugin_updater::Builder::new().build())?;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Ok(mut inner) = app.state::<Updates>().0.lock() {
            publish(&app, &mut inner, Status::Idle);
        }
        let cache = app
            .path()
            .app_cache_dir()
            .ok()
            .map(|dir| dir.join(UPDATE_CACHE_FILE));
        if let Some(path) = &cache {
            if let Ok(updater) = app.updater() {
                if let Some(pending) = restore_cached_update(path, &updater).await {
                    mark_pending(&app, pending);
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            if let Err(error) = check_for_update(&app, cache.as_deref()).await {
                log::warn!("Update check failed: {error}");
                if let Ok(mut inner) = app.state::<Updates>().0.lock() {
                    publish(&app, &mut inner, Status::Error);
                }
            }
            tokio::time::sleep(Duration::from_secs(4 * 60 * 60)).await;
        }
    });
    Ok(())
}

async fn check_for_update(
    app: &AppHandle,
    cache: Option<&Path>,
) -> tauri_plugin_updater::Result<()> {
    let state = app.state::<Updates>();
    if let Ok(mut inner) = state.0.lock() {
        if matches!(
            inner.status,
            Status::Available { .. }
                | Status::Downloading { .. }
                | Status::Ready { .. }
                | Status::Installing { .. }
        ) {
            return Ok(());
        }
        publish(app, &mut inner, Status::Checking);
    } else {
        return Ok(());
    }
    let Some(update) = app
        .updater_builder()
        .timeout(Duration::from_secs(60 * 20))
        .build()?
        .check()
        .await?
    else {
        if let Some(path) = cache {
            let _ = fs::remove_file(path).await;
            let _ = fs::remove_file(path.with_extension("json")).await;
        }
        if let Ok(mut inner) = state.0.lock() {
            publish(app, &mut inner, Status::Idle);
        }
        return Ok(());
    };
    mark_pending(
        app,
        Pending {
            update,
            bytes: None,
        },
    );
    Ok(())
}

fn mark_pending(app: &AppHandle, pending: Pending) {
    let version = pending.update.version.clone();
    let status = if pending.bytes.is_some() {
        Status::Ready { version }
    } else {
        Status::Available { version }
    };
    if let Ok(mut inner) = app.state::<Updates>().0.lock() {
        inner.pending = Some(pending);
        publish(app, &mut inner, status);
    }
}

async fn restore_cached_update(path: &Path, updater: &Updater) -> Option<Pending> {
    let manifest = fs::read(path.with_extension("json")).await.ok()?;
    let manifest = serde_json::from_slice(&manifest).ok()?;
    let update = updater.restore_update(manifest).ok()??;
    let bytes = fs::read(path).await.ok()?;
    update.verify(&bytes).ok()?;
    Some(Pending {
        update,
        bytes: Some(bytes),
    })
}

async fn cache_update(path: &Path, update: &Update, bytes: &[u8]) -> io::Result<()> {
    let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(directory).await?;
    let manifest = serde_json::to_vec(&update.raw_json)?;
    write_cache_file(path, bytes).await?;
    write_cache_file(&path.with_extension("json"), &manifest).await
}

async fn write_cache_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension("partial");
    let _ = fs::remove_file(&temporary).await;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .await?;
    let result = async {
        file.write_all(bytes).await?;
        file.flush().await?;
        drop(file);
        fs::rename(&temporary, path).await
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_file(&temporary).await;
    }
    result
}

#[tauri::command]
pub async fn prepare_update(app: AppHandle, version: String) -> Result<(), String> {
    let state = app.state::<Updates>();
    let update = {
        let mut inner = state.0.lock().map_err(|error| error.to_string())?;
        if matches!(&inner.status, Status::Ready { version: ready } if ready == &version) {
            return Ok(());
        }
        if !matches!(&inner.status, Status::Available { version: available } if available == &version)
        {
            return Err("Обновление недоступно.".into());
        }
        let update = inner
            .pending
            .as_ref()
            .ok_or("Обновление недоступно.")?
            .update
            .clone();
        publish(
            &app,
            &mut inner,
            Status::Downloading {
                version: version.clone(),
                percent: None,
            },
        );
        update
    };

    match download_update(&app, &state, &update).await {
        Ok(bytes) => {
            if let Ok(cache) = app.path().app_cache_dir() {
                if let Err(error) =
                    cache_update(&cache.join(UPDATE_CACHE_FILE), &update, &bytes).await
                {
                    log::warn!("Could not cache the verified update: {error}");
                }
            }
            mark_pending(
                &app,
                Pending {
                    update,
                    bytes: Some(bytes),
                },
            );
            Ok(())
        }
        Err(error) => {
            mark_pending(
                &app,
                Pending {
                    update,
                    bytes: None,
                },
            );
            Err(error.to_string())
        }
    }
}

async fn download_update(
    app: &AppHandle,
    state: &Updates,
    update: &Update,
) -> tauri_plugin_updater::Result<Vec<u8>> {
    let version = &update.version;
    let mut downloaded = 0u64;
    let mut last_percent = None;
    update
        .download(
            |chunk, total| {
                downloaded = downloaded.saturating_add(chunk as u64);
                let percent = total.filter(|total| *total > 0).map(|total| {
                    downloaded
                        .saturating_mul(100)
                        .saturating_div(total)
                        .min(100)
                });
                if percent != last_percent {
                    last_percent = percent;
                    if let Ok(mut inner) = state.0.lock() {
                        publish(
                            app,
                            &mut inner,
                            Status::Downloading {
                                version: version.clone(),
                                percent,
                            },
                        );
                    }
                }
            },
            || {},
        )
        .await
}

#[tauri::command]
pub async fn install_update(app: AppHandle, version: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Updates>();
        let audio_state = app.state::<AudioState>();
        let (update, bytes) = {
            let mut inner = state.0.lock().map_err(|error| error.to_string())?;
            if !matches!(&inner.status, Status::Ready { version: ready } if ready == &version) {
                return Err("Обновление ещё не готово.".into());
            }
            let pending = inner.pending.as_mut().ok_or("Обновление ещё не готово.")?;
            audio::begin_update(&audio_state)?;
            let Some(bytes) = pending.bytes.take() else {
                audio::end_update(&audio_state);
                return Err("Обновление ещё не готово.".into());
            };
            let update = pending.update.clone();
            publish(
                &app,
                &mut inner,
                Status::Installing {
                    version: version.clone(),
                },
            );
            (update, bytes)
        };
        if let Err(error) = update.install(&bytes) {
            audio::end_update(&audio_state);
            mark_pending(
                &app,
                Pending {
                    update,
                    bytes: Some(bytes),
                },
            );
            return Err(error.to_string());
        }
        #[cfg(not(windows))]
        app.request_restart();
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}
