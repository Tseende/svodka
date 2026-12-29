use super::*;
use rusqlite::TransactionBehavior::Immediate;

impl Store {
    pub(crate) fn draft_capture_partial(
        &self,
        id: &str,
        attempt: &str,
    ) -> rusqlite::Result<Option<bool>> {
        self.connect()?.query_row("SELECT capture_partial FROM recording_drafts WHERE id=? AND attempt_id=? AND state='transcribing'",params![id,attempt],|r|r.get(0)).optional()
    }
    pub(crate) fn mark_missing_draft_audio(&self, id: &str) -> rusqlite::Result<()> {
        // Based on a validated draft lookup, never a path submitted by a caller.
        self.connect()?.execute("UPDATE recording_drafts SET state='audio_missing',audio_copy_pending=0,updated_at=unixepoch(),last_error_code='audio_missing',last_error_message='Аудиофайл не найден.' WHERE id=? AND (state IN ('saved','partial','failed','interrupted') OR audio_copy_pending=1)",[id])?;
        Ok(())
    }
    pub(crate) fn recover_reports(&self) -> rusqlite::Result<()> {
        self.connect()?.execute("UPDATE analysis_history SET report_status='failed',report_error_code='interrupted',report_error_message='Формирование отчёта прервано. Расшифровка сохранена.',worker_token=NULL WHERE report_status='pending'",[])?;
        Ok(())
    }

