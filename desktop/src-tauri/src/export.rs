use crate::{asr::Segment, store::Store, Backend};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{io::Write, sync::LazyLock};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

pub const MAX_SEGMENTS: usize = 20_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Cue {
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker: Option<String>,
    pub channel: Option<i64>,
    pub text: String,
}

impl Cue {
    pub fn from_segment(segment: &Segment) -> Option<Self> {
        fn milliseconds(seconds: f64) -> Option<i64> {
            let ms = (seconds * 1000.0).round();
            (ms.is_finite() && ms >= 0.0 && ms < i64::MAX as f64).then_some(ms as i64)
        }
        let start_ms = milliseconds(segment.start)?;
        let end_ms = milliseconds(segment.end)?;
        let cue = Self {
            start_ms,
            end_ms,
            speaker: segment.speaker.clone(),
            channel: segment.channel.and_then(|channel| channel.try_into().ok()),
            text: segment.text.clone(),
        };
        cue.valid().then_some(cue)
    }

    pub fn valid(&self) -> bool {
        self.start_ms >= 0
            && self.end_ms > self.start_ms
            && self.channel.is_none_or(|channel| channel >= 0)
            && !self.text.trim().is_empty()
    }

    pub(crate) fn label(&self) -> Option<&str> {
        self.speaker.as_deref().or(match self.channel {
            Some(0) => Some("Микрофон"),
            Some(1) => Some("Системный звук"),
            _ => None,
        })
    }
}

static TIMECODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[([0-9]{2,9}):([0-5][0-9]):([0-5][0-9])\]\s+(.*)$").unwrap());
static DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}").unwrap());
static SPEAKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(Микрофон|Системный звук|Участник \d+|Собеседник \d+|Говорящий не определён):\s+(.*)$",
    )
    .unwrap()
});

pub(crate) fn turn_text(line: &str) -> &str {
    let Some(parts) = TIMECODE.captures(line) else {
        return line;
    };
    let body = parts.get(4).unwrap().as_str();
    SPEAKER
        .captures(body)
        .and_then(|speaker| speaker.get(2))
        .map_or(body, |text| text.as_str())
}

pub fn has_legacy_timecodes(text: &str) -> bool {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| TIMECODE.is_match(line))
}

pub fn legacy_cues(text: &str) -> Vec<Cue> {
    let mut cues: Vec<Cue> = Vec::new();
    if !has_legacy_timecodes(text) {
        return cues;
    }
    for line in text.lines() {
        let Some(parts) = TIMECODE.captures(line) else {
            if let Some(previous) = cues.last_mut() {
                previous.text.push('\n');
                previous.text.push_str(line);
            }
            continue;
        };
        let number = |idx: usize| parts[idx].parse::<i64>().unwrap_or_default();
        let start_ms = (number(1) * 3600 + number(2) * 60 + number(3)) * 1000;
        if let Some(previous) = cues
            .last_mut()
            .filter(|previous| start_ms > previous.start_ms)
        {
            previous.end_ms = previous.end_ms.min(start_ms);
        }
        let line = &parts[4];
        let speaker = SPEAKER.captures(line);
        cues.push(Cue {
            start_ms,
            end_ms: start_ms + 2_000,
            speaker: speaker.as_ref().map(|parts| parts[1].to_owned()),
            channel: None,
            text: speaker.map_or_else(|| line.to_owned(), |parts| parts[2].to_owned()),
        });
    }
    cues.retain(Cue::valid);
    cues.sort_by_key(|cue| cue.start_ms);
    cues
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Srt,
    Vtt,
    Md,
    Txt,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Md => "md",
            Self::Txt => "txt",
        }
    }

    fn render(self, title: &str, transcript: &str, cues: &[Cue]) -> Result<String, String> {
        match self {
            Self::Txt => Ok(format!("{}\n", transcript.trim_end())),
            Self::Md => Ok(format!(
                "# {}\n\n{}\n",
                title.split_whitespace().collect::<Vec<_>>().join(" "),
                transcript.trim_end()
            )),
            Self::Srt | Self::Vtt => {
                let approximate;
                let cues = if cues.is_empty() {
                    approximate = legacy_cues(transcript);
                    &approximate
                } else {
                    cues
                };
                if cues.is_empty() {
                    return Err("Для этой расшифровки нет таймкодов.".into());
                }
                Ok(subtitles(cues, matches!(self, Self::Vtt)))
            }
        }
    }
}

fn timestamp(ms: i64, separator: char) -> String {
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn subtitles(cues: &[Cue], vtt: bool) -> String {
    use std::fmt::Write;
    let separator = if vtt { '.' } else { ',' };
    let mut output = if vtt {
        "WEBVTT\n\n".into()
    } else {
        String::new()
    };
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    for (index, cue) in cues.iter().filter(|cue| cue.valid()).enumerate() {
        let _ = writeln!(
            output,
            "{}\n{} --> {}",
            index + 1,
            timestamp(cue.start_ms, separator),
            timestamp(cue.end_ms, separator)
        );
        if let Some(label) = cue.label() {
            let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
            let _ = write!(output, "{}: ", escape(&label));
        }
        for line in cue
            .text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let _ = writeln!(output, "{}", escape(line));
        }
        output.push('\n');
    }
    output
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    History {
        id: i64,
    },
    Current {
        title: String,
        date: String,
        transcription: String,
        segments: Vec<Cue>,
    },
}

