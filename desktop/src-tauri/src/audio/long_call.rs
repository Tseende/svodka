//! Keep each stereo WAV within RIFF and the existing 1 GiB application upload cap.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::File;
use uuid::Uuid;
pub(super) const SINGLE_LIMIT: u64 = (1024 * 1024 * 1024 - 44) / 4;
pub(super) const PART_FRAMES: u64 = 3600 * 48000;
pub(super) struct Part {
    pub id: Uuid,
    pub duration_ms: u64,
    pub system_audio: bool,
}

// Stable per capture and position, so a failed multi-row commit can reuse the
// fully rendered files on restart. v4 layout matches existing draft APIs.
fn part_id(parent: Uuid, index: u64) -> Uuid {
    let digest = Sha256::new()
        .chain_update(b"svodka:meeting-wave-part:v1:")
        .chain_update(parent.as_bytes())
        .chain_update(index.to_be_bytes())
        .finalize();
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(b).into_uuid()
}

fn next_part_frames(remaining: u64, chunk: u64) -> u64 {
    if remaining <= chunk {
        return remaining;
    }
    // Avoid a one-frame last file the review UI or ASR cannot use.
    let minimum_tail = (15 * 48_000).min(chunk / 2);
    chunk.min(remaining - minimum_tail)
}

pub(super) fn render(
    j: &Journal,
    mic: &mut File,
    sys: &mut File,
    frames: u64,
    partial: bool,
    chunk: u64,
) -> Result<Recorded, String> {
    if chunk == 0 || chunk > SINGLE_LIMIT || frames <= chunk {
        return Err("Invalid recording segment length".into());
    }
    let mut parts = vec![];
    let mut offset = 0;
    while offset < frames {
        let n = next_part_frames(frames - offset, chunk);
        let id = part_id(j.id, parts.len() as u64);
        let target = j.part_path(id);
        let signal = if super::journal::regular(&target)? {
            // Unexpected files are never overwritten or trusted based only on
            // size. A legitimate prior attempt matches the raw tracks exactly.
            verify_existing(&target, mic, sys, offset, n)?
        } else {
            let (f, signal) = write_wav_range(mic, sys, offset, n, Some(j))?;
            f.as_file().sync_all().map_err(|e| e.to_string())?;
            f.persist_noclobber(&target)
                .map_err(|e| e.error.to_string())?;
            signal
        };
        parts.push(Part {
            id,
            duration_ms: n * 1000 / 48000,
            system_audio: signal,
        });
        offset += n;
    }
    Ok(Recorded {
        duration_ms: parts[0].duration_ms,
        system_audio_present: parts[0].system_audio,
        file: RecordingFile::Split(parts),
        partial,
        channels: 2,
    })
}