    /// The draft fence, history, cues and FTS become visible together. An unsuccessful
    /// retry cannot mutate its predecessor. Explicit reprocessing preserves its old text.
    pub(crate) fn checkpoint_transcript(
        &self,
        data: &Value,
        cues: &[Cue],
        draft: Option<(&str, &str)>,
        token: &str,
        report: bool,
    ) -> rusqlite::Result<Option<i64>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        let id = Self::insert_transcript(&tx, data, cues)?;
        tx.execute(
            "UPDATE analysis_history SET worker_token=?,report_status=? WHERE id=?",
            params![token, if report { "pending" } else { "not_requested" }, id],
        )?;
        if let Some((draft_id, attempt)) = draft {
            let state = if data["transcription_partial"].as_bool().unwrap_or(false) {
                "partial"
            } else {
                "completed"
            };
            if tx.execute("UPDATE recording_drafts SET history_id=?,state=?,audio_copy_pending=(?2='completed' AND (SELECT retain_audio FROM library_preferences)=1),updated_at=unixepoch(),last_error_code=NULL,last_error_message=NULL WHERE id=? AND attempt_id=? AND state='transcribing'",params![id,state,draft_id,attempt])?!=1 { return Ok(None); }
        }
        tx.commit()?;
        Ok(Some(id))
    }

    pub(crate) fn save_corrected_checkpoint(
        &self,
        id: i64,
        token: &str,
        text: &str,
        cues: &[Cue],
        route: &Value,
    ) -> rusqlite::Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        // Snapshot the unique original exactly once, in the same transaction as correction.
        let original: Option<String> = tx.query_row("SELECT transcription FROM analysis_history WHERE id=? AND worker_token=? AND revision=0",params![id,token],|r|r.get(0)).optional()?;
        let Some(original) = original else {
            return Ok(false);
        };
        let raw_cues: Vec<Cue> = Self::read_segments(&tx, id)?
            .into_iter()
            .map(|(_, cue)| cue)
            .collect();
        tx.execute(
            "INSERT OR IGNORE INTO raw_transcripts(analysis_id,transcription,cues) VALUES(?,?,?)",
            params![id, original, json!(raw_cues).to_string()],
        )?;
        if tx.execute("UPDATE analysis_history SET transcription=?,cleanup_route=? WHERE id=? AND worker_token=? AND revision=0",params![text,sql_value(route),id,token])?!=1 { return Ok(false); }
        tx.execute(
            "DELETE FROM transcription_segments WHERE analysis_id=?",
            [id],
        )?;
        tx.execute("DELETE FROM transcript_search WHERE analysis_id=?", [id])?;
        let mut insert=tx.prepare("INSERT INTO transcription_segments(analysis_id,idx,start_ms,end_ms,speaker,channel,text) VALUES (?,?,?,?,?,?,?)")?;
        for (i, c) in cues.iter().enumerate() {
            insert.execute(params![
                id, i as i64, c.start_ms, c.end_ms, c.speaker, c.channel, c.text
            ])?;
        }
        drop(insert);
        index_segments(&tx, id, cues)?;
        tx.commit()?;
        Ok(true)
    }

    /// Claims the saved *text* and its token under one write lock, never an audio path.
    pub(crate) fn begin_saved_report(
        &self,
        id: i64,
        token: &str,
    ) -> rusqlite::Result<Option<String>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        let n=tx.execute("UPDATE analysis_history SET report_status='pending',report_error_code=NULL,report_error_message=NULL,worker_token=? WHERE id=? AND ((report_status IN ('not_requested','failed') AND analysis_result='') OR (report_stale=1 AND report_status!='pending')) AND trim(COALESCE(transcription,''))!=''",params![token,id])?;
        if n != 1 {
            return Ok(None);
        }
        let text = tx.query_row(
            "SELECT transcription FROM analysis_history WHERE id=?",
            [id],
            |r| r.get(0),
        )?;
        tx.commit()?;
        Ok(Some(text))
    }

    pub(crate) fn finish_saved_report(
        &self,
        id: i64,
        token: &str,
        content: &str,
        meta: &Value,
    ) -> rusqlite::Result<bool> {
        Ok(self.connect()?.execute("UPDATE analysis_history SET analysis_result=?,report_stale=0,
            report_edit=COALESCE((SELECT max(revision) FROM transcript_edits WHERE analysis_id=analysis_history.id),-1),
            indexed_report=?,report_status='ready',report_error_code=NULL,report_error_message=NULL,worker_token=NULL,report_route=?,analysis_type=?,analysis_type_label=?,length_mode=?,model_used=?,analysis_model_requested=?,analysis_model_used=?,analysis_model_fallback_reason=NULL,report_word_count=?,report_was_compressed=?,report_was_truncated=? WHERE id=? AND worker_token=? AND report_status='pending'",params![content,meta["indexed_report"].as_bool().unwrap_or(false),sql_value(&meta["text_route"]),sql_value(&meta["analysis_type"]),sql_value(&meta["analysis_type_label"]),sql_value(&meta["length"]),sql_value(&meta["analysis_model_used"]),sql_value(&meta["analysis_model_requested"]),sql_value(&meta["analysis_model_used"]),sql_value(&meta["report_word_count"]),sql_value(&meta["report_was_compressed"]),sql_value(&meta["report_was_truncated"]),id,token])?==1)
    }
    pub(crate) fn fail_saved_report(&self, token: &str, code: &str) -> rusqlite::Result<bool> {
        let (code, msg) = match code {
            "timeout" => (
                "timeout",
                "Истекло время формирования отчёта. Расшифровка сохранена.",
            ),
            "route_changed" => (
                "route_changed",
                "Проверьте выбранное подключение. Текст сохранён и не отправлен.",
            ),
            _ => (
                "provider_unavailable",
                "Отчёт не сформирован. Расшифровка сохранена.",
            ),
        };
        Ok(self.connect()?.execute("UPDATE analysis_history SET report_status='failed',report_error_code=?,report_error_message=?,worker_token=NULL WHERE worker_token=? AND report_status='pending'",params![code,msg,token])?==1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_retries_are_versioned_only_on_success_and_obsolete_transactions_roll_back() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::new(dir.path().join("db"));
        s.init().unwrap();
        let id = uuid::Uuid::new_v4();
        s.save_recording_draft(id, &tempfile::NamedTempFile::new().unwrap(), 1, false)
            .unwrap();
        let id = id.to_string();
        let row = |text: &str, partial: bool| json!({"transcription":text,"transcription_partial":partial,"analysis_result":"","analysis_type":"Arbitrary","length_mode":"Medium"});
        let begin = || s.begin_draft_attempt(&id, &json!({})).unwrap().unwrap();
        let a = begin();
        let first = s
            .checkpoint_transcript(
                &row("неполный уникальный", true),
                &[],
                Some((&id, &a)),
                "a",
                false,
            )
            .unwrap()
            .unwrap();
        let b = begin();
        assert!(s.fail_draft_attempt(&id, &b, "timeout").unwrap());
        assert_eq!(s.list_recording_drafts().unwrap()[0]["history_id"], first);
        let c = begin();
        assert!(s
            .checkpoint_transcript(
                &row("нежелательный", false),
                &[],
                Some((&id, &b)),
                "b",
                false
            )
            .unwrap()
            .is_none());
        assert_eq!(
            s.search_transcripts("нежелательный", 10, 0).unwrap().len(),
            0
        );
        assert_eq!(s.get_history(10, 0, None, false).unwrap().len(), 1);
        let latest = s
            .checkpoint_transcript(
                &row("принятый полный", false),
                &[],
                Some((&id, &c)),
                "c",
                false,
            )
            .unwrap()
            .unwrap();
        assert_ne!(first, latest);
        assert_eq!(
            s.get_analysis(first).unwrap().unwrap()["transcription"],
            "неполный уникальный"
        );
        assert!(s.draft_audio_path(&id).unwrap().is_none());
        assert!(s.begin_draft_attempt(&id, &json!({})).unwrap().is_none());
        assert_eq!(s.search_transcripts("уникальный", 10, 0).unwrap().len(), 1);
        assert_eq!(s.search_transcripts("принятый", 10, 0).unwrap().len(), 1);
    }
}

#[cfg(test)]
mod old_schema {
    use super::*;
    #[test]
    fn legacy_rows_are_classified_without_guessing_completeness() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE analysis_history (id INTEGER PRIMARY KEY AUTOINCREMENT,timestamp TEXT NOT NULL,analysis_type TEXT NOT NULL,length_mode TEXT NOT NULL,transcription TEXT,analysis_result TEXT NOT NULL,model_used TEXT,original_filename TEXT);
          INSERT INTO analysis_history(timestamp,analysis_type,length_mode,transcription,analysis_result) VALUES ('before','Arbitrary','Medium','старый текст',''),('before','Arbitrary','Medium','другой текст','готовый отчёт');").unwrap();
        drop(db);
        let s = Store::new(path);
        s.init().unwrap();
        s.recover_reports().unwrap();
        s.init().unwrap();
        let text = s.get_analysis(1).unwrap().unwrap();
        let report = s.get_analysis(2).unwrap().unwrap();
        assert_eq!(text["report_status"], "not_requested");
        assert_eq!(report["report_status"], "ready");
        assert_eq!(report["analysis_result"], "готовый отчёт");
        assert!(text["transcription_partial"].is_null());
        assert!(report["transcription_partial"].is_null());
        assert_eq!(s.search_transcripts("старый", 5, 0).unwrap().len(), 1);
    }
}
