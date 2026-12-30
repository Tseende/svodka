mod drafts;
mod capture_parts;
pub(crate) mod mcp;
pub(crate) mod library;
mod lifecycle;
use crate::export::Cue;
use rusqlite::{
    params, params_from_iter,
    types::{Value as SqlValue, ValueRef},
    Connection, OptionalExtension,
};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, path::PathBuf};

/// Marks the search index as built. Bump when the indexed columns change so an
/// installed app rebuilds it once instead of serving a stale index.
const SEARCH_INDEX_VERSION: &str = "3";
const SEARCH_SNIPPET_TOKENS: i64 = 14;

const HISTORY: &[&str] = &[
    "timestamp",
    "analysis_type",
    "length_mode",
    "transcription",
    "analysis_result",
    "model_used",
    "original_filename",
    "transcription_requested_mode",
    "transcription_partial",
    "transcription_used_mode",
    "transcription_engine",
    "transcription_elapsed_seconds",
    "transcription_cost_usd",
    "transcription_fallback_reason",
    "analysis_model_requested",
    "analysis_model_used",
    "analysis_model_fallback_reason",
    "speaker_attribution",
    "diarization_status",
    "diarization_failure_reason",
    "diarization_model",
    "diarization_speakers",
    "diarization_elapsed_seconds",
    "diarization_backend",
    "gigaam_backend",
    "transcription_models_used",
    "report_word_count",
    "report_was_compressed",
    "report_was_truncated",
    "title",
    "analysis_type_label",
    "source_kind",
    "report_status",
    "report_error_code",
    "report_error_message",
    "report_route",
    "cleanup_route",
    "transcript_warnings",
    "capture_partial",
];

pub(crate) fn is_v4_template(id: i64) -> bool {
    (-12..=-3).contains(&id)
}