fn verify_existing(
    path: &std::path::Path,
    mic: &mut File,
    sys: &mut File,
    start: u64,
    frames: u64,
) -> Result<bool, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    if f.metadata().map_err(|e| e.to_string())?.len() != 44 + 4 * frames {
        return Err("Unexpected segment length".into());
    }
    let mut wav = hound::WavReader::new(std::io::BufReader::new(f)).map_err(|e| e.to_string())?;
    let spec = wav.spec();
    if spec.channels != 2
        || spec.sample_rate != 48000
        || spec.bits_per_sample != 16
        || spec.sample_format != hound::SampleFormat::Int
        || u64::from(wav.duration()) != frames
    {
        return Err("Unexpected segment format".into());
    }
    let offset = start.checked_mul(2).ok_or("Invalid PCM offset")?;
    mic.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    sys.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    let mut samples = wav.samples::<i16>();
    let mut signal = SystemSignal::default();
    let (mut mb, mut sb) = ([0u8; 8192], [0u8; 8192]);
    let mut left = frames;
    while left > 0 {
        let n = left.min(4096) as usize;
        mb.fill(0);
        sb.fill(0);
        read_track(mic, &mut mb[..2 * n])?;
        read_track(sys, &mut sb[..2 * n])?;
        for i in 0..n {
            let l = i16::from_le_bytes([mb[2 * i], mb[2 * i + 1]]);
            let r = i16::from_le_bytes([sb[2 * i], sb[2 * i + 1]]);
            if samples.next().and_then(Result::ok) != Some(l)
                || samples.next().and_then(Result::ok) != Some(r)
            {
                return Err("Existing segment does not match the recorded tracks".into());
            }
            signal.push(r);
        }
        left -= n as u64;
    }
    Ok(signal.has_signal())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::fs;

    #[test]
    fn native_stop_returns_all_playable_ids_and_deleted_part_stays_deleted_on_restart() {
        let data = tempfile::tempdir().unwrap();
        let db_path = data.path().join("test.db");
        let store = Arc::new(Store::new(&db_path));
        store.init().unwrap();
        let state = AudioState::default();
        state.set_draft_store(store.clone()).unwrap();
        let prefs = CallPreferences::new(Some(3), None);
        let journal = Arc::new(Journal::begin(&store, prefs).unwrap());
        let (mic, sys) = journal.tracks(&store).unwrap();
        save_samples(&mic, || 0, 48000, &vec![0.4; 2400], None, 0);
        save_samples(&sys, || 0, 48000, &vec![-0.3; 1700], None, 0);
        let (stop, rx) = mpsc::channel();
        state.0.inner.lock().unwrap().active = Some(Session {
            meeting: true,
            journal: Some(journal.clone()),
            call_preferences: prefs,
            stop,
            clock: Arc::new(Mutex::new(CaptureClock::new(Instant::now()))),
            thread: thread::spawn(move || {
                rx.recv().unwrap();
                let mut m = mic.lock().unwrap();
                let mut s = sys.lock().unwrap();
                assemble_wav_with_limits(
                    &mut m.file,
                    &mut s.file,
                    2400,
                    false,
                    Some(&journal),
                    2000,
                    960,
                )
            }),
        });
        let result = stop_recording_blocking(&state).unwrap();
        assert_eq!(result.part_count, 3);
        assert_eq!(result.recording_id, result.part_ids[0]);
        assert_eq!(result.duration_ms, 20); // duration belongs to the first WAV shown in review
        assert!(!result.partial);
        let export = tempfile::tempdir().unwrap();
        for (i, id) in result.part_ids.iter().enumerate() {
            let path = archive_recording(&state, id, export.path()).unwrap();
            let wav = hound::WavReader::open(path).unwrap();
            assert_eq!(wav.duration(), if i < 2 { 960 } else { 480 });
        }
        let rows = store.list_recording_drafts().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["id"], result.recording_id);
        assert_eq!(rows[0]["last_error_code"], "capture_split");
        assert_eq!(rows[0]["intent"]["participant_count"], 3);
        assert_eq!(
            store.delete_recording_draft(&result.part_ids[1]).unwrap(),
            Some(true)
        );
        drop(state);
        let reopened = Arc::new(Store::new(&db_path));
        reopened.init().unwrap();
        AudioState::default()
            .set_draft_store(reopened.clone())
            .unwrap();
        assert_eq!(reopened.list_recording_drafts().unwrap().len(), 2);
        assert!(reopened
            .draft_audio_path(&result.part_ids[1])
            .unwrap()
            .is_none());
        assert_eq!(
            fs::read_dir(reopened.recording_dir().unwrap())
                .unwrap()
                .count(),
            2
        );
    }

    #[test]
    fn one_extra_frame_does_not_create_an_unusable_last_draft() {
        let n = next_part_frames(PART_FRAMES + 1, PART_FRAMES);
        assert!(n <= PART_FRAMES);
        assert!(PART_FRAMES + 1 - n >= 15 * 48_000);
    }

    #[test]
    fn exact_limit_is_one_wav_and_only_meetings_split_above_it() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().join("test.db"));
        store.init().unwrap();
        let j = Journal::begin(&store, CallPreferences::new(None, None)).unwrap();
        let mut mic = tempfile::tempfile().unwrap();
        let mut sys = tempfile::tempfile().unwrap();
        let at = assemble_wav_with_limits(&mut mic, &mut sys, 10, false, Some(&j), 10, 6).unwrap();
        assert!(matches!(at.file, RecordingFile::Single(_)));
        let over =
            assemble_wav_with_limits(&mut mic, &mut sys, 11, false, Some(&j), 10, 6).unwrap();
        assert!(matches!(over.file,RecordingFile::Split(ref p) if p.len()==2));
        let dictation =
            assemble_wav_with_limits(&mut mic, &mut sys, 11, false, None, 10, 6).unwrap();
        assert!(matches!(dictation.file, RecordingFile::Single(_)));
        let max_bytes = SINGLE_LIMIT * 4 + 44;
        assert!(max_bytes <= 1024 * 1024 * 1024 && max_bytes + 4 > 1024 * 1024 * 1024);
    }

    #[test]
    fn existing_unrelated_segment_is_not_replaced_or_registered() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().join("test.db"));
        store.init().unwrap();
        let j = Journal::begin(&store, CallPreferences::new(None, None)).unwrap();
        let (mic, sys) = j.tracks(&store).unwrap();
        save_samples(&mic, || 0, 48000, &[0.4; 16], None, 0);
        let mut m = mic.lock().unwrap();
        let mut s = sys.lock().unwrap();
        // Same valid WAV size/format but different content.
        let (wrong, _) = write_wav_range(&mut s.file, &mut m.file, 0, 8, Some(&j)).unwrap();
        let dst = j.part_path(part_id(j.id, 0));
        wrong.persist_noclobber(&dst).unwrap();
        let before = fs::read(&dst).unwrap();
        assert!(render(&j, &mut m.file, &mut s.file, 16, false, 8).is_err());
        assert_eq!(fs::read(&dst).unwrap(), before);
        assert!(store.list_recording_drafts().unwrap().is_empty());
        assert_eq!(store.capture_journal().unwrap().len(), 1);
    }
}