#[tauri::command]
pub async fn export_recording(app: AppHandle, recording_id: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = Store::new(app.state::<Backend>().data_dir.join("analysis_history.db"));
        let path = store
            .draft_audio_path(&recording_id)
            .map_err(|e| e.to_string())?
            .ok_or("Аудиофайл не найден. Обновите список записей.")?;
        // Hold the original open across the native dialog in case ASR finishes.
        let source = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let Some(target) = app
            .dialog()
            .file()
            .set_title("Сохранить копию записи")
            .set_file_name(format!("svodka-{}.wav", &recording_id[..8]))
            .add_filter("WAV", &["wav"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let target = target.into_path().map_err(|e| e.to_string())?;
        save_wav_copy(source, &target, &app.state::<Backend>().data_dir)?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn save_wav_copy(
    mut source: std::fs::File,
    target: &std::path::Path,
    data: &std::path::Path,
) -> Result<(), String> {
    let dir = target
        .parent()
        .ok_or("Не удалось определить папку сохранения.")?;
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    if dir.starts_with(data.canonicalize().map_err(|e| e.to_string())?) {
        return Err("Выберите папку вне хранилища приложения.".into());
    }
    let mut copy = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    std::io::copy(&mut source, copy.as_file_mut()).map_err(|e| e.to_string())?;
    copy.as_file().sync_all().map_err(|e| e.to_string())?;
    copy.persist(target).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn export_transcription(
    app: AppHandle,
    source: Source,
    format: Format,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (title, date, transcript, cues) = match source {
            Source::History { id } => {
                let store = Store::new(app.state::<Backend>().data_dir.join("analysis_history.db"));
                let row = store
                    .get_analysis(id)
                    .map_err(|error| error.to_string())?
                    .ok_or("Запись удалена из истории.")?;
                let title = row["title"]
                    .as_str()
                    .or_else(|| row["original_filename"].as_str())
                    .unwrap_or("Расшифровка");
                let transcript = row["transcription"].as_str().unwrap_or_default();
                (
                    title.to_owned(),
                    row["timestamp"].as_str().unwrap_or_default().to_owned(),
                    transcript.to_owned(),
                    store.get_segments(id).map_err(|error| error.to_string())?,
                )
            }
            Source::Current {
                title,
                date,
                transcription,
                segments,
            } => (title, date, transcription, segments),
        };
        if transcript.trim().is_empty() {
            return Err("Расшифровка пуста.".into());
        }
        if cues.len() > MAX_SEGMENTS || cues.iter().any(|cue| !cue.valid()) {
            return Err("В расшифровке некорректные таймкоды.".into());
        }
        let content = format.render(&title, &transcript, &cues)?;
        save_export(
            &app,
            &title,
            &date,
            format,
            &content,
            "Сохранить расшифровку",
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn export_report(
    app: AppHandle,
    title: String,
    format: Format,
    content: String,
) -> Result<bool, String> {
    if !matches!(format, Format::Md | Format::Txt) || content.trim().is_empty() {
        return Err("Для отчёта доступен непустой текст в формате MD или TXT.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let content = format!("{}\n", content.trim_end());
        save_export(&app, &title, "", format, &content, "Сохранить отчёт")
    })
    .await
    .map_err(|error| error.to_string())?
}

fn save_export(
    app: &AppHandle,
    title: &str,
    date: &str,
    format: Format,
    content: &str,
    dialog_title: &str,
) -> Result<bool, String> {
    let stem: String = title
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let suffix = DATE
        .find(date)
        .map(|date| format!("-{}", date.as_str()))
        .unwrap_or_default();
    let name = format!(
        "svodka-{}{suffix}.{}",
        stem.trim_matches('-'),
        format.extension()
    );
    let Some(path) = app
        .dialog()
        .file()
        .set_title(dialog_title)
        .set_file_name(name)
        .add_filter(format.extension().to_uppercase(), &[format.extension()])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let destination = path.into_path().map_err(|error| error.to_string())?;
    let directory = destination
        .parent()
        .ok_or("Не удалось определить папку сохранения.")?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    file.write_all(content.as_bytes())
        .map_err(|error| error.to_string())?;
    file.persist(destination)
        .map_err(|error| error.error.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_export_survives_managed_cleanup_and_cannot_replace_internal_files() {
        let data = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let path = data.path().join("managed.wav");
        let target = outside.path().join("copy.wav");
        std::fs::write(&path, b"synthetic meeting").unwrap();
        let open = || std::fs::File::open(&path).unwrap();
        assert!(save_wav_copy(open(), &path, data.path()).is_err());
        save_wav_copy(open(), &target, data.path()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(std::fs::read(target).unwrap(), b"synthetic meeting");
    }

    #[test]
    fn legacy_preserves_colons_and_estimates_duration() {
        let text = "[00:00:01] Важно: текст\nещё строка\n[00:00:02] Участник 3: ответ";
        let cues = legacy_cues(text);
        assert_eq!(cues[0].text, "Важно: текст\nещё строка");
        assert_eq!(cues[0].end_ms, 2000);
        assert_eq!(cues[1].speaker.as_deref(), Some("Участник 3"));
        assert!(Format::Srt.render("Запись", "Просто текст", &[]).is_err());
        assert_eq!(
            Format::Txt.render("Запись", "Просто текст", &[]).unwrap(),
            "Просто текст\n"
        );
    }

    #[test]
    fn subtitles_preserve_milliseconds_and_escape_markup() {
        let cues = [Cue {
            start_ms: 1234,
            end_ms: 3661500,
            speaker: None,
            channel: None,
            text: "A & B\n\n<x>".into(),
        }];
        assert_eq!(
            subtitles(&cues, false),
            "1\n00:00:01,234 --> 01:01:01,500\nA &amp; B\n&lt;x&gt;\n\n"
        );
        assert_eq!(
            subtitles(&cues, true),
            "WEBVTT\n\n1\n00:00:01.234 --> 01:01:01.500\nA &amp; B\n&lt;x&gt;\n\n"
        );
    }
}