#[derive(Clone)]
pub struct Store {
    path: PathBuf,
}
impl Store {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
    fn connect(&self) -> rusqlite::Result<Connection> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        }
        let conn = Connection::open(&self.path)?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")?;
        conn.create_scalar_function(
            "py_lower",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                Ok(ctx
                    .get::<Option<String>>(0)?
                    .unwrap_or_default()
                    .to_lowercase())
            },
        )?;
        Ok(conn)
    }
    pub fn init(&self) -> rusqlite::Result<()> {
        let mut conn = self.connect()?;
        let conn = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS analysis_history (id INTEGER PRIMARY KEY AUTOINCREMENT, timestamp TEXT NOT NULL, analysis_type TEXT NOT NULL, length_mode TEXT NOT NULL, transcription TEXT, analysis_result TEXT NOT NULL, model_used TEXT, original_filename TEXT);
        CREATE TABLE IF NOT EXISTS analysis_variants (id INTEGER PRIMARY KEY AUTOINCREMENT, analysis_id INTEGER NOT NULL, variant_type TEXT NOT NULL, content TEXT NOT NULL, model_requested TEXT, model_used TEXT, fallback_reason TEXT, created_at TEXT NOT NULL, prompt_version INTEGER, UNIQUE(analysis_id, variant_type), FOREIGN KEY(analysis_id) REFERENCES analysis_history(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS transcription_segments (analysis_id INTEGER NOT NULL REFERENCES analysis_history(id) ON DELETE CASCADE, idx INTEGER NOT NULL, start_ms INTEGER NOT NULL CHECK(start_ms >= 0), end_ms INTEGER NOT NULL CHECK(end_ms > start_ms), speaker TEXT, channel INTEGER, text TEXT NOT NULL, PRIMARY KEY (analysis_id, idx)) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS analysis_chat (id INTEGER PRIMARY KEY AUTOINCREMENT, analysis_id INTEGER NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL, model_used TEXT, created_at TEXT NOT NULL, FOREIGN KEY(analysis_id) REFERENCES analysis_history(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS report_templates (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, prompt TEXT NOT NULL);")?;
        drafts::schema(&conn)?;
        library::schema(&conn)?;
        let existing = columns(&conn, "analysis_history")?;
        for name in &HISTORY[7..] {
            if !existing.contains(*name) {
                let ty = match *name {
                    "transcription_elapsed_seconds"
                    | "transcription_cost_usd"
                    | "diarization_elapsed_seconds" => "REAL",
                    "report_word_count"
                    | "report_was_compressed"
                    | "report_was_truncated"
                    | "capture_partial"
                    | "transcription_partial"
                    | "diarization_speakers" => "INTEGER",
                    _ => "TEXT",
                };
                conn.execute(
                    &format!("ALTER TABLE analysis_history ADD COLUMN {name} {ty}"),
                    [],
                )?;
            }
        }
        conn.execute("UPDATE analysis_history SET report_status=CASE WHEN trim(COALESCE(analysis_result,''))='' THEN 'not_requested' ELSE 'ready' END WHERE report_status IS NULL", [])?;
        // Internal fencing tokens are not accepted through public history forms.
        if !columns(&conn, "analysis_history")?.contains("worker_token") {
            conn.execute(
                "ALTER TABLE analysis_history ADD COLUMN worker_token TEXT",
                [],
            )?;
            conn.execute("CREATE INDEX IF NOT EXISTS idx_history_worker_token ON analysis_history(worker_token) WHERE worker_token IS NOT NULL", [])?;
        }
        for table in ["analysis_variants", "analysis_chat"] {
            if !columns(&conn, table)?.contains("text_route") {
                conn.execute(
                    &format!("ALTER TABLE {table} ADD COLUMN text_route TEXT"),
                    [],
                )?;
            }
        }
        if !columns(&conn, "analysis_variants")?.contains("prompt_version") {
            conn.execute(
                "ALTER TABLE analysis_variants ADD COLUMN prompt_version INTEGER",
                [],
            )?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS search_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;",
        )?;
        if conn.execute(
            "INSERT OR IGNORE INTO search_meta(key,value) VALUES ('default_report_templates','1')",
            [],
        )? == 1
        {
            conn.execute(
                "INSERT OR IGNORE INTO report_templates(id,name,prompt) VALUES (-2,?,?),(-1,?,?)",
                params![
                    "Произвольный",
                    crate::providers::ARBITRARY,
                    "Встреча один на один",
                    crate::providers::ONE_ON_ONE
                ],
            )?;
        }
        if conn.execute(
            "INSERT OR IGNORE INTO search_meta(key,value) VALUES ('report_templates_v4','1')",
            [],
        )? == 1
        {
            conn.execute_batch(include_str!("store/report_templates_v4.sql"))?;
        }
        let version: Option<String> = conn
            .query_row(
                "SELECT value FROM search_meta WHERE key='index_version'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if version.as_deref() != Some(SEARCH_INDEX_VERSION) {
            conn.execute_batch(
                "DROP TABLE IF EXISTS transcript_search;
                 CREATE VIRTUAL TABLE transcript_search USING fts5(
                    analysis_id UNINDEXED, start_ms UNINDEXED, speaker UNINDEXED, body,
                    segment_idx UNINDEXED, tokenize='unicode61 remove_diacritics 2');",
            )?;
            rebuild_search_index(&conn)?;
            conn.execute(
                "INSERT INTO search_meta (key,value) VALUES ('index_version',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [SEARCH_INDEX_VERSION],
            )?;
        }
        let has_history_index: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='history_search')",
            [],
            |row| row.get(0),
        )?;
        if !has_history_index {
            conn.execute_batch(
                "CREATE VIEW history_search_content AS
                   SELECT id AS rowid, py_lower(coalesce(title,'') || char(10) ||
                       coalesce(original_filename,'') || char(10) ||
                       coalesce(nullif(analysis_result,''),transcription,'')) AS body
                   FROM analysis_history;
                 CREATE VIRTUAL TABLE history_search USING fts5(
                   body, content='history_search_content', tokenize='trigram case_sensitive 1');
                 CREATE TRIGGER history_search_insert AFTER INSERT ON analysis_history BEGIN
                   INSERT INTO history_search(rowid,body)
                   SELECT rowid,body FROM history_search_content WHERE rowid=new.id;
                 END;
                 CREATE TRIGGER history_search_delete BEFORE DELETE ON analysis_history BEGIN
                   INSERT INTO history_search(history_search,rowid,body)
                   SELECT 'delete',rowid,body FROM history_search_content WHERE rowid=old.id;
                 END;
                 CREATE TRIGGER history_search_before_update
                 BEFORE UPDATE OF title,original_filename,analysis_result,transcription ON analysis_history BEGIN
                   INSERT INTO history_search(history_search,rowid,body)
                   SELECT 'delete',rowid,body FROM history_search_content WHERE rowid=old.id;
                 END;
                 CREATE TRIGGER history_search_after_update
                 AFTER UPDATE OF title,original_filename,analysis_result,transcription ON analysis_history BEGIN
                   INSERT INTO history_search(rowid,body)
                   SELECT rowid,body FROM history_search_content WHERE rowid=new.id;
                 END;
                 INSERT INTO history_search(history_search) VALUES ('rebuild');",
            )?;
        }
        conn.commit()
    }
    /// Searches every transcript, including records saved before segments existed.
    /// Matches on word prefixes: «рели» finds «релиз», and a match inside a segment
    /// returns that segment's timecode so the UI can jump to the phrase.
    #[cfg(test)]
    pub fn search_transcripts(
        &self,
        query: &str,
        limit: i64,
        offset: i64,
    ) -> rusqlite::Result<Vec<Value>> {
        self.search_in(query, limit, offset, None)
    }
    pub fn search_in(
        &self,
        query: &str,
        limit: i64,
        offset: i64,
        folder: Option<i64>,
    ) -> rusqlite::Result<Vec<Value>> {
        let Some(match_query) = search_match_query(query) else {
            return Ok(Vec::new());
        };
        let conn = self.connect()?;
        rows(
            &conn,
            "SELECT s.analysis_id, s.start_ms, s.speaker, s.segment_idx,
                    snippet(transcript_search, 3, '<mark>', '</mark>', '…', ?2) AS snippet,
                    h.title, h.original_filename, h.timestamp, h.analysis_type, h.length_mode,
                    substr(coalesce(nullif(h.analysis_result,''),h.transcription),1,200) AS preview,
                    h.analysis_result='' AS transcription_only, h.model_used
             FROM transcript_search s
             JOIN analysis_history h ON h.id = s.analysis_id
             WHERE transcript_search MATCH ?1 AND (?5 IS NULL OR h.folder_id=?5)
             ORDER BY s.analysis_id DESC, bm25(transcript_search), s.start_ms, s.segment_idx
             LIMIT ?3 OFFSET ?4",
            params![match_query, SEARCH_SNIPPET_TOKENS, limit, offset, folder],
        )
    }
    #[cfg(test)]
    pub fn get_history(
        &self,
        limit: i64,
        offset: i64,
        query: Option<&str>,
        oldest: bool,
    ) -> rusqlite::Result<Vec<Value>> {
        self.history_in(limit, offset, query, oldest, None, false)
    }
    pub fn history_in(
        &self,
        limit: i64,
        offset: i64,
        query: Option<&str>,
        oldest: bool,
        folder: Option<i64>,
        unfiled: bool,
    ) -> rusqlite::Result<Vec<Value>> {
        let conn = self.connect()?;
        let order = if oldest { "ASC" } else { "DESC" };
        let needle = query.unwrap_or("").trim().to_lowercase();
        let (filter, needle) = if needle.is_empty() {
            ("?1 = ''", needle)
        } else if needle.chars().nth(2).is_some() && !needle.contains('\0') {
            (
                "id IN (SELECT rowid FROM history_search WHERE history_search MATCH ?1)",
                format!("\"{}\"", needle.replace('"', "\"\"")),
            )
        } else {
            // Trigrams cannot match fewer than three characters.
            (
                "id IN (SELECT rowid FROM history_search_content WHERE instr(body,?1)>0)",
                needle,
            )
        };
        rows(&conn, &format!("SELECT id,timestamp,analysis_type,analysis_type_label,length_mode,title,substr(coalesce(nullif(analysis_result,''),transcription),1,200) AS preview,analysis_result='' AS transcription_only,model_used,original_filename,transcription_requested_mode,transcription_partial,transcription_used_mode,transcription_engine,transcription_elapsed_seconds,transcription_cost_usd,transcription_fallback_reason,analysis_model_requested,analysis_model_used,analysis_model_fallback_reason,speaker_attribution,diarization_status,diarization_failure_reason,diarization_model,diarization_speakers,diarization_elapsed_seconds,diarization_backend,gigaam_backend,transcription_models_used,report_word_count,report_was_compressed,report_was_truncated,report_status,report_error_code,report_error_message,report_route,cleanup_route,capture_partial,folder_id FROM analysis_history WHERE {filter} AND (?4 IS NULL OR folder_id=?4) AND (NOT ?5 OR folder_id IS NULL) ORDER BY id {order} LIMIT ?2 OFFSET ?3"), params![needle,limit,offset,folder,unfiled])
    }
    pub fn get_analysis(&self, id: i64) -> rusqlite::Result<Option<Value>> {
        one(
            &self.connect()?,
            "SELECT *, (SELECT count(*) FROM transcription_segments WHERE analysis_id=?1) AS source_count, EXISTS(SELECT 1 FROM transcript_edits WHERE analysis_id=?1) AS edited, EXISTS(SELECT 1 FROM raw_transcripts WHERE analysis_id=?1) AS raw_available, EXISTS(SELECT 1 FROM meeting_audio WHERE analysis_id=?1) AS playback FROM analysis_history WHERE id=?1",
            params![id],
        )
    }
    #[cfg(test)]
    pub fn save_analysis(&self, data: &Value) -> rusqlite::Result<i64> {
        self.save_analysis_with_segments(data, &[])
    }
    pub fn save_analysis_with_segments(
        &self,
        data: &Value,
        segments: &[Cue],
    ) -> rusqlite::Result<i64> {
        let mut connection = self.connect()?;
        let conn = connection.transaction()?;
        let id = Self::insert_transcript(&conn, data, segments)?;
        conn.commit()?;
        Ok(id)
    }
    fn insert_transcript(
        conn: &Connection,
        data: &Value,
        segments: &[Cue],
    ) -> rusqlite::Result<i64> {
        let fields: Vec<&str> = HISTORY.iter().copied().filter(|c| *c != "title").collect();
        let timestamp = now(conn)?;
        let values: Vec<SqlValue> = fields
            .iter()
            .map(|c| match *c {
                "report_status" => SqlValue::Text(
                    if data["analysis_result"]
                        .as_str()
                        .unwrap_or("")
                        .trim()
                        .is_empty()
                    {
                        "not_requested"
                    } else {
                        "ready"
                    }
                    .into(),
                ),
                "report_error_code" | "report_error_message" | "cleanup_route" => SqlValue::Null,
                "timestamp" => SqlValue::Text(timestamp.clone()),
                "report_was_compressed" | "report_was_truncated" => SqlValue::Integer(
                    data.get(*c)
                        .and_then(Value::as_bool)
                        .map(i64::from)
                        .or_else(|| data.get(*c).and_then(Value::as_i64))
                        .unwrap_or(0),
                ),
                _ => sql_value(data.get(*c).unwrap_or(&Value::Null)),
            })
            .collect();
        conn.execute(
            &format!(
                "INSERT INTO analysis_history ({}) VALUES ({})",
                fields.join(","),
                placeholders(fields.len())
            ),
            params_from_iter(values),
        )?;
        let id = conn.last_insert_rowid();
        if let Some(folder) = data["folder_id"]
            .as_i64()
            .or_else(|| data["folder_id"].as_str()?.parse().ok())
        {
            conn.execute("UPDATE analysis_history SET folder_id=(SELECT id FROM folders WHERE id=?) WHERE id=?",params![folder,id])?;
        }
        {
            let mut insert = conn.prepare("INSERT INTO transcription_segments (analysis_id,idx,start_ms,end_ms,speaker,channel,text) VALUES (?,?,?,?,?,?,?)")?;
            for (idx, segment) in (0_i64..).zip(segments) {
                insert.execute(params![
                    id,
                    idx,
                    segment.start_ms,
                    segment.end_ms,
                    segment.speaker,
                    segment.channel,
                    segment.text
                ])?;
            }
        }
        index_segments(conn, id, segments)?;
        Ok(id)
    }
    pub fn attach_report(&self, id: i64, data: &Value) -> rusqlite::Result<bool> {
        let conn = self.connect()?;
        let updated = conn.execute(
            "UPDATE analysis_history SET report_status='ready', report_error_message=NULL, report_error_code=NULL,
                report_edit=COALESCE((SELECT max(revision) FROM transcript_edits WHERE analysis_id=?12),-1),
                report_stale=0,analysis_result=?1, analysis_type=?2, length_mode=?3,
                model_used=?4, analysis_type_label=?5, analysis_model_requested=?6,
                analysis_model_used=?7, analysis_model_fallback_reason=?8,
                report_word_count=?9, report_was_compressed=?10, report_was_truncated=?11, report_route=?13
             WHERE id=?12 AND COALESCE(report_status,'not_requested')!='pending' AND analysis_result='' AND length(trim(transcription))>0",
            params![
                sql_value(&data["analysis_result"]), sql_value(&data["analysis_type"]),
                sql_value(&data["length_mode"]), sql_value(&data["model_used"]),
                sql_value(&data["analysis_type_label"]), sql_value(&data["analysis_model_requested"]),
                sql_value(&data["analysis_model_used"]), sql_value(&data["analysis_model_fallback_reason"]),
                sql_value(&data["report_word_count"]),
                data["report_was_compressed"].as_bool().unwrap_or(false),
                data["report_was_truncated"].as_bool().unwrap_or(false), id, sql_value(&data["report_route"]),
            ],
        )?;
        Ok(updated == 1)
    }
    pub fn get_segments(&self, id: i64) -> rusqlite::Result<Vec<Cue>> {
        Ok(self
            .get_indexed_segments(id)?
            .into_iter()
            .map(|(_, cue)| cue)
            .collect())
    }
    pub fn get_indexed_segments(&self, id: i64) -> rusqlite::Result<Vec<(i64, Cue)>> {
        Self::read_segments(&self.connect()?, id)
    }
    fn read_segments(conn: &Connection, id: i64) -> rusqlite::Result<Vec<(i64, Cue)>> {
        let mut stmt = conn.prepare("SELECT start_ms,end_ms,speaker,channel,text,idx FROM transcription_segments WHERE analysis_id=? ORDER BY idx")?;
        let segments = stmt
            .query_map([id], |row| {
                Ok((
                    row.get(5)?,
                    Cue {
                        start_ms: row.get(0)?,
                        end_ms: row.get(1)?,
                        speaker: row.get(2)?,
                        channel: row.get(3)?,
                        text: row.get(4)?,
                    },
                ))
            })?
            .collect();
        segments
    }
    pub fn has_segments(&self, id: i64) -> rusqlite::Result<bool> {
        self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM transcription_segments WHERE analysis_id=?)",
            [id],
            |row| row.get(0),
        )
    }
    pub fn rename_analysis(
        &self,
        id: i64,
        title: Option<&str>,
    ) -> rusqlite::Result<Option<String>> {
        let cleaned: String = title
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(200)
            .collect();
        let cleaned = if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        };
        if self.connect()?.execute(
            "UPDATE analysis_history SET title=? WHERE id=?",
            params![cleaned, id],
        )? == 0
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(cleaned)
    }
    #[cfg(test)]
    pub fn delete_analysis(&self, id: i64) -> rusqlite::Result<bool> {
        self.delete_analysis_if_idle(id)?.ok_or_else(|| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("An active attempt is using the underlying recording".into()),
            )
        })
    }
    /// None means an active retry still owns the linked recording.
    pub(crate) fn delete_analysis_if_idle(&self, id: i64) -> rusqlite::Result<Option<bool>> {
        let mut connection = self.connect()?;
        let conn =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // The history FK trigger removes the linked draft and queues removal of its WAV.
        // Do not let history deletion bypass the active-attempt guard on draft deletion.
        let active: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM recording_drafts WHERE history_id=? AND state='transcribing')",
            [id],
            |r| r.get(0),
        )?;
        if active {
            return Ok(None);
        }
        let deleted = conn.execute("DELETE FROM analysis_history WHERE id=?", params![id])? > 0;
        // FTS5 rows carry no foreign key, so the cascade cannot reach them.
        conn.execute(
            "DELETE FROM transcript_search WHERE analysis_id=?",
            params![id],
        )?;
        conn.commit()?;
        self.drain_draft_cleanup()?;
        Ok(Some(deleted))
    }
    pub fn list_templates(&self) -> rusqlite::Result<Vec<Value>> {
        rows(
            &self.connect()?,
            "SELECT * FROM report_templates ORDER BY CASE WHEN id IN (-2,-1) THEN 0 ELSE 1 END, id",
            [],
        )
    }
    pub fn get_template(&self, id: i64) -> rusqlite::Result<Option<Value>> {
        one(
            &self.connect()?,
            "SELECT * FROM report_templates WHERE id=?",
            params![id],
        )
    }
    pub fn save_template(
        &self,
        name: &str,
        prompt: &str,
        id: Option<i64>,
    ) -> rusqlite::Result<Value> {
        let conn = self.connect()?;
        let id = if let Some(id) = id {
            if conn.execute(
                "UPDATE report_templates SET name=?,prompt=? WHERE id=?",
                params![name, prompt, id],
            )? == 0
            {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            id
        } else {
            conn.execute(
                "INSERT INTO report_templates(name,prompt) VALUES (?,?)",
                params![name, prompt],
            )?;
            conn.last_insert_rowid()
        };
        Ok(json!({"id":id,"name":name,"prompt":prompt}))
    }
    pub fn delete_template(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self
            .connect()?
            .execute("DELETE FROM report_templates WHERE id=?", params![id])?
            > 0)
    }
    pub fn get_chat_history(&self, id: i64, limit: i64) -> rusqlite::Result<Vec<Value>> {
        let mut r=rows(&self.connect()?,"SELECT role,content,model_used,created_at,text_route FROM analysis_chat WHERE analysis_id=? ORDER BY id DESC LIMIT ?",params![id,limit])?;
        r.reverse();
        Ok(r)
    }
    #[cfg(test)]
    pub fn save_chat_exchange(
        &self,
        id: i64,
        question: &str,
        reply: &str,
        model: &str,
    ) -> rusqlite::Result<bool> {
        self.save_chat_with_route(id, question, reply, model, None)
    }
    pub fn save_chat_with_route(
        &self,
        id: i64,
        question: &str,
        reply: &str,
        model: &str,
        route: Option<&str>,
    ) -> rusqlite::Result<bool> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let time = now(&tx)?;
        let n=tx.execute("INSERT INTO analysis_chat(analysis_id,role,content,model_used,created_at) SELECT id,'user',?,NULL,? FROM analysis_history WHERE id=?",params![question,time,id])?;
        if n == 0 {
            return Ok(false);
        }
        tx.execute("INSERT INTO analysis_chat(analysis_id,role,content,model_used,created_at,text_route) VALUES (?,'assistant',?,?,?,?)",params![id,reply,model,time,route])?;
        tx.commit()?;
        Ok(true)
    }
    pub fn get_variant(
        &self,
        id: i64,
        kind: &str,
        version: Option<i64>,
    ) -> rusqlite::Result<Option<Value>> {
        let row = one(
            &self.connect()?,
            "SELECT v.* FROM analysis_variants v JOIN analysis_history h ON h.id=v.analysis_id
             WHERE v.analysis_id=? AND v.variant_type=? AND h.report_stale=0 AND h.analysis_result!=''",
            params![id, kind],
        )?;
        Ok(row.filter(|v| {
            version.is_none() || v.get("prompt_version").and_then(Value::as_i64) == version
        }))
    }
    pub fn save_variant(
        &self,
        id: i64,
        kind: &str,
        revision: i64,
        data: &Value,
    ) -> rusqlite::Result<Option<Value>> {
        let mut connection = self.connect()?;
        let conn =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // The transcript can change while the provider is generating a variant.
        let current: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM analysis_history WHERE id=? AND revision=?
             AND report_stale=0 AND analysis_result!='')",
            params![id, revision],
            |r| r.get(0),
        )?;
        if !current {
            return Ok(None);
        }
        conn.execute("INSERT INTO analysis_variants(analysis_id,variant_type,content,model_requested,model_used,fallback_reason,created_at,prompt_version,text_route) VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT(analysis_id,variant_type) DO UPDATE SET content=excluded.content,model_requested=excluded.model_requested,model_used=excluded.model_used,fallback_reason=excluded.fallback_reason,created_at=excluded.created_at,prompt_version=excluded.prompt_version,text_route=excluded.text_route",params![id,kind,sql_value(&data["content"]),sql_value(&data["model_requested"]),sql_value(&data["model_used"]),sql_value(&data["fallback_reason"]),now(&conn)?,sql_value(&data["prompt_version"]),sql_value(&data["text_route"])])?;
        let row = one(
            &conn,
            "SELECT * FROM analysis_variants WHERE analysis_id=? AND variant_type=?",
            params![id, kind],
        )?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        conn.commit()?;
        Ok(Some(row))
    }
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// Indexes one record: one row per segment so a hit can carry its timecode, plus
/// the plain transcript for records saved before segments existed.
fn index_segments(conn: &Connection, id: i64, segments: &[Cue]) -> rusqlite::Result<()> {
    let mut insert = conn.prepare(
        "INSERT INTO transcript_search (analysis_id,start_ms,speaker,body,segment_idx) VALUES (?,?,?,?,?)",
    )?;
    for (idx, segment) in segments.iter().enumerate() {
        if segment.valid() {
            insert.execute(params![
                id,
                segment.start_ms,
                segment.speaker,
                segment.text,
                idx as i64
            ])?;
        }
    }
    index_untimed_text(conn, id, segments.iter().map(|cue| cue.text.as_str()))
}

