//! Durable call recordings. Client input never supplies a filesystem path.
use super::{columns, rows, Store};
use crate::audio::CaptureContext;
use rusqlite::{params, Connection, OptionalExtension, Result, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use uuid::Uuid;

const GRACE: Duration = Duration::from_secs(24 * 60 * 60);
pub(super) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS recording_drafts (
        id TEXT PRIMARY KEY NOT NULL, file_relpath TEXT NOT NULL UNIQUE,
        created_at INTEGER NOT NULL DEFAULT (unixepoch()), updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
        duration_ms INTEGER NOT NULL CHECK(duration_ms >= 0), capture_partial INTEGER NOT NULL,
        capture_channels INTEGER, system_audio_present INTEGER,
        state TEXT NOT NULL CHECK(state IN ('saved','transcribing','interrupted','failed','partial','completed','audio_missing')),
        attempt_id TEXT, attempt_no INTEGER NOT NULL DEFAULT 0, history_id INTEGER REFERENCES analysis_history(id),
        intent_json TEXT NOT NULL DEFAULT '{}', last_error_code TEXT, last_error_message TEXT);
        CREATE TABLE IF NOT EXISTS capture_journal (
            id TEXT PRIMARY KEY NOT NULL, created_at INTEGER NOT NULL DEFAULT (unixepoch()),
            participants INTEGER NOT NULL, layout TEXT, finished INTEGER NOT NULL DEFAULT 0);
        CREATE INDEX IF NOT EXISTS recording_draft_history ON recording_drafts(history_id);
        CREATE TABLE IF NOT EXISTS draft_file_cleanup(id TEXT PRIMARY KEY NOT NULL);
        CREATE TRIGGER IF NOT EXISTS draft_cleanup_after_completion AFTER UPDATE OF state ON recording_drafts
          WHEN NEW.state='completed' AND OLD.state!='completed'
          BEGIN INSERT OR IGNORE INTO draft_file_cleanup(id) VALUES(NEW.id); END;
        CREATE TRIGGER IF NOT EXISTS draft_prevent_active_delete BEFORE DELETE ON recording_drafts
          WHEN OLD.state='transcribing'
          BEGIN SELECT RAISE(ABORT, 'Cannot delete an active recording draft'); END;
        CREATE TRIGGER IF NOT EXISTS draft_cleanup_after_delete AFTER DELETE ON recording_drafts
          BEGIN INSERT OR IGNORE INTO draft_file_cleanup(id) VALUES(OLD.id); END;
        CREATE TRIGGER IF NOT EXISTS draft_delete_with_history BEFORE DELETE ON analysis_history
          BEGIN DELETE FROM recording_drafts WHERE history_id=OLD.id; END;")?;
    let fields = columns(db, "recording_drafts")?;
    for name in ["capture_channels", "system_audio_present"] {
        if !fields.contains(name) {
            db.execute(
                &format!("ALTER TABLE recording_drafts ADD COLUMN {name} INTEGER"),
                [],
            )?;
        }
    }
    if !fields.contains("audio_copy_pending") {
        db.execute(
            "ALTER TABLE recording_drafts ADD COLUMN audio_copy_pending INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}
fn io_error(e: io::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(e))
}
fn invalid(msg: &'static str) -> rusqlite::Error {
    io_error(io::Error::new(io::ErrorKind::InvalidInput, msg))
}
fn uuid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id && u.get_version_num() == 4)
}
fn wav_name(id: &str) -> Result<String> {
    if uuid(id) {
        Ok(format!("{id}.wav"))
    } else {
        Err(invalid("Invalid recording ID"))
    }
}
fn is_regular(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(m.file_type().is_file()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}
fn sync_dir(dir: &Path) -> Result<()> {
    // Windows does not provide Unix-style fsync on directories via std::fs::File.
    #[cfg(unix)]
    {
        fs::File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(io_error)?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
fn ids(db: &Connection, sql: &str) -> Result<Vec<String>> {
    let mut q = db.prepare(sql)?;
    let v = q.query_map([], |r| r.get(0))?.collect::<Result<_>>()?;
    Ok(v)
}
fn safe_intent(input: &Value) -> Result<Value> {
    let obj = input
        .as_object()
        .ok_or_else(|| invalid("Intent must be an object"))?;
    let mut out = Map::new();
    for (k, v) in obj {
        let s = v.as_str().unwrap_or("");
        let ok = match k.as_str() {
            "transcription_mode" => matches!(s, "cloud" | "local"),
            "analysis_type" => {
                matches!(s, "Arbitrary" | "OneOnOne")
                    || s.strip_prefix("Custom-")
                        .is_some_and(|n| n.parse::<i64>().is_ok())
            }
            "analysis_length" | "length_mode" | "length" => {
                matches!(s, "Bullet" | "Short" | "Medium" | "Long" | "Standard")
            }
            "speaker_layout" => matches!(s, "mixed" | "rm_left_employee_right"),
            "transcribe_only" => v.is_boolean() || matches!(s, "true" | "false"),
            "participant_count" => v
                .as_i64()
                .or_else(|| s.parse().ok())
                .is_some_and(|n| (1..=100).contains(&n)),
            "template_id" => v.as_i64().is_some() || s.parse::<i64>().is_ok(),
            // These IDs must already have been validated by the route against supported models.
            "analysis_model" | "transcription_model" => {
                !s.is_empty()
                    && s.len() <= 120
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"/._:-".contains(&c))
                    && !s.starts_with('/')
                    && !s.contains("..")
                    && !s.starts_with("sk-")
            }
            _ => continue, // Never persist paths, text, tokens, consent, custom prompts or arbitrary fields.
        };
        if !ok {
            return Err(invalid("Invalid recording intent option"));
        }
        out.insert(k.clone(), v.clone());
    }
    Ok(Value::Object(out))
}
fn local_context(intent: &str) -> (String, usize) {
    let v: Value = serde_json::from_str(intent).unwrap_or_default();
    let layout = v["speaker_layout"]
        .as_str()
        .filter(|s| matches!(*s, "mixed" | "rm_left_employee_right"))
        .unwrap_or("mixed");
    let count = v["participant_count"]
        .as_u64()
        .or_else(|| v["participant_count"].as_str()?.parse().ok())
        .filter(|n| (1..=100).contains(n))
        .unwrap_or(2);
    (layout.to_owned(), count as usize)
}
impl Store {
    pub(crate) fn recording_dir(&self) -> Result<PathBuf> {
        let dir = self
            .path
            .parent()
            .ok_or_else(|| invalid("No application data directory"))?
            .join("recordings");
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&dir)
        };
        #[cfg(not(unix))]
        let created = fs::create_dir(&dir);
        match created {
            Ok(()) => {
                if let Some(parent) = dir.parent() {
                    sync_dir(parent)?
                }
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(io_error(e)),
        }
        if !fs::symlink_metadata(&dir)
            .map_err(io_error)?
            .file_type()
            .is_dir()
        {
            return Err(invalid("Invalid recording directory"));
        }
        Ok(dir)
    }
    // Commit the identity before starting the microphone. Never infer ownership
    // of files from a directory listing, or persist a provider/consent here.
    pub(crate) fn begin_capture(
        &self,
        id: Uuid,
        participants: u16,
        layout: Option<&str>,
    ) -> Result<()> {
        self.connect()?.execute(
            "INSERT INTO capture_journal(id,participants,layout) VALUES(?,?,?)",
            params![id.to_string(), participants, layout],
        )?;
        Ok(())
    }

    pub(crate) fn capture_journal(&self) -> Result<Vec<Value>> {
        rows(
            &self.connect()?,
            "SELECT id,participants,layout,finished FROM capture_journal",
            [],
        )
    }

    pub(crate) fn sync_recordings(&self) -> Result<()> {
        sync_dir(&self.recording_dir()?)
    }

    // Publication of the draft and retirement of the raw tracks share a
    // transaction. A crash during cleanup must never resurrect deleted audio.
    pub(crate) fn register_capture(
        &self,
        id: Uuid,
        duration_ms: u64,
        partial: bool,
        context: &CaptureContext,
        recovered: bool,
    ) -> Result<()> {
        let duration_ms = i64::try_from(duration_ms).map_err(|_| invalid("Invalid duration"))?;
        let id = id.to_string();
        let name = wav_name(&id)?;
        let dir = self.recording_dir()?;
        if !is_regular(&dir.join(&name))? {
            return Err(invalid("Missing finalized WAV"));
        }
        sync_dir(&dir)?;
        let intent = safe_intent(
            &json!({"speaker_layout":context.speaker_layout,"participant_count":context.participant_count}),
        )?;
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "INSERT INTO recording_drafts(id,file_relpath,created_at,duration_ms,capture_partial,state,intent_json,capture_channels,system_audio_present,last_error_code)
             SELECT id,?,created_at,?,?,'saved',?,?,?,? FROM capture_journal WHERE id=? AND finished=0",
            params![name,duration_ms,partial,intent.to_string(),context.channels,context.system_audio_present,recovered.then_some("capture_recovered"),id],
        )? != 1 {
            return Err(invalid("Capture already finalized"));
        }
        tx.execute("UPDATE capture_journal SET finished=1 WHERE id=?", [&id])?;
        tx.commit()
    }

    pub(crate) fn forget_capture(&self, id: Uuid) -> Result<()> {
        self.connect()?
            .execute("DELETE FROM capture_journal WHERE id=?", [id.to_string()])?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn save_recording_draft(
        &self,
        id: Uuid,
        file: &tempfile::NamedTempFile,
        duration_ms: u64,
        partial: bool,
    ) -> Result<()> {
        self.save_recording_draft_with_capture(id, file, duration_ms, partial, None)
    }
    #[cfg(test)]
    pub(crate) fn save_recording_draft_with_capture(
        &self,
        id: Uuid,
        file: &tempfile::NamedTempFile,
        duration_ms: u64,
        partial: bool,
        capture: Option<&CaptureContext>,
    ) -> Result<()> {
        let default = CaptureContext {
            channels: 2,
            system_audio_present: false,
            participant_count: 2,
            speaker_layout: "mixed",
        };
        let ctx = capture.unwrap_or(&default);
        let dir = self.recording_dir()?;
        let dst = dir.join(wav_name(&id.to_string())?);
        let mut staging = tempfile::NamedTempFile::new_in(&dir).map_err(io_error)?;
        io::copy(&mut file.reopen().map_err(io_error)?, staging.as_file_mut()).map_err(io_error)?;
        staging.as_file().sync_all().map_err(io_error)?;
        if dst.try_exists().map_err(io_error)? {
            return Err(invalid("Already exists"));
        }
        self.begin_capture(id, ctx.participant_count, Some(ctx.speaker_layout))?;
        staging
            .persist_noclobber(dst)
            .map_err(|e| io_error(e.error))?;
        self.register_capture(id, duration_ms, partial, ctx, false)?;
        self.forget_capture(id)
    }
    /// Requires both a database row and the canonical filename, never a path stored in an intent.
    pub(crate) fn draft_audio_path(&self, id: &str) -> Result<Option<PathBuf>> {
        if !uuid(id) {
            return Ok(None);
        }
        let name = wav_name(id)?;
        let db = self.connect()?;
        let has:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM recording_drafts WHERE id=? AND file_relpath=? AND state!='audio_missing' AND (state!='completed' OR audio_copy_pending=1))",params![id,name],|r|r.get(0))?;
        if !has {
            return Ok(None);
        }
        let path = self.recording_dir()?.join(name);
        Ok(is_regular(&path)?.then_some(path))
    }
    pub(crate) fn list_recording_drafts(&self) -> Result<Vec<Value>> {
        let mut list=rows(&self.connect()?,"SELECT id,created_at,updated_at,duration_ms,capture_partial,capture_channels,system_audio_present,CASE WHEN audio_copy_pending=1 AND state='completed' THEN 'audio_copy_pending' ELSE state END AS state,attempt_no,history_id,intent_json,last_error_code,last_error_message FROM recording_drafts WHERE state!='completed' OR audio_copy_pending=1 ORDER BY created_at DESC,rowid DESC",[])?;
        for v in &mut list {
            let m = v.as_object_mut().unwrap();
            let intent = m
                .remove("intent_json")
                .and_then(|v| serde_json::from_str(v.as_str()?).ok())
                .unwrap_or_else(|| json!({}));
            m.insert("intent".into(), intent);
            let partial = m["capture_partial"].as_i64() == Some(1);
            m.insert("capture_partial".into(), json!(partial));
            let signal = m["system_audio_present"].as_i64().map(|n| n == 1);
            m.insert("system_audio_present".into(), json!(signal));
        }
        Ok(list)
    }
    /// Legacy saved rows have no capture context. Treat them as mixed, with
    /// the same default participant count as an unspecified native start.
    pub(crate) fn draft_local_context(&self, id: &str) -> Result<Option<(String, usize)>> {
        if !uuid(id) {
            return Ok(None);
        }
        let intent: Option<String> = self.connect()?.query_row(
            "SELECT intent_json FROM recording_drafts WHERE id=? AND state NOT IN ('completed','audio_missing')",
            [id],
            |r| r.get(0),
        ).optional()?;
        Ok(intent.map(|intent| local_context(&intent)))
    }
    pub(crate) fn begin_draft_attempt(&self, id: &str, intent: &Value) -> Result<Option<String>> {
        if !uuid(id) {
            return Ok(None);
        }
        let mut intent = safe_intent(intent)?;
        let a = Uuid::new_v4().to_string();
        let name = wav_name(id)?;
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row:Option<(String,String)>=tx.query_row("SELECT file_relpath,intent_json FROM recording_drafts WHERE id=? AND state IN ('saved','failed','interrupted','partial')",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let Some((rel, previous_intent)) = row else {
            return Ok(None);
        };
        if rel != name || !is_regular(&self.recording_dir()?.join(&name))? {
            tx.execute("UPDATE recording_drafts SET state='audio_missing',audio_copy_pending=0,updated_at=unixepoch(),last_error_code='audio_missing',last_error_message='Аудиофайл не найден.' WHERE id=?",[id])?;
            tx.commit()?;
            return Ok(None);
        }
        // A restart inherits only the local capture defaults when a field is
        // missing. Never inherit provider consent or other execution options here.
        let (layout, count) = local_context(&previous_intent);
        let object = intent
            .as_object_mut()
            .expect("safe_intent returns an object");
        object
            .entry("speaker_layout")
            .or_insert_with(|| json!(layout));
        object
            .entry("participant_count")
            .or_insert_with(|| json!(count));
        let intent = intent.to_string();
        let changed=tx.execute("UPDATE recording_drafts SET state='transcribing',attempt_id=?,attempt_no=attempt_no+1,intent_json=?,last_error_code=NULL,last_error_message=NULL,updated_at=unixepoch() WHERE id=? AND state IN ('saved','failed','interrupted','partial')",params![a,intent,id])?;
        tx.commit()?;
        Ok((changed == 1).then_some(a))
    }
    pub(crate) fn fail_draft_attempt(&self, id: &str, attempt: &str, code: &str) -> Result<bool> {
        let (code, message) = match code {
            "timeout" => ("timeout", "Истекло время обработки записи."),
            "interrupted" => ("interrupted", "Обработка прервана."),
            "busy" => ("busy", "Предыдущая обработка ещё завершается."),
            _ => ("transcription_failed", "Не удалось расшифровать запись."),
        };
        Ok(self.connect()?.execute("UPDATE recording_drafts SET state='failed',last_error_code=?,last_error_message=?,updated_at=unixepoch() WHERE id=? AND attempt_id=? AND state='transcribing'",params![code,message,id,attempt])?==1)
    }
    pub(crate) fn recover_recording_drafts(&self) -> Result<()> {
        let dir = self.recording_dir()?;
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("UPDATE recording_drafts SET state='interrupted',last_error_code='interrupted',last_error_message='Приложение было закрыто во время обработки.',updated_at=unixepoch() WHERE state='transcribing'",[])?;
        let mut stmt = tx.prepare("SELECT id,file_relpath FROM recording_drafts WHERE state!='audio_missing' AND (state!='completed' OR audio_copy_pending=1)")?;
        let drafts = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>>>()?;
        drop(stmt);
        for (id, rel) in drafts {
            if wav_name(&id).is_err() || rel != format!("{id}.wav") || !is_regular(&dir.join(&rel))?
            {
                tx.execute("UPDATE recording_drafts SET state='audio_missing',audio_copy_pending=0,updated_at=unixepoch(),last_error_code='audio_missing',last_error_message='Аудиофайл не найден.' WHERE id=?",[id])?;
            }
        }
        tx.commit()?;
        // A locked stale WAV (e.g. on Windows) must not prevent access to other
        // transcripts. Its deletion request survives in SQLite for another attempt.
        for cleanup in [
            self.drain_draft_cleanup(),
            self.gc_orphan_wavs(&dir, SystemTime::now()),
        ] {
            match cleanup {
                Err(rusqlite::Error::ToSqlConversionFailure(cause)) if cause.is::<io::Error>() => {
                    log::warn!("Some managed recording cleanup will be retried on next startup");
                }
                other => other?,
            }
        }
        Ok(())
    }
    fn gc_orphan_wavs(&self, dir: &Path, now: SystemTime) -> Result<()> {
        let db = self.connect()?;
        for entry in fs::read_dir(dir).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            if !entry.file_type().map_err(io_error)?.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let id = if let Some(id) = name.strip_suffix(".wav").filter(|s| uuid(s)) {
                id
            } else if let Some((id, _)) = name
                .strip_prefix('.')
                .and_then(|s| s.strip_suffix(".wav.part"))
                .and_then(|s| s.split_once('.'))
                .filter(|(id, s)| {
                    uuid(id) && s.len() == 6 && s.bytes().all(|c| c.is_ascii_alphanumeric())
                })
            {
                id
            } else {
                continue;
            };
            let m = fs::symlink_metadata(entry.path()).map_err(io_error)?;
            if !m.is_file()
                || !now
                    .duration_since(m.modified().map_err(io_error)?)
                    .is_ok_and(|age| age > GRACE)
            {
                continue;
            }
            let known: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM recording_drafts WHERE id=?1 UNION ALL SELECT 1 FROM capture_journal WHERE id=?1)",
                [id],
                |r| r.get(0),
            )?;
            if !known {
                match fs::remove_file(entry.path()) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(io_error(e)),
                }
            }
        }
        Ok(())
    }
    pub(crate) fn cleanup_completed_draft(&self, id: &str) -> Result<()> {
        self.connect()?.execute("INSERT OR IGNORE INTO draft_file_cleanup(id) SELECT id FROM recording_drafts WHERE id=? AND state='completed' AND audio_copy_pending=0",[id])?;
        self.drain_draft_cleanup()
    }
    /// None means an active attempt must finish before the draft can be deleted.
    pub(crate) fn delete_recording_draft(&self, id: &str) -> Result<Option<bool>> {
        if !uuid(id) {
            return Ok(Some(false));
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if Self::has_active_draft(&tx, Some(id))? {
            return Ok(None);
        }
        if !self.delete_unfinished_draft(&tx, id)? {
            return Ok(Some(false));
        }
        tx.commit()?;
        self.drain_draft_cleanup()?;
        Ok(Some(true))
    }
    /// Clear the unfinished queue, not the history. False means an active
    /// attempt prevented the operation; no rows or files were deleted.
    pub(crate) fn clear_recording_drafts(&self) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if Self::has_active_draft(&tx, None)? {
            return Ok(false);
        }
        for id in ids(
            &tx,
            "SELECT id FROM recording_drafts WHERE state!='completed' OR audio_copy_pending=1",
        )? {
            self.delete_unfinished_draft(&tx, &id)?;
        }
        tx.commit()?;
        self.drain_draft_cleanup()?;
        Ok(true)
    }
    fn has_active_draft(tx: &rusqlite::Transaction<'_>, id: Option<&str>) -> Result<bool> {
        match id {
            Some(id) => tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM recording_drafts WHERE id=? AND state='transcribing')",
                [id],
                |r| r.get(0),
            ),
            None => tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM recording_drafts WHERE state='transcribing')",
                [],
                |r| r.get(0),
            ),
        }
    }
    fn delete_unfinished_draft(&self, tx: &rusqlite::Transaction<'_>, id: &str) -> Result<bool> {
        // Check under the same write lock as checkpointing; a stale draft button
        // must never delete a transcript that completed after the view was loaded.
        let row: Option<(String, Option<i64>, String)> = tx
            .query_row(
                "SELECT state,history_id,file_relpath FROM recording_drafts WHERE id=? AND state!='transcribing' AND (state!='completed' OR audio_copy_pending=1)",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((state, history, rel)) = row else {
            return Ok(false);
        };
        if let Some(h) = history.filter(|_| state != "completed") {
            // The file may have vanished since startup. Retain any usable text
            // even if recovery has not yet advanced the draft to audio_missing.
            let has_audio = state != "audio_missing"
                && rel == wav_name(id)?
                && is_regular(&self.recording_dir()?.join(&rel))?;
            if has_audio {
                tx.execute("DELETE FROM transcript_search WHERE analysis_id=?", [h])?;
                tx.execute("DELETE FROM analysis_history WHERE id=?", [h])?;
            }
        }
        // Deleting linked history above may already have removed this draft.
        tx.execute(
            "DELETE FROM recording_drafts WHERE id=? AND state!='transcribing' AND (state!='completed' OR audio_copy_pending=1)",
            [id],
        )?;
        Ok(true)
    }
    pub(super) fn drain_draft_cleanup(&self) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pending = ids(&tx, "SELECT id FROM draft_file_cleanup")?;
        if pending.is_empty() {
            return Ok(());
        }
        let dir = self.recording_dir()?;
        for id in pending {
            let path = dir.join(wav_name(&id)?);
            let protected: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM recording_drafts WHERE id=? AND (state!='completed' OR audio_copy_pending=1))",
                [&id],
                |r| r.get(0),
            )?;
            if !protected {
                match fs::symlink_metadata(&path) {
                    Ok(m) if m.is_file() => fs::remove_file(&path).map_err(io_error)?,
                    Ok(_) => (), // Never follow a symlink, junction or user-supplied directory.
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(io_error(e)),
                }
            }
            tx.execute("DELETE FROM draft_file_cleanup WHERE id=?", [id])?;
        }
        sync_dir(&dir)?;
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        sync::{Arc, Barrier},
    };
    use tempfile::{tempdir, NamedTempFile, TempDir};
    fn setup() -> (TempDir, Store) {
        let d = tempdir().unwrap();
        let s = Store::new(d.path().join("test.db"));
        s.init().unwrap();
        (d, s)
    }
    fn wav() -> NamedTempFile {
        let f = NamedTempFile::new().unwrap();
        let mut w = hound::WavWriter::new(
            f.as_file(),
            hound::WavSpec {
                channels: 2,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for n in 0i16..96 {
            w.write_sample(n).unwrap();
        }
        w.finalize().unwrap();
        f
    }
    fn capture(s: &Store) -> String {
        let id = Uuid::new_v4();
        s.save_recording_draft(id, &wav(), 1, false).unwrap();
        id.to_string()
    }
    fn row(s: &Store, id: &str) -> Value {
        s.list_recording_drafts()
            .unwrap()
            .into_iter()
            .find(|r| r["id"] == id)
            .unwrap()
    }
    fn partial(s: &Store, id: &str) -> i64 {
        let h=s.save_analysis(&json!({"analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"","transcription":"partial text","transcription_partial":true})).unwrap();
        s.connect()
            .unwrap()
            .execute(
                "UPDATE recording_drafts SET state='partial',history_id=? WHERE id=?",
                params![h, id],
            )
            .unwrap();
        h
    }

    #[test]
    fn durable_wav_and_restart_recovery_do_not_automatically_reprocess() {
        let (dir, s) = setup();
        let f = wav();
        let id = Uuid::new_v4();
        s.save_recording_draft(id, &f, 121, true).unwrap();
        let id = id.to_string();
        let path = s.draft_audio_path(&id).unwrap().unwrap();
        assert_eq!(fs::read(&path).unwrap(), fs::read(f.path()).unwrap());
        drop(f);
        assert!(s.begin_draft_attempt(&id,&json!({"transcription_mode":"local","api_key":"private","cloud_consent":true,"text":"not persisted","path":"not persisted"})).unwrap().is_some());
        drop(s);
        let reopened = Store::new(dir.path().join("test.db"));
        reopened.init().unwrap();
        reopened.recover_recording_drafts().unwrap();
        reopened.recover_recording_drafts().unwrap();
        let r = row(&reopened, &id);
        assert_eq!(r["state"], "interrupted");
        assert_eq!(
            r["intent"],
            json!({"transcription_mode":"local","speaker_layout":"mixed","participant_count":2})
        );
        assert_eq!(r["duration_ms"], 121);
        assert_eq!(r["capture_partial"], true);
        assert_eq!(r["attempt_no"], 1);
        assert!(path.exists());
        assert!(r.get("file_relpath").is_none());
    }
    #[test]
    fn legacy_draft_schema_migrates_with_safe_local_default() {
        let (_d, s) = setup();
        let id = capture(&s);
        s.connect()
            .unwrap()
            .execute_batch(
                "ALTER TABLE recording_drafts DROP COLUMN capture_channels;
             ALTER TABLE recording_drafts DROP COLUMN system_audio_present;",
            )
            .unwrap();
        s.init().unwrap();
        s.init().unwrap();
        assert_eq!(
            s.draft_local_context(&id).unwrap(),
            Some(("mixed".into(), 2))
        );
        let r = row(&s, &id);
        assert!(r["capture_channels"].is_null());
        assert!(r["system_audio_present"].is_null());
    }

    #[test]
    fn retry_merges_only_missing_local_capture_options() {
        let (_d, s) = setup();
        let id = Uuid::new_v4();
        let ctx = CaptureContext {
            channels: 2,
            system_audio_present: true,
            participant_count: 6,
            speaker_layout: "rm_left_employee_right",
        };
        s.save_recording_draft_with_capture(id, &wav(), 1, false, Some(&ctx))
            .unwrap();
        let id = id.to_string();
        let first = s
            .begin_draft_attempt(&id, &json!({"transcription_mode":"cloud","consent":true}))
            .unwrap()
            .unwrap();
        assert_eq!(
            row(&s, &id)["intent"],
            json!({"transcription_mode":"cloud","speaker_layout":"rm_left_employee_right","participant_count":6})
        );
        assert!(s.fail_draft_attempt(&id, &first, "timeout").unwrap());
        s.begin_draft_attempt(&id, &json!({"speaker_layout":"mixed"}))
            .unwrap()
            .unwrap();
        assert_eq!(
            row(&s, &id)["intent"],
            json!({"speaker_layout":"mixed","participant_count":6})
        );
        assert_eq!(
            s.draft_local_context(&id).unwrap(),
            Some(("mixed".into(), 6))
        );
        assert_eq!(row(&s, &id)["system_audio_present"], true);
    }

    #[test]
    fn simultaneous_start_and_late_error_are_fenced() {
        let (_d, s) = setup();
        let id = capture(&s);
        let b = Arc::new(Barrier::new(3));
        let wins = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let b = b.clone();
                    let s = &s;
                    let id = &id;
                    scope.spawn(move || {
                        b.wait();
                        s.begin_draft_attempt(id, &json!({})).unwrap()
                    })
                })
                .collect();
            b.wait();
            workers
                .into_iter()
                .filter_map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(wins.len(), 1);
        assert!(s.fail_draft_attempt(&id, &wins[0], "timeout").unwrap());
        let next = s.begin_draft_attempt(&id, &json!({})).unwrap().unwrap();
        assert_ne!(next, wins[0]);
        assert!(!s.fail_draft_attempt(&id, &wins[0], "timeout").unwrap());
        assert_eq!(row(&s, &id)["state"], "transcribing");
        assert_eq!(row(&s, &id)["attempt_no"], 2);
    }
    #[test]
    fn failed_retry_preserves_prior_partial_and_missing_audio_deletion_preserves_text() {
        let (_d, s) = setup();
        let id = capture(&s);
        let h = partial(&s, &id);
        let a = s.begin_draft_attempt(&id, &json!({})).unwrap().unwrap();
        assert!(s
            .fail_draft_attempt(&id, &a, "user secrets never displayed")
            .unwrap());
        let r = row(&s, &id);
        assert_eq!(r["history_id"], h);
        assert_eq!(r["last_error_code"], "transcription_failed");
        fs::remove_file(s.draft_audio_path(&id).unwrap().unwrap()).unwrap();
        assert!(s.begin_draft_attempt(&id, &json!({})).unwrap().is_none());
        assert_eq!(row(&s, &id)["state"], "audio_missing");
        assert_eq!(s.delete_recording_draft(&id).unwrap(), Some(true));
        assert!(s.get_analysis(h).unwrap().is_some());
        assert_eq!(s.delete_recording_draft(&id).unwrap(), Some(false));
    }
    #[test]
    fn disappear_after_startup_before_delete_still_preserves_previous_partial() {
        let (_d, s) = setup();
        let id = capture(&s);
        let h = partial(&s, &id);
        fs::remove_file(s.draft_audio_path(&id).unwrap().unwrap()).unwrap();
        assert_eq!(s.delete_recording_draft(&id).unwrap(), Some(true));
        assert!(s.get_analysis(h).unwrap().is_some());
    }
    #[test]
    fn deletion_routes_clean_only_managed_files_and_history() {
        let (_d, s) = setup();
        let export = wav();
        let unrelated=s.save_analysis(&json!({"analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"unrelated"})).unwrap();
        for via_history in [true, false] {
            let id = capture(&s);
            let local = s.draft_audio_path(&id).unwrap().unwrap();
            let h = partial(&s, &id);
            if via_history {
                assert!(s.delete_analysis(h).unwrap());
            } else {
                assert_eq!(s.delete_recording_draft(&id).unwrap(), Some(true));
            }
            assert!(!local.exists());
            assert!(s.get_analysis(h).unwrap().is_none());
        }
        let id = capture(&s);
        let h = partial(&s, &id);
        let local = s.draft_audio_path(&id).unwrap().unwrap();
        assert!(s.clear_recording_drafts().unwrap());
        assert!(s.list_recording_drafts().unwrap().is_empty());
        assert!(!local.exists());
        assert!(s.get_analysis(h).unwrap().is_none());
        assert!(s.get_analysis(unrelated).unwrap().is_some());
        assert!(export.path().exists());
    }
    #[test]
    fn stale_draft_delete_and_bulk_clear_preserve_completed_history_and_search() {
        let (_d, s) = setup();
        let id = capture(&s);
        let history = partial(&s, &id);
        let wav = s.draft_audio_path(&id).unwrap().unwrap();
        let attempt = s.begin_draft_attempt(&id, &json!({})).unwrap().unwrap();
        // Simulate checkpoint winning the write lock just before a stale delete request.
        assert_eq!(s.connect().unwrap().execute(
            "UPDATE recording_drafts SET state='completed' WHERE id=? AND attempt_id=? AND state='transcribing'",
            params![id, attempt],
        ).unwrap(), 1);
        assert!(s.list_recording_drafts().unwrap().is_empty());
        assert_eq!(s.delete_recording_draft(&id).unwrap(), Some(false));
        assert!(s.clear_recording_drafts().unwrap());
        assert!(!wav.exists()); // Completion cleanup still runs.
        assert!(s.get_analysis(history).unwrap().is_some());
        assert_eq!(s.search_transcripts("partial", 20, 0).unwrap().len(), 1);
        let state: String = s
            .connect()
            .unwrap()
            .query_row(
                "SELECT state FROM recording_drafts WHERE id=?",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "completed");
        // Explicit deletion from History still removes the transcript, index and linkage.
        assert!(s.delete_analysis(history).unwrap());
        assert!(s.search_transcripts("partial", 20, 0).unwrap().is_empty());
        assert!(s.get_analysis(history).unwrap().is_none());
        assert_eq!(s.delete_recording_draft(&id).unwrap(), Some(false));
    }

    #[test]
    fn bulk_clear_preserves_linked_text_when_audio_disappears_or_is_already_missing() {
        let (_d, s) = setup();
        let mut keep = Vec::new();
        for recover_first in [true, false] {
            let id = capture(&s);
            keep.push(partial(&s, &id));
            fs::remove_file(s.draft_audio_path(&id).unwrap().unwrap()).unwrap();
            if recover_first {
                s.recover_recording_drafts().unwrap();
            }
            assert_eq!(
                row(&s, &id)["state"],
                if recover_first {
                    "audio_missing"
                } else {
                    "partial"
                }
            );
        }
        let valid = capture(&s);
        let wav = s.draft_audio_path(&valid).unwrap().unwrap();
        let delete = partial(&s, &valid);
        let attempt = s.begin_draft_attempt(&valid, &json!({})).unwrap().unwrap();
        assert_eq!(s.delete_recording_draft(&valid).unwrap(), None);
        assert!(!s.clear_recording_drafts().unwrap());
        assert_eq!(s.list_recording_drafts().unwrap().len(), 3);
        assert!(s.get_analysis(delete).unwrap().is_some());
        assert!(wav.exists());
        assert!(s.fail_draft_attempt(&valid, &attempt, "timeout").unwrap());
        assert!(s.clear_recording_drafts().unwrap());
        assert!(s.list_recording_drafts().unwrap().is_empty());
        assert!(!s.fail_draft_attempt(&valid, &attempt, "timeout").unwrap());
        assert!(!wav.exists());
        assert!(s.get_analysis(delete).unwrap().is_none());
        for h in keep {
            assert!(s.get_analysis(h).unwrap().is_some());
        }
        assert_eq!(s.search_transcripts("partial", 20, 0).unwrap().len(), 2);
    }

    #[test]
    fn history_deletion_cannot_remove_audio_being_used_by_active_retry() {
        let (_d, s) = setup();
        let id = capture(&s);
        let history = partial(&s, &id);
        let wav = s.draft_audio_path(&id).unwrap().unwrap();
        let attempt = s.begin_draft_attempt(&id, &json!({})).unwrap().unwrap();

        assert_eq!(s.delete_analysis_if_idle(history).unwrap(), None);
        assert!(s.delete_analysis(history).is_err());
        // The SQLite guard also protects another history deletion path added in
        // the future before it has a chance to queue cleanup of the active WAV.
        assert!(s
            .connect()
            .unwrap()
            .execute("DELETE FROM analysis_history", [])
            .is_err());
        assert_eq!(row(&s, &id)["state"], "transcribing");
        assert!(s.get_analysis(history).unwrap().is_some());
        assert!(wav.exists());

        assert!(s.fail_draft_attempt(&id, &attempt, "timeout").unwrap());
        assert_eq!(s.delete_analysis_if_idle(history).unwrap(), Some(true));
        assert_eq!(s.delete_analysis_if_idle(history).unwrap(), Some(false));
        assert!(!wav.exists());
        assert!(s.list_recording_drafts().unwrap().is_empty());
    }
    #[test]
    fn only_committed_completed_draft_can_release_wav() {
        let (_d, s) = setup();
        let id = capture(&s);
        let local = s.draft_audio_path(&id).unwrap().unwrap();
        let h = partial(&s, &id);
        s.cleanup_completed_draft(&id).unwrap();
        assert!(local.exists());
        s.connect()
            .unwrap()
            .execute(
                "UPDATE recording_drafts SET state='completed' WHERE id=?",
                [&id],
            )
            .unwrap();
        // Simulates termination before normal post-commit file cleanup.
        s.recover_recording_drafts().unwrap();
        assert!(!local.exists());
        assert!(s.get_analysis(h).unwrap().is_some());
        s.cleanup_completed_draft(&id).unwrap();
        assert!(s.list_recording_drafts().unwrap().is_empty());
    }
    #[test]
    fn disk_or_db_failure_does_not_report_saved_or_clobber_files() {
        let (_d, s) = setup();
        let dir = s.recording_dir().unwrap();
        let id = Uuid::new_v4();
        let target = dir.join(format!("{id}.wav"));
        fs::write(&target, b"unowned").unwrap();
        assert!(s.save_recording_draft(id, &wav(), 1, false).is_err());
        assert!(s.list_recording_drafts().unwrap().is_empty());
        assert_eq!(fs::read(&target).unwrap(), b"unowned");
        let pending = Uuid::new_v4();
        s.connect().unwrap().execute_batch("CREATE TRIGGER reject_draft BEFORE INSERT ON recording_drafts BEGIN SELECT RAISE(ABORT,'simulated full db'); END;").unwrap();
        assert!(s.save_recording_draft(pending, &wav(), 1, false).is_err());
        let emergency = dir.join(format!("{pending}.wav"));
        s.gc_orphan_wavs(&dir, SystemTime::now() + GRACE + Duration::from_secs(2))
            .unwrap();
        assert!(emergency.is_file());
        assert_eq!(s.capture_journal().unwrap()[0]["id"], pending.to_string());
        assert!(s.list_recording_drafts().unwrap().is_empty());
    }
    #[test]
    fn gc_observes_grace_and_skips_foreign_and_linked_files() {
        let (_d, s) = setup();
        let id = capture(&s);
        let dir = s.recording_dir().unwrap();
        let known = dir.join(format!("{id}.wav"));
        let foreign = dir.join("my-user-export.wav");
        fs::write(&foreign, b"export").unwrap();
        let orphan = dir.join(format!("{}.wav", Uuid::new_v4()));
        fs::write(&orphan, b"wav").unwrap();
        let part = dir.join(format!(".{}.abc123.wav.part", Uuid::new_v4()));
        fs::write(&part, b"partial").unwrap();
        #[cfg(unix)]
        let symlink = dir.join(format!("{}.wav", Uuid::new_v4()));
        #[cfg(unix)]
        std::os::unix::fs::symlink(&foreign, &symlink).unwrap();
        s.gc_orphan_wavs(&dir, SystemTime::now()).unwrap();
        assert!(orphan.exists() && part.exists());
        s.gc_orphan_wavs(&dir, SystemTime::now() + GRACE + Duration::from_secs(2))
            .unwrap();
        assert!(!orphan.exists() && !part.exists());
        assert!(known.exists() && foreign.exists());
        #[cfg(unix)]
        assert!(symlink.exists());
    }
    #[test]
    fn invalid_or_replaced_paths_are_never_used_for_reads_or_cleanup() {
        let (_d, s) = setup();
        let id = capture(&s);
        let mut outside = NamedTempFile::new().unwrap();
        outside.write_all(b"external").unwrap();
        s.connect()
            .unwrap()
            .execute(
                "UPDATE recording_drafts SET file_relpath=? WHERE id=?",
                params![outside.path().to_str().unwrap(), id],
            )
            .unwrap();
        assert!(s.draft_audio_path("../outside").unwrap().is_none());
        assert!(s.draft_audio_path(&id).unwrap().is_none());
        s.recover_recording_drafts().unwrap();
        assert_eq!(row(&s, &id)["state"], "audio_missing");
        assert_eq!(s.delete_recording_draft(&id).unwrap(), Some(true));
        assert_eq!(fs::read(outside.path()).unwrap(), b"external");
        #[cfg(unix)]
        {
            let id = capture(&s);
            let link = s.draft_audio_path(&id).unwrap().unwrap();
            fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(outside.path(), &link).unwrap();
            assert!(s.draft_audio_path(&id).unwrap().is_none());
            s.recover_recording_drafts().unwrap();
            assert_eq!(row(&s, &id)["state"], "audio_missing");
            let other = tempdir().unwrap();
            let dir = s.recording_dir().unwrap();
            fs::rename(&dir, dir.with_extension("old")).unwrap();
            std::os::unix::fs::symlink(other.path(), dir).unwrap();
            assert!(s
                .save_recording_draft(Uuid::new_v4(), &wav(), 1, false)
                .is_err());
            assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
        }
    }
}
