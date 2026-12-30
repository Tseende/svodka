use super::*;
use rusqlite::{Result, TransactionBehavior::Immediate};

pub(super) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS folders(
            id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, folded TEXT NOT NULL UNIQUE,
            shared INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS library_preferences(
            id INTEGER PRIMARY KEY CHECK(id=1), mcp INTEGER NOT NULL DEFAULT 0,
            retain_audio INTEGER NOT NULL DEFAULT 0);
        INSERT OR IGNORE INTO library_preferences(id) VALUES(1);
        CREATE TABLE IF NOT EXISTS meeting_audio(
            analysis_id INTEGER PRIMARY KEY REFERENCES analysis_history(id) ON DELETE CASCADE,
            mp3 BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS raw_transcripts(
            analysis_id INTEGER PRIMARY KEY REFERENCES analysis_history(id) ON DELETE CASCADE,
            transcription TEXT NOT NULL, cues TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS transcript_edits(
            analysis_id INTEGER NOT NULL REFERENCES analysis_history(id) ON DELETE CASCADE,
            revision INTEGER NOT NULL, original TEXT NOT NULL, changes TEXT NOT NULL,
            PRIMARY KEY(analysis_id,revision));
    ",
    )?;
    let names = columns(db, "analysis_history")?;
    for (name, ty) in [
        (
            "folder_id",
            "INTEGER REFERENCES folders(id) ON DELETE SET NULL",
        ),
        ("revision", "INTEGER NOT NULL DEFAULT 0"),
        ("report_stale", "INTEGER NOT NULL DEFAULT 0"),
        ("report_edit", "INTEGER NOT NULL DEFAULT -1"),
        ("indexed_report", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !names.contains(name) {
            db.execute(
                &format!("ALTER TABLE analysis_history ADD COLUMN {name} {ty}"),
                [],
            )?;
        }
    }
    db.execute_batch("CREATE INDEX IF NOT EXISTS history_folder ON analysis_history(folder_id,id)")
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Edit {
    Change {
        index: usize,
        text: String,
        speaker: String,
        #[serde(default)]
        all: bool,
    },
    Text {
        text: String,
    },
    Undo,
    Restore,
    RestoreRaw,
}

// Expand grouped turns into individually addressable cues. Preserve untimed
// lines and gaps, and refuse a rewrite if the source cannot be aligned.
fn expanded(text: &str, cues: &[Cue], next: &[Cue]) -> Option<String> {
    let mut out = Vec::new();
    let mut i = 0;
    for line in text.lines() {
        let mut rest = line.trim();
        if let Some((_, body)) = rest.strip_prefix('[').and_then(|s| s.split_once("] ")) {
            if crate::export::has_legacy_timecodes(line) {
                rest = body;
                if let Some(label) = cues.get(i).and_then(Cue::label) {
                    rest = body
                        .strip_prefix(label)
                        .and_then(|s| s.strip_prefix(": "))
                        .unwrap_or(body);
                }
            }
        }
        let start = i;
        while let Some(cue) = cues.get(i) {
            let Some(tail) = rest.strip_prefix(cue.text.trim()) else {
                break;
            };
            if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
                break;
            }
            let new = &next[i];
            let t = new.start_ms / 1000;
            let name = new.label().map(|s| format!("{s}: ")).unwrap_or_default();
            out.push(format!(
                "[{:02}:{:02}:{:02}] {name}{}",
                t / 3600,
                t / 60 % 60,
                t % 60,
                new.text.trim()
            ));
            rest = tail.trim_start();
            i += 1;
            if rest.is_empty() {
                break;
            }
        }
        if i == start {
            out.push(line.to_owned())
        } else if !rest.is_empty() {
            out.push(rest.to_owned())
        }
    }
    (i == cues.len()).then(|| out.join("\n"))
}

impl Store {
    pub(crate) fn library(&self) -> Result<Value> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let mut prefs = one(
            &tx,
            "SELECT mcp,retain_audio FROM library_preferences WHERE id=1",
            [],
        )?
        .unwrap_or_default();
        prefs["folders"] = json!(rows(
            &tx,
            "SELECT id,name,shared FROM folders ORDER BY folded",
            []
        )?);
        prefs["args"] = json!(["--mcp", self.path]);
        prefs["command"] = json!(std::env::current_exe().ok());
        Ok(prefs)
    }
    pub(crate) fn folder(&self, id: Option<i64>, name: &str) -> Result<Option<i64>> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        let folded = name.to_lowercase();
        let id = if let Some(id) = id {
            if tx.execute(
                "UPDATE OR IGNORE folders SET name=?,folded=? WHERE id=?",
                params![name, folded, id],
            )? != 1
            {
                return Ok(None);
            }
            id
        } else {
            if tx.execute(
                "INSERT OR IGNORE INTO folders(name,folded) VALUES(?,?)",
                params![name, folded],
            )? != 1
            {
                return Ok(None);
            }
            tx.last_insert_rowid()
        };
        tx.commit()?;
        Ok(Some(id))
    }
    pub(crate) fn remove_folder(&self, id: i64) -> Result<bool> {
        Ok(self
            .connect()?
            .execute("DELETE FROM folders WHERE id=?", [id])?
            == 1)
    }
    pub(crate) fn move_meeting(&self, id: i64, folder: Option<i64>) -> Result<bool> {
        let n = self.connect()?.execute(
            "UPDATE analysis_history SET folder_id=?1 WHERE id=?2 AND
             (?1 IS NULL OR EXISTS(SELECT 1 FROM folders WHERE id=?1))",
            params![folder, id],
        )?;
        Ok(n == 1)
    }
    pub(crate) fn preferences(&self, mcp: bool, retain: bool, shared: Vec<i64>) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        tx.execute(
            "UPDATE library_preferences SET mcp=?,retain_audio=?",
            params![mcp, retain],
        )?;
        tx.execute("UPDATE folders SET shared=0", [])?;
        for id in shared {
            tx.execute("UPDATE folders SET shared=1 WHERE id=?", [id])?;
        }
        tx.commit()
    }
    pub(crate) fn retain_audio(&self) -> Result<bool> {
        self.connect()?
            .query_row("SELECT retain_audio FROM library_preferences", [], |r| {
                r.get(0)
            })
    }
    pub(crate) fn save_playback(&self, id: i64, mp3: Vec<u8>) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        let n=tx.execute(
            "INSERT INTO meeting_audio SELECT ?,? WHERE (SELECT retain_audio FROM library_preferences)=1",
            params![id,mp3])?;
        if n == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        tx.execute("UPDATE recording_drafts SET audio_copy_pending=0 WHERE history_id=? AND audio_copy_pending=1",[id])?;
        tx.commit()
    }
    pub(crate) fn pending_copy(&self, draft: &str) -> Result<Option<i64>> {
        self.connect()?.query_row("SELECT history_id FROM recording_drafts WHERE id=? AND state='completed' AND audio_copy_pending=1",[draft],|r|r.get(0)).optional()
    }
    pub(crate) fn save_pending_playback(&self, draft: &str, id: i64, mp3: Vec<u8>) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        if tx.execute("UPDATE recording_drafts SET audio_copy_pending=0 WHERE id=? AND history_id=? AND state='completed' AND audio_copy_pending=1",params![draft,id])?!=1 {return Ok(false);}
        tx.execute("INSERT INTO meeting_audio VALUES (?,?)", params![id, mp3])?;
        tx.execute(
            "INSERT OR IGNORE INTO draft_file_cleanup(id) VALUES (?)",
            [draft],
        )?;
        tx.commit()?;
        Ok(true)
    }
    pub(crate) fn playback(&self, id: i64) -> Result<Option<Vec<u8>>> {
        self.connect()?
            .query_row(
                "SELECT mp3 FROM meeting_audio WHERE analysis_id=?",
                [id],
                |r| r.get(0),
            )
            .optional()
    }
    pub(crate) fn edit(&self, id: i64, revision: i64, edit: Edit) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(Immediate)?;
        let text = tx
            .query_row(
                "SELECT transcription FROM analysis_history WHERE id=? AND revision=?
             AND report_status!='pending' AND transcription IS NOT NULL",
                params![id, revision],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        let Some(text) = text else { return Ok(false) };
        let before = Self::read_segments(&tx, id)?
            .into_iter()
            .map(|(_, c)| c)
            .collect::<Vec<_>>();
        if matches!(edit, Edit::RestoreRaw) {
            let raw: Option<(String, String)> = tx
                .query_row(
                    "SELECT transcription,cues FROM raw_transcripts WHERE analysis_id=?",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((raw_text, encoded)) = raw else {
                return Ok(false);
            };
            let Ok(raw_cues) = serde_json::from_str::<Vec<Cue>>(&encoded) else {
                return Ok(false);
            };
            if raw_cues.iter().any(|cue| !cue.valid()) {
                return Ok(false);
            }
            tx.execute("DELETE FROM transcript_edits WHERE analysis_id=?", [id])?;
            tx.execute(
                "DELETE FROM transcription_segments WHERE analysis_id=?",
                [id],
            )?;
            {
                let mut insert=tx.prepare("INSERT INTO transcription_segments(analysis_id,idx,start_ms,end_ms,speaker,channel,text) VALUES(?,?,?,?,?,?,?)")?;
                for (idx, cue) in raw_cues.iter().enumerate() {
                    insert.execute(params![
                        id,
                        idx as i64,
                        cue.start_ms,
                        cue.end_ms,
                        cue.speaker,
                        cue.channel,
                        cue.text
                    ])?;
                }
            }
            tx.execute("UPDATE analysis_history SET transcription=?,revision=revision+1,worker_token=NULL,cleanup_route=NULL,report_stale=(analysis_result!=''),report_edit=-2 WHERE id=?",params![raw_text,id])?;
            tx.execute(
                "UPDATE analysis_variants SET prompt_version=NULL WHERE analysis_id=?",
                [id],
            )?;
            tx.execute("DELETE FROM transcript_search WHERE analysis_id=?", [id])?;
            index_segments(&tx, id, &raw_cues)?;
            tx.commit()?;
            return Ok(true);
        }
        let mut cues = before.clone();
        let mut changed = HashSet::new();
        let updated = match edit {
            Edit::Change {
                index,
                text: new,
                speaker,
                all,
            } => {
                let Some(c) = before.get(index) else {
                    return Ok(false);
                };
                let old = c.label().unwrap_or("");
                let new = new.trim();
                let speaker = speaker.trim();
                if new.is_empty()
                    || new.len() > 65536
                    || new.contains(['\n', '\r', '\0'])
                    || speaker.chars().count() > 80
                    || speaker.contains([':', '\n', '\r', '\0'])
                    || (all && (old.is_empty() || speaker.is_empty()))
                {
                    return Ok(false);
                }
                for (i, cue) in cues.iter_mut().enumerate() {
                    if i == index && new != cue.text {
                        cue.text = new.into();
                        changed.insert(i);
                    }
                    if (i == index || (all && cue.label() == Some(old))) && speaker != old {
                        cue.speaker = (!speaker.is_empty()).then(|| speaker.into());
                        changed.insert(i);
                    }
                }
                if changed.is_empty() {
                    return Ok(true);
                }
                let Some(updated) = expanded(&text, &before, &cues) else {
                    return Ok(false);
                };
                let delta = changed.iter().map(|&i| (i, &before[i])).collect::<Vec<_>>();
                tx.execute(
                    "INSERT INTO transcript_edits VALUES(?,?,?,?)",
                    params![id, revision, text, json!(delta).to_string()],
                )?;
                updated
            }
            Edit::Text { text: replacement } => {
                if !cues.is_empty() || replacement.trim().is_empty() || replacement.contains('\0') {
                    return Ok(false);
                }
                let times = |value: &str| {
                    crate::export::legacy_cues(value)
                        .into_iter()
                        .map(|cue| cue.start_ms)
                        .collect::<Vec<_>>()
                };
                if times(&text) != times(&replacement) {
                    return Ok(false);
                }
                if text == replacement {
                    return Ok(true);
                }
                tx.execute(
                    "INSERT INTO transcript_edits VALUES(?,?,?,'[]')",
                    params![id, revision, text],
                )?;
                replacement
            }
            Edit::RestoreRaw => unreachable!(),
            Edit::Undo | Edit::Restore => {
                let mut stmt=tx.prepare("SELECT revision,original,changes FROM transcript_edits WHERE analysis_id=? ORDER BY revision DESC LIMIT ?")?;
                let mut past =
                    stmt.query(params![id, if matches!(edit, Edit::Undo) { 1 } else { -1 }])?;
                let mut restored = None;
                let mut last = 0;
                while let Some(row) = past.next()? {
                    last = row.get::<_, i64>(0)?;
                    restored = Some(row.get::<_, String>(1)?);
                    let Ok(delta) =
                        serde_json::from_str::<Vec<(usize, Cue)>>(&row.get::<_, String>(2)?)
                    else {
                        return Ok(false);
                    };
                    for (i, c) in delta {
                        let Some(slot) = cues.get_mut(i) else {
                            return Ok(false);
                        };
                        *slot = c;
                        changed.insert(i);
                    }
                }
                let Some(restored) = restored else {
                    return Ok(false);
                };
                tx.execute(
                    "DELETE FROM transcript_edits WHERE analysis_id=? AND revision>=?",
                    params![id, last],
                )?;
                restored
            }
        };
        for i in changed {
            let c = &cues[i];
            tx.execute(
                "UPDATE transcription_segments SET speaker=?,text=? WHERE analysis_id=? AND idx=?",
                params![c.speaker, c.text, id, i as i64],
            )?;
        }
        // The last remaining edit identifies the actual text after undo.
        // Revision itself is monotonic to fence stale edit dialogs.
        tx.execute(
            "UPDATE analysis_history SET transcription=?1,revision=revision+1,worker_token=NULL,
             report_stale=(analysis_result!='' AND report_edit!=COALESCE(
                (SELECT max(revision) FROM transcript_edits WHERE analysis_id=?2),-1))
             WHERE id=?2",
            params![updated, id],
        )?;
        tx.execute(
            "UPDATE analysis_variants SET prompt_version=NULL WHERE analysis_id=?",
            [id],
        )?;
        tx.execute("DELETE FROM transcript_search WHERE analysis_id=?", [id])?;
        index_segments(&tx, id, &cues)?;
        tx.commit()?;
        Ok(true)
    }
}