// A displayed turn may contain several cues. Only index gaps between ordered
// cues, so timed matches stay unique and keep their original navigation target.
fn index_untimed_text<'a>(
    conn: &Connection,
    id: i64,
    mut texts: impl Iterator<Item = &'a str>,
) -> rusqlite::Result<()> {
    let Some(transcript) = conn.query_row(
        "SELECT transcription FROM analysis_history WHERE id=?",
        [id],
        |row| row.get::<_, Option<String>>(0),
    )?
    else {
        return Ok(());
    };
    let mut insert =
        conn.prepare_cached("INSERT INTO transcript_search (analysis_id,body) VALUES (?,?)")?;
    let mut gap = |text: &str| -> rusqlite::Result<()> {
        if !text.trim().is_empty() {
            insert.execute(params![id, text.trim()])?;
        }
        Ok(())
    };
    let Some(first) = texts.next() else {
        return gap(&transcript);
    };
    let speech = transcript
        .lines()
        .map(crate::export::turn_text)
        .collect::<Vec<_>>()
        .join("\n");
    let mut remaining = speech.as_str();
    for cue in std::iter::once(first).chain(texts) {
        // The renderer joins cues with whitespace. A short reply like "да"
        // must not consume the middle of an earlier untimed word like "задача".
        let cue = cue.trim();
        let boundary = remaining.match_indices(cue).find(|(pos, _)| {
            (*pos == 0 || remaining[..*pos].ends_with(char::is_whitespace))
                && (pos + cue.len() == remaining.len()
                    || remaining[pos + cue.len()..].starts_with(char::is_whitespace))
        });
        if let Some((pos, _)) = boundary {
            gap(&remaining[..pos])?;
            remaining = &remaining[pos + cue.len()..];
        }
    }
    gap(remaining)
}

