//! Local meeting recovery. Dictation never enters this module.
use super::*;
use crate::store::Store;
use std::fs::{self, File};
use uuid::Uuid;

pub(super) struct Journal {
    pub id: Uuid,
    dir: PathBuf,
    recovered: bool,
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Journal {
    pub fn begin(store: &Store, prefs: CallPreferences) -> Result<Self, String> {
        let dir = store.recording_dir().map_err(error)?;
        let id = Uuid::new_v4();
        store
            .begin_capture(id, prefs.participant_count, prefs.layout)
            .map_err(error)?;
        Ok(Self {
            id,
            dir,
            recovered: false,
        })
    }

    fn path(&self, suffix: &str) -> PathBuf {
        self.dir.join(format!("{}.{suffix}", self.id))
    }

    pub(super) fn part_path(&self, id: Uuid) -> PathBuf {
        self.dir.join(format!("{id}.wav"))
    }

    pub fn tracks(&self, store: &Store) -> Result<(Track, Track), String> {
        let mic = open_track(self.path("mic.pcm"), false)?;
        let sys = open_track(self.path("sys.pcm"), false)?;
        store.sync_recordings().map_err(error)?;
        Ok((mic, sys))
    }

    pub fn staging(&self) -> Result<tempfile::NamedTempFile, String> {
        tempfile::Builder::new()
            .prefix(&format!(".{}.", self.id))
            .suffix(".wav.part")
            .tempfile_in(&self.dir)
            .map_err(error)
    }

    pub fn publish(
        &self,
        store: &Store,
        file: tempfile::NamedTempFile,
        duration: u64,
        partial: bool,
        context: &CaptureContext,
    ) -> Result<(), String> {
        file.as_file().sync_all().map_err(error)?;
        drop(
            file.persist_noclobber(self.path("wav"))
                .map_err(|e| error(e.error))?,
        );
        self.register(store, duration, partial, context)
    }

    fn register(
        &self,
        store: &Store,
        duration: u64,
        partial: bool,
        context: &CaptureContext,
    ) -> Result<(), String> {
        store
            .register_capture(self.id, duration, partial, context, self.recovered)
            .map_err(error)?;
        if self.cleanup(store).is_err() {
            log::warn!("Raw track cleanup will be retried on restart");
        }
        Ok(())
    }

    fn cleanup(&self, store: &Store) -> Result<(), String> {
        for suffix in ["mic.pcm", "sys.pcm"] {
            let path = self.path(suffix);
            if regular(&path)? {
                fs::remove_file(path).map_err(error)?;
            }
        }
        store.sync_recordings().map_err(error)?;
        store.forget_capture(self.id).map_err(error)
    }

    pub fn failure(&self) -> String {
        if regular(&self.path("wav")).unwrap_or(false) {
            format!("Не удалось добавить запись в историю. При следующем запуске повторим восстановление. Копия WAV сохранена здесь:\n{}", self.path("wav").display())
        } else {
            format!("Не удалось собрать WAV. Проверьте свободное место и перезапустите приложение для восстановления дорожек из папки:\n{}", self.dir.display())
        }
    }

    pub(super) fn publish_recorded(
        &self,
        store: &Store,
        file: RecordingFile,
        duration: u64,
        partial: bool,
        prefs: CallPreferences,
        system_audio: bool,
    ) -> Result<Vec<String>, String> {
        match file {
            RecordingFile::Single(file) => {
                self.publish(
                    store,
                    file,
                    duration,
                    partial,
                    &prefs.capture_context(2, system_audio),
                )?;
                Ok(vec![self.id.to_string()])
            }
            RecordingFile::Split(parts) => {
                let rows: Vec<_> = parts
                    .iter()
                    .map(|p| {
                        (
                            p.id,
                            p.duration_ms,
                            prefs.capture_context(2, p.system_audio),
                        )
                    })
                    .collect();
                store
                    .register_capture_parts(self.id, &rows, partial, self.recovered)
                    .map_err(error)?;
                if self.cleanup(store).is_err() {
                    log::warn!("Raw track cleanup will be retried on restart");
                }
                Ok(parts.iter().map(|p| p.id.to_string()).collect())
            }
        }
    }

    fn recover(&self, store: &Store, prefs: CallPreferences) -> Result<(), String> {
        self.recover_with_limits(
            store,
            prefs,
            long_call::SINGLE_LIMIT,
            long_call::PART_FRAMES,
        )
    }

    fn recover_with_limits(
        &self,
        store: &Store,
        prefs: CallPreferences,
        maximum: u64,
        chunk: u64,
    ) -> Result<(), String> {
        // A crash between publishing the WAV and committing SQLite only needs
        // registration. Never overwrite an unexpected file.
        let wav = self.path("wav");
        if regular(&wav)? {
            let mut reader = hound::WavReader::open(&wav).map_err(error)?;
            let spec = reader.spec();
            if spec.channels != 2
                || spec.sample_rate != 48000
                || spec.bits_per_sample != 16
                || reader.duration() == 0
                || fs::metadata(&wav).map_err(error)?.len() != 44 + 4 * u64::from(reader.duration())
            {
                return Err("Invalid recovery WAV".into());
            }
            let mut signal = SystemSignal::default();
            for sample in reader.samples::<i16>().skip(1).step_by(2) {
                signal.push(sample.map_err(error)?);
                if signal.active >= 2 {
                    break;
                }
            }
            return self.register(
                store,
                u64::from(reader.duration()) * 1000 / 48000,
                true,
                &prefs.capture_context(2, signal.has_signal()),
            );
        }
        let track = |suffix| -> Result<File, String> {
            let path = self.path(suffix);
            if regular(&path)? {
                File::open(path).map_err(error)
            } else {
                // A missing channel contributes silence, never discard the other one.
                tempfile::tempfile_in(&self.dir).map_err(error)
            }
        };
        let mut mic = track("mic.pcm")?;
        let mut sys = track("sys.pcm")?;
        let frames = mic
            .metadata()
            .map_err(error)?
            .len()
            .max(sys.metadata().map_err(error)?.len())
            / 2;
        if frames == 0 {
            return self.cleanup(store);
        }
        // A killed WAV writer can leave a large staging file. Only discard
        // an unfinished rendering when the source PCM is still available.
        let prefix = format!(".{}.", self.id);
        for entry in fs::read_dir(&self.dir).map_err(error)? {
            let entry = entry.map_err(error)?;
            if entry
                .file_name()
                .to_str()
                .and_then(|n| n.strip_prefix(&prefix))
                .and_then(|s| s.strip_suffix(".wav.part"))
                .is_some_and(|tag| tag.len() == 6 && tag.bytes().all(|c| c.is_ascii_alphanumeric()))
                && entry.file_type().map_err(error)?.is_file()
            {
                fs::remove_file(entry.path()).map_err(error)?;
            }
        }
        let recorded =
            assemble_wav_with_limits(&mut mic, &mut sys, frames, true, Some(self), maximum, chunk)?;
        self.publish_recorded(
            store,
            recorded.file,
            recorded.duration_ms,
            true,
            prefs,
            recorded.system_audio_present,
        )
        .map(|_| ())
    }
}

pub(super) fn regular(path: &std::path::Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err("Invalid recovery file".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(error(e)),
    }
}

// Only run once per native process, never when the HTTP server reconnects.
pub(super) fn restore(store: &Store) -> Result<usize, String> {
    let dir = store.recording_dir().map_err(error)?;
    let mut failed = 0;
    for row in store.capture_journal().map_err(error)? {
        let Ok(id) = Uuid::parse_str(row["id"].as_str().unwrap_or_default()) else {
            continue;
        };
        if id.get_version_num() != 4 || row["id"] != id.to_string() {
            continue;
        }
        let journal = Journal {
            id,
            dir: dir.clone(),
            recovered: true,
        };
        let result = if row["finished"] == 1 {
            journal.cleanup(store)
        } else {
            let prefs = CallPreferences::new(row["participants"].as_i64(), row["layout"].as_str());
            journal.recover(store, prefs)
        };
        if result.is_err() {
            log::warn!("Could not restore a recording or clean its raw tracks");
            failed += 1;
        }
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn database(dir: &std::path::Path) -> Store {
        let store = Store::new(dir.join("history.db"));
        store.init().unwrap();
        store
    }

    fn synthetic_call(store: &Store) -> Journal {
        let journal = Journal::begin(store, CallPreferences::new(Some(4), None)).unwrap();
        let (mic, sys) = journal.tracks(store).unwrap();
        for (track, sample) in [(&mic, 0.5), (&sys, -0.25)] {
            save_samples(track, || 0, 48000, &vec![sample; 48000], None, 0);
            track.lock().unwrap().file.sync_all().unwrap();
        }
        journal
    }

    #[test]
    fn oversized_restart_publishes_all_frames_in_numbered_drafts_without_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let store = database(dir.path());
        let prefs = CallPreferences::new(Some(4), None);
        let journal = Journal::begin(&store, prefs).unwrap();
        let (mic, sys) = journal.tracks(&store).unwrap();
        drop((mic, sys));
        let input: Vec<i16> = (1..=15).collect();
        fs::write(
            journal.path("mic.pcm"),
            input
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        fs::write(
            journal.path("sys.pcm"),
            input
                .iter()
                .take(11)
                .flat_map(|x| (-x).to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let db = rusqlite::Connection::open(dir.path().join("history.db")).unwrap();
        db.execute_batch("CREATE TRIGGER fail_second BEFORE INSERT ON recording_drafts WHEN (SELECT count(*) FROM recording_drafts)>0 BEGIN SELECT RAISE(ABORT,'disk full'); END;").unwrap();
        assert!(journal.recover_with_limits(&store, prefs, 10, 6).is_err());
        assert!(store.list_recording_drafts().unwrap().is_empty());
        assert!(journal.path("mic.pcm").exists());
        db.execute_batch("DROP TRIGGER fail_second").unwrap();
        journal.recover_with_limits(&store, prefs, 10, 6).unwrap();
        assert_eq!(restore(&store).unwrap(), 0);
        let mut rows = store.list_recording_drafts().unwrap();
        rows.sort_by(|a, b| {
            a["last_error_message"]
                .as_str()
                .cmp(&b["last_error_message"].as_str())
        });
        assert_eq!(rows.len(), 3);
        let mut stereo = vec![];
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row["last_error_message"], format!("Часть {} из 3", i + 1));
            let path = store
                .draft_audio_path(row["id"].as_str().unwrap())
                .unwrap()
                .unwrap();
            let mut reader = hound::WavReader::open(path).unwrap();
            assert!(reader.duration() <= 6);
            stereo.extend(reader.samples::<i16>().map(Result::unwrap));
        }
        let expected: Vec<i16> = input
            .iter()
            .flat_map(|x| [*x, if *x <= 11 { -*x } else { 0 }])
            .collect();
        assert_eq!(stereo, expected);
        assert!(store.capture_journal().unwrap().is_empty());
        assert!(!journal.path("mic.pcm").exists());
    }

    #[test]
    fn killed_recorder_restores_both_channels_once() {
        const KEY: &str = "SVODKA_TEST_CAPTURE_CHILD";
        if let Some(dir) = std::env::var_os(KEY) {
            let dir = PathBuf::from(dir);
            let store = database(&dir);
            let journal = Journal::begin(&store, CallPreferences::new(Some(4), None)).unwrap();
            let (mic, sys) = journal.tracks(&store).unwrap();
            let (mic_in, _mic_writer) = track_writer(mic.clone(), None);
            let (sys_in, _sys_writer) = track_writer(sys.clone(), None);
            for (input, sample) in [(&mic_in, 0.5), (&sys_in, -0.25)] {
                for packet in 0..100 {
                    assert!(input.push(AudioPacket {
                        first_sample: packet * 480,
                        rate: 48000,
                        samples: vec![sample; 480],
                        timestamp: None,
                        resumed_at: None,
                        dropped_frames: 0,
                    }));
                }
            }
            while [&mic, &sys]
                .iter()
                .any(|t| t.lock().unwrap().next_frame != Some(48000))
            {
                thread::sleep(Duration::from_millis(5));
            }
            fs::write(dir.join("ready"), []).unwrap();
            let (stop, rx) = mpsc::channel();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(30));
                let _ = stop.send(());
            });
            sync_until_stopped([&mic, &sys], rx).unwrap();
            panic!("Parent did not kill recording process");
        }
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "audio::journal::tests::killed_recorder_restores_both_channels_once",
            ])
            .env(KEY, dir.path())
            .spawn()
            .unwrap();
        let ready = dir.path().join("ready");
        let start = Instant::now();
        while !ready.exists() && start.elapsed() < Duration::from_secs(15) {
            if child.try_wait().unwrap().is_some() {
                panic!("Capture worker exited early");
            }
            thread::sleep(Duration::from_millis(25));
        }
        // Let the recorder complete a normal disk sync with the writers still live.
        thread::sleep(Duration::from_millis(2200));
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        assert!(ready.exists());
        let store = Arc::new(database(dir.path()));
        AudioState::default()
            .set_draft_store(store.clone())
            .unwrap();
        assert_eq!(restore(&store).unwrap(), 0);
        let rows = store.list_recording_drafts().unwrap();
        assert_eq!(rows.len(), 1);
        let draft = &rows[0];
        assert_eq!(draft["last_error_code"], "capture_recovered");
        assert_eq!(draft["duration_ms"], 1000);
        assert_eq!(draft["capture_partial"], true);
        assert_eq!(draft["attempt_no"], 0);
        assert_eq!(draft["intent"]["participant_count"], 4);
        assert_eq!(draft["system_audio_present"], true);
        let id = draft["id"].as_str().unwrap();
        let wav = store.draft_audio_path(id).unwrap().unwrap();
        let mut reader = hound::WavReader::open(wav).unwrap();
        assert_eq!(reader.duration(), 48000);
        assert!(reader
            .samples::<i16>()
            .enumerate()
            .all(|(i, s)| s.unwrap() == if i % 2 == 0 { 16383 } else { -8191 }));
        assert_eq!(
            fs::read_dir(store.recording_dir().unwrap())
                .unwrap()
                .count(),
            1
        );
        assert!(store.capture_journal().unwrap().is_empty());
    }

    #[test]
    fn failed_database_commit_keeps_published_wav_and_tracks_until_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = database(dir.path());
        let journal = synthetic_call(&store);
        let db = rusqlite::Connection::open(dir.path().join("history.db")).unwrap();
        db.execute_batch("CREATE TRIGGER reject_draft BEFORE INSERT ON recording_drafts BEGIN SELECT RAISE(ABORT,'disk full'); END;").unwrap();
        assert_eq!(restore(&store).unwrap(), 1);
        assert!(journal.path("wav").is_file() && journal.path("mic.pcm").is_file());
        assert!(store.list_recording_drafts().unwrap().is_empty());
        db.execute_batch("DROP TRIGGER reject_draft").unwrap();
        assert_eq!(restore(&store).unwrap(), 0);
        assert_eq!(store.list_recording_drafts().unwrap().len(), 1);
        assert!(!journal.path("mic.pcm").exists());
        store
            .delete_recording_draft(&journal.id.to_string())
            .unwrap();
        assert_eq!(restore(&store).unwrap(), 0);
        assert!(store.list_recording_drafts().unwrap().is_empty());
    }

    #[test]
    fn reconnect_does_not_finalize_a_live_recording_and_restart_replaces_staging() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(database(dir.path()));
        let state = AudioState::default();
        state.set_draft_store(store.clone()).unwrap();
        let journal = synthetic_call(&store);
        let (_, part) = journal.staging().unwrap().keep().unwrap();
        state.set_draft_store(store.clone()).unwrap();
        assert!(store.list_recording_drafts().unwrap().is_empty());
        assert!(part.is_file());
        AudioState::default()
            .set_draft_store(store.clone())
            .unwrap();
        assert!(!part.exists());
        assert_eq!(store.list_recording_drafts().unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn recovery_never_reads_or_removes_a_replaced_track() {
        let dir = tempfile::tempdir().unwrap();
        let store = database(dir.path());
        let journal = synthetic_call(&store);
        let external = dir.path().join("unrelated");
        fs::write(&external, b"unrelated").unwrap();
        let path = journal.path("mic.pcm");
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&external, &path).unwrap();
        let other = synthetic_call(&store);
        assert_eq!(restore(&store).unwrap(), 1);
        assert!(other.path("wav").is_file());
        assert!(path.is_symlink() && !journal.path("wav").exists());
        assert_eq!(fs::read(external).unwrap(), b"unrelated");
    }

    #[test]
    fn missing_channel_and_unfinished_sample_preserve_audio_and_skip_empty_start() {
        let dir = tempfile::tempdir().unwrap();
        let store = database(dir.path());
        let journal = synthetic_call(&store);
        fs::remove_file(journal.path("mic.pcm")).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(journal.path("sys.pcm"))
            .unwrap()
            .write_all(&[1])
            .unwrap();
        Journal::begin(&store, CallPreferences::new(None, None)).unwrap();
        assert_eq!(restore(&store).unwrap(), 0);
        assert!(store.capture_journal().unwrap().is_empty());
        let mut wav = hound::WavReader::open(journal.path("wav")).unwrap();
        assert_eq!(wav.duration(), 48000);
        assert_eq!(
            wav.samples::<i16>()
                .take(2)
                .map(Result::unwrap)
                .collect::<Vec<_>>(),
            [0, -8191]
        );
    }
}