// Only link references when every numbered line corresponds to exactly one
// stored cue. Never infer positions from a truncated or partially timed text.
pub(crate) fn report_source(text: &str, cues: &[Cue]) -> Option<String> {
    if cues.is_empty() {
        return None;
    }
    let source = expanded(text, cues, cues)?;
    if text.lines().count() == cues.len()
        && text
            .lines()
            .zip(cues)
            .all(|(line, c)| line.trim() == c.text.trim())
    {
        return Some(text.to_owned());
    }
    (source.lines().count() == cues.len()).then_some(source)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (tempfile::TempDir, Store, i64) {
        let dir = tempfile::tempdir().unwrap();
        let db = Store::new(dir.path().join("history.db"));
        db.init().unwrap();
        let cues = vec![
            Cue {
                start_ms: 1400,
                end_ms: 1900,
                text: "Срок".into(),
                speaker: Some("Участник 1".into()),
                channel: None,
            },
            Cue {
                start_ms: 2030,
                end_ms: 2870,
                text: "пятница".into(),
                speaker: Some("Участник 1".into()),
                channel: None,
            },
        ];
        let id=db.save_analysis_with_segments(&json!({"transcription":"[00:00:01] Участник 1: Срок пятница","analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"Срок пятница [2]"}),&cues).unwrap();
        (dir, db, id)
    }

    #[test]
    fn late_variants_cannot_replace_results_after_an_edit() {
        let (_dir, db, id) = sample();
        let save = |revision, text: &str| {
            db.save_variant(
                id,
                "summary",
                revision,
                &json!({"content":text,"prompt_version":1}),
            )
            .unwrap()
        };
        assert!(save(0, "первая").is_some());
        let change = Edit::Change {
            index: 1,
            text: "среда".into(),
            speaker: "Анна".into(),
            all: false,
        };
        assert!(db.edit(id, 0, change).unwrap());
        assert!(db.get_variant(id, "summary", Some(1)).unwrap().is_none());
        assert!(save(1, "по старому отчёту").is_none());
        assert!(db.edit(id, 1, Edit::Undo).unwrap());
        assert!(save(2, "новая").is_some());
        assert!(save(0, "запоздавшая").is_none());
        assert_eq!(
            db.get_variant(id, "summary", Some(1)).unwrap().unwrap()["content"],
            "новая"
        );
    }

    #[test]
    fn folders_scope_search_and_delete_without_deleting_meetings() {
        let (_dir, db, id) = sample();
        let a = db.folder(None, "Проект").unwrap().unwrap();
        let b = db.folder(None, "План").unwrap().unwrap();
        assert_eq!(db.folder(None, "проЕкт").unwrap(), None);
        assert!(db.move_meeting(id, Some(a)).unwrap());
        assert_eq!(db.search_in("пят", 10, 0, Some(a)).unwrap().len(), 1);
        assert!(db
            .history_in(10, 0, Some("пятница"), false, Some(b), false)
            .unwrap()
            .is_empty());
        assert_eq!(db.folder(Some(a), "Релиз").unwrap(), Some(a));
        assert!(db.move_meeting(id, Some(b)).unwrap());
        assert!(db.search_in("пят", 10, 0, Some(a)).unwrap().is_empty());
        assert_eq!(
            db.history_in(10, 0, Some("пятница"), false, Some(b), false)
                .unwrap()
                .len(),
            1
        );
        let unfiled = || db.history_in(10, 0, None, false, None, true).unwrap();
        assert!(unfiled().is_empty());
        assert_eq!(db.get_history(10, 0, None, false).unwrap().len(), 1);
        assert!(db.remove_folder(b).unwrap());
        assert_eq!(unfiled().len(), 1);
        assert!(db.get_analysis(id).unwrap().unwrap()["folder_id"].is_null());
        assert!(!db.move_meeting(id, Some(b)).unwrap());
        assert_eq!(db.search_in("пят", 10, 0, None).unwrap().len(), 1);
    }

    #[test]
    fn older_records_keep_legacy_timestamps_and_can_be_restored() {
        let (_dir, db, id) = sample();
        let change = |text: &str| Edit::Text {
            text: text.to_owned(),
        };
        assert!(!db.edit(id, 0, change("Без таймкодов")).unwrap());
        let old = db
            .save_analysis(&json!({"analysis_type":"Arbitrary","length_mode":"Medium",
            "analysis_result":"","transcription":"[00:00:02] Проверить"}))
            .unwrap();
        assert!(!db.edit(old, 0, change("[00:00:03] Обновить")).unwrap());
        assert!(db.edit(old, 0, change("[00:00:02] Обновить")).unwrap());
        assert_eq!(db.search_in("обновить", 10, 0, None).unwrap().len(), 1);
        assert!(db.edit(old, 1, Edit::Undo).unwrap());
        assert_eq!(
            db.get_analysis(old).unwrap().unwrap()["transcription"],
            "[00:00:02] Проверить"
        );
    }

    #[test]
    fn editing_preserves_timing_gaps_and_original_and_fences_stale_reports() {
        let (_dir, db, id) = sample();
        let original = db.get_analysis(id).unwrap().unwrap()["transcription"]
            .as_str()
            .unwrap()
            .to_owned();
        let cues = db.get_segments(id).unwrap();
        assert_eq!(
            report_source(&original, &cues).unwrap().lines().nth(1),
            Some("[00:00:02] Участник 1: пятница")
        );
        let gap = format!("Введение\n{original}\nФинал");
        assert!(report_source(&gap, &cues).is_none());
        assert!(expanded(&gap, &cues, &cues)
            .unwrap()
            .ends_with("пятница\nФинал"));
        assert!(!db.retain_audio().unwrap());
        db.preferences(false, true, vec![]).unwrap();
        db.save_playback(id, vec![1, 2, 3]).unwrap();
        let change = |all| Edit::Change {
            index: 1,
            text: "среда".into(),
            speaker: if all { "Нина" } else { "Анна" }.into(),
            all,
        };
        assert!(db.edit(id, 0, change(true)).unwrap());
        assert!(!db.edit(id, 0, Edit::Undo).unwrap());
        let next = db.get_analysis(id).unwrap().unwrap();
        assert_eq!(next["report_stale"], 1);
        assert_eq!(next["playback"], 1);
        assert_eq!(next["edited"], 1);
        assert!(next["transcription"]
            .as_str()
            .unwrap()
            .contains("Нина: среда"));
        let hits = db.search_in("среда", 10, 0, None).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["segment_idx"], 1);
        assert_eq!(hits[0]["start_ms"], 2030);
        assert_eq!(db.get_segments(id).unwrap()[0].label(), Some("Нина"));
        assert!(db.search_in("пятница", 10, 0, None).unwrap().is_empty());
        assert!(db.begin_saved_report(id, "retry").unwrap().is_some());
        assert!(!db.edit(id, 1, change(false)).unwrap());
        db.fail_saved_report("retry", "timeout").unwrap();
        assert_eq!(
            db.get_analysis(id).unwrap().unwrap()["analysis_result"],
            "Срок пятница [2]"
        );
        assert!(db.edit(id, 1, change(false)).unwrap());
        let after = db.get_segments(id).unwrap();
        assert_eq!(after[0].label(), Some("Нина"));
        assert_eq!(after[1].label(), Some("Анна"));
        assert_eq!(after[1].end_ms, 2870);
        assert!(db.edit(id, 2, Edit::Undo).unwrap());
        assert_eq!(db.get_segments(id).unwrap()[1].label(), Some("Нина"));
        assert!(db.edit(id, 3, Edit::Restore).unwrap());
        assert_eq!(
            db.get_analysis(id).unwrap().unwrap()["transcription"],
            original
        );
        assert_eq!(db.get_analysis(id).unwrap().unwrap()["report_stale"], 0);
        assert_eq!(json!(db.get_segments(id).unwrap()), json!(cues));
        db.delete_analysis_if_idle(id).unwrap();
        assert!(db.playback(id).unwrap().is_none());
    }
}