fn rebuild_search_index(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM transcript_search", [])?;
    conn.execute(
        "INSERT INTO transcript_search (analysis_id,start_ms,speaker,body,segment_idx)
         SELECT analysis_id,start_ms,speaker,text,idx FROM transcription_segments
         WHERE length(trim(text)) > 0",
        [],
    )?;
    let mut records =
        conn.prepare("SELECT id FROM analysis_history WHERE transcription IS NOT NULL")?;
    let mut cues =
        conn.prepare("SELECT text FROM transcription_segments WHERE analysis_id=? ORDER BY idx")?;
    for id in records.query_map([], |row| row.get::<_, i64>(0))? {
        let id = id?;
        let texts = cues
            .query_map([id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        index_untimed_text(conn, id, texts.iter().map(String::as_str))?;
    }
    Ok(())
}

/// Turns user input into a safe FTS5 prefix query. Every word is quoted, so FTS5
/// operators (`NOT`, `AND`, `*`, `"`) in the input are searched as text instead of
/// being parsed, and an empty or punctuation-only query returns `None` rather than
/// a syntax error.
fn search_match_query(query: &str) -> Option<String> {
    let mut terms = Vec::new();
    for word in query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(32)
    {
        let word: String = word.chars().take(64).collect();
        terms.push(format!("\"{word}\"*"));
    }
    if terms.is_empty() {
        return None;
    }
    Some(terms.join(" AND "))
}
fn columns(conn: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let result = stmt.query_map([], |r| r.get(1))?.collect();
    result
}
fn now(conn: &Connection) -> rusqlite::Result<String> {
    conn.query_row("SELECT datetime('now','localtime')", [], |r| r.get(0))
}
fn sql_value(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .map(SqlValue::Integer)
            .or_else(|| n.as_f64().map(SqlValue::Real))
            .unwrap_or(SqlValue::Null),
        Value::String(s) => SqlValue::Text(s.clone()),
        _ => SqlValue::Text(v.to_string()),
    }
}
fn rows<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let mapped = stmt.query_map(params, |row| {
        let mut object = Map::new();
        for (i, name) in names.iter().enumerate() {
            let value = match row.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(n) => json!(n),
                ValueRef::Text(s) => json!(String::from_utf8_lossy(s)),
                ValueRef::Blob(b) => json!(String::from_utf8_lossy(b)),
            };
            object.insert(name.clone(), value);
        }
        Ok(Value::Object(object))
    })?;
    mapped.collect()
}
fn one<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> rusqlite::Result<Option<Value>> {
    Ok(rows(conn, sql, params)?.into_iter().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_v4_templates_once_and_preserves_existing_rows() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("history.db"));
        store.init().unwrap();
        let count = || {
            store
                .list_templates()
                .unwrap()
                .iter()
                .filter(|row| row["id"].as_i64().is_some_and(is_v4_template))
                .count()
        };
        assert_eq!(count(), 10);

        let old_default = store
            .save_template("Мой вариант", "Пользовательские инструкции", Some(-12))
            .unwrap();
        let custom = store
            .save_template("Короткая еженедельная 1:1", "Мой собственный шаблон", None)
            .unwrap();
        let conn = store.connect().unwrap();
        conn.execute(
            "DELETE FROM report_templates WHERE id BETWEEN -11 AND -3",
            [],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM search_meta WHERE key='report_templates_v4'",
            [],
        )
        .unwrap();
        drop(conn);

        store.init().unwrap();
        assert_eq!(count(), 10);
        assert_eq!(store.get_template(-12).unwrap(), Some(old_default));
        assert_eq!(
            store.get_template(custom["id"].as_i64().unwrap()).unwrap(),
            Some(custom)
        );
        store.delete_template(-11).unwrap();
        store.init().unwrap();
        assert_eq!(count(), 9);
    }

    fn test_store(label: &str) -> (Store, PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "openspeek-store-{label}-{}-{}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = Store::new(&path);
        store.init().unwrap();
        (store, path)
    }
    #[test]
    fn history_search_variants_and_cascade() {
        let (store, path) = test_store("history");
        let id=store.save_analysis(&json!({"analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"Итоги встречи"})).unwrap();
        assert_eq!(
            store
                .rename_analysis(id, Some("  Встреча   с Ивановым "))
                .unwrap()
                .as_deref(),
            Some("Встреча с Ивановым")
        );
        assert_eq!(store.get_history(50, 0, Some("ИВАНОВ"), false).unwrap().len(), 1);
        assert_eq!(
            store
                .get_history(50, 0, Some("ИТОГИ ВСТРЕЧИ"), false)
                .unwrap()
                .len(),
            1
        );
        store
            .save_variant(
                id,
                "summary",
                0,
                &json!({"content":"one","prompt_version":1}),
            )
            .unwrap();
        store
            .save_variant(
                id,
                "summary",
                0,
                &json!({"content":"two","prompt_version":2}),
            )
            .unwrap();
        assert!(store.get_variant(id, "summary", Some(1)).unwrap().is_none());
        assert_eq!(
            store.get_variant(id, "summary", Some(2)).unwrap().unwrap()["content"],
            "two"
        );
        assert!(store
            .save_chat_exchange(id, "question", "answer", "model")
            .unwrap());
        assert!(store.delete_analysis(id).unwrap());
        assert!(store.get_chat_history(id, 50).unwrap().is_empty());
        assert!(store.get_variant(id, "summary", None).unwrap().is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn history_substring_index_tracks_titles_and_deletions() {
        let (store, path) = test_store("history-substrings");
        let id = store
            .save_analysis_with_segments(
                &json!({
                    "analysis_type":"Arbitrary", "length_mode":"Medium",
                    "analysis_result":"Отчёт про выпуск «Сводки» и \"Пробу\"",
                    "original_filename":"weekly.wav"
                }),
                &[],
            )
            .unwrap();
        let find = |q| store.get_history(20, 0, Some(q), false).unwrap();
        assert_eq!(find("ВОДКИ")[0]["id"], id);
        assert_eq!(find("\"ПРОБУ\"").len(), 1);
        assert_eq!(find("ав").len(), 0);
        assert_eq!(find("ый").len(), 0);

        store
            .rename_analysis(id, Some("Мой новый заголовок"))
            .unwrap();
        assert_eq!(find("НОВЫЙ").len(), 1);
        assert_eq!(find("ый").len(), 1);
        store.rename_analysis(id, None).unwrap();
        assert!(find("НОВЫЙ").is_empty());
        store.delete_analysis(id).unwrap();
        assert!(find("weekly").is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn search_finds_segments_with_timecodes_and_legacy_transcripts() {
        let (store, path) = test_store("search");
        let id = store
            .save_analysis_with_segments(
                &json!({
                    "analysis_type":"Arbitrary","length_mode":"Medium",
                    "analysis_result":"Отчёт без этого слова",
                    "transcription":"[00:00:01] Обсудили релиз\n[00:02:05] Переносим на пятницу",
                    "original_filename":"sync.wav"
                }),
                &[
                    Cue {
                        start_ms: 1_000,
                        end_ms: 4_000,
                        speaker: Some("Микрофон".into()),
                        channel: Some(0),
                        text: "Обсудили релиз".into(),
                    },
                    Cue {
                        start_ms: 125_000,
                        end_ms: 130_000,
                        speaker: Some("Собеседник 1".into()),
                        channel: Some(1),
                        text: "Переносим на пятницу".into(),
                    },
                ],
            )
            .unwrap();
        let legacy = store
            .save_analysis(&json!({
                "analysis_type":"Arbitrary","length_mode":"Medium",
                "analysis_result":"Отчёт",
                "transcription":"[00:00:05] Участник 1: договор подписан Ивановым",
                "original_filename":"legacy.wav"
            }))
            .unwrap();

        // Sorting is applied before pagination, including for filtered history.
        for query in [None, Some("Отчёт")] {
            assert_eq!(store.get_history(1, 0, query, false).unwrap()[0]["id"], legacy);
            assert_eq!(store.get_history(1, 0, query, true).unwrap()[0]["id"], id);
            assert_eq!(store.get_history(1, 1, query, true).unwrap()[0]["id"], legacy);
        }

        // A word that only exists in a segment, never in the report or the title.
        let hits = store.search_transcripts("релиз", 50, 0).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["analysis_id"], json!(id));
        assert_eq!(hits[0]["start_ms"], json!(1_000));
        assert_eq!(hits[0]["speaker"], json!("Микрофон"));
        assert!(hits[0]["snippet"]
            .as_str()
            .unwrap()
            .contains("<mark>релиз</mark>"));

        // Prefix search on part of a word.
        assert_eq!(store.search_transcripts("рели", 50, 0).unwrap().len(), 1);
        assert_eq!(store.search_transcripts("пятниц", 50, 0).unwrap().len(), 1);
        assert_eq!(store.search_transcripts("РЕЛИЗ", 50, 0).unwrap().len(), 1);

        // Two words must both match.
        assert_eq!(
            store
                .search_transcripts("релиз пятницу", 50, 0)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            store
                .search_transcripts("релиз обсудили", 50, 0)
                .unwrap()
                .len(),
            1
        );

        // A record saved before segments existed is still searchable by full text.
        let legacy_hits = store.search_transcripts("Ивановым", 50, 0).unwrap();
        assert_eq!(legacy_hits.len(), 1);
        assert_eq!(legacy_hits[0]["analysis_id"], json!(legacy));
        assert_eq!(legacy_hits[0]["start_ms"], Value::Null);

        // Deleting a record clears its index rows, so a hit never points at a ghost.
        assert!(store.delete_analysis(id).unwrap());
        assert!(store.search_transcripts("релиз", 50, 0).unwrap().is_empty());
        assert_eq!(
            store.search_transcripts("Ивановым", 50, 0).unwrap().len(),
            1
        );

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn search_survives_fts5_operators_and_empty_input() {
        let (store, path) = test_store("search-safe");
        store
            .save_analysis_with_segments(
                &json!({"analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"Отчёт"}),
                &[Cue { start_ms: 0, end_ms: 1_000, speaker: None, channel: None, text: "SQL и Jira".into() }],
            )
            .unwrap();
        // These are FTS5 syntax errors if the input is passed through unquoted.
        for query in ["NOT", "AND", "*", "\"", "sql OR", "a\"b", "();--"] {
            assert!(
                store.search_transcripts(query, 50, 0).is_ok(),
                "query {query:?} must not fail"
            );
        }
        assert_eq!(store.search_transcripts("SQL", 50, 0).unwrap().len(), 1);
        // Punctuation-only and blank input is an empty result, not an error.
        assert!(store.search_transcripts("", 50, 0).unwrap().is_empty());
        assert!(store.search_transcripts("   ", 50, 0).unwrap().is_empty());
        assert!(store.search_transcripts("!!!", 50, 0).unwrap().is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn untimed_gaps_are_searchable_once_before_and_after_migration() {
        let (store, path) = test_store("untimed");
        let id = store.save_analysis_with_segments(
            &json!({"analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"",
                "transcription":"Вступление задача\n[00:00:01] Участник 1: да пропуск второй\nКонец"}),
            &[
                Cue { start_ms: 1000, end_ms: 1500, speaker: None, channel: None, text: "да".into() },
                Cue { start_ms: 2000, end_ms: 2500, speaker: None, channel: None, text: "второй".into() },
            ],
        ).unwrap();
        for rebuild in [false, true] {
            if rebuild {
                store
                    .connect()
                    .unwrap()
                    .execute(
                        "UPDATE search_meta SET value='2' WHERE key='index_version'",
                        [],
                    )
                    .unwrap();
                store.init().unwrap();
            }
            for word in ["Вступление", "задача", "пропуск", "Конец"] {
                let hits = store.search_transcripts(word, 10, 0).unwrap();
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0]["analysis_id"], id);
                assert!(hits[0]["segment_idx"].is_null() && hits[0]["start_ms"].is_null());
            }
            let timed = store.search_transcripts("второй", 10, 0).unwrap();
            assert_eq!(timed.len(), 1);
            assert_eq!(timed[0]["segment_idx"], 1);
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn index_is_rebuilt_when_its_version_changes() {
        let (store, path) = test_store("search-version");
        store
            .save_analysis_with_segments(
                &json!({"analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"Отчёт"}),
                &[Cue { start_ms: 0, end_ms: 1_000, speaker: None, channel: None, text: "исходная реплика".into() }],
            )
            .unwrap();
        // Simulate a database with the previous FTS schema.
        let conn = store.connect().unwrap();
        conn.execute_batch(
            "DROP TABLE transcript_search;
             CREATE VIRTUAL TABLE transcript_search USING fts5(
                 analysis_id UNINDEXED, start_ms UNINDEXED, speaker UNINDEXED, body);
             UPDATE search_meta SET value='1' WHERE key='index_version';",
        )
        .unwrap();
        drop(conn);
        store.init().unwrap();
        let hits = store.search_transcripts("исходная", 50, 0).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["segment_idx"], 0);
        let _ = std::fs::remove_file(path);
    }
}
