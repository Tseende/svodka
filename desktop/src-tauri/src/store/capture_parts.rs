//! Commit *all* independently playable parts before retiring their shared PCM.
use super::Store;
use crate::audio::CaptureContext;
use rusqlite::{params, Error, Result, TransactionBehavior};
use serde_json::json;
use uuid::Uuid;

impl Store {
    pub(crate) fn register_capture_parts(
        &self,
        parent: Uuid,
        parts: &[(Uuid, u64, CaptureContext)],
        partial: bool,
        recovered: bool,
    ) -> Result<()> {
        if parts.len() < 2 {
            return Err(Error::InvalidQuery);
        }
        self.sync_recordings()?;
        let dir = self.recording_dir()?;
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Reverse insertion makes the first part appear first in the existing shelf.
        for (index, (id, duration, context)) in parts.iter().enumerate().rev() {
            let duration = i64::try_from(*duration).map_err(|_| Error::InvalidQuery)?;
            let name = format!("{id}.wav");
            if !std::fs::symlink_metadata(dir.join(&name)).is_ok_and(|m| m.is_file()) {
                return Err(Error::InvalidQuery);
            }
            let intent=json!({"speaker_layout":context.speaker_layout,"participant_count":context.participant_count}).to_string();
            let message = format!("Часть {} из {}", index + 1, parts.len());
            if tx.execute("INSERT INTO recording_drafts(id,file_relpath,created_at,duration_ms,capture_partial,state,intent_json,capture_channels,system_audio_present,last_error_code,last_error_message)
                SELECT ?1,?2,created_at,?3,?4,'saved',?5,?6,?7,?8,?9 FROM capture_journal WHERE id=?10 AND finished=0",
                params![id.to_string(),name,duration,partial,intent,context.channels,context.system_audio_present,
                if recovered {"capture_split_recovered"} else {"capture_split"},message,parent.to_string()])?!=1 {return Err(Error::InvalidQuery)}
        }
        if tx.execute(
            "UPDATE capture_journal SET finished=1 WHERE id=? AND finished=0",
            [parent.to_string()],
        )? != 1
        {
            return Err(Error::InvalidQuery);
        }
        tx.commit()
    }
}
