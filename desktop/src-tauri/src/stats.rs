//! Conversation structure computed from stored segments.
//!
//! Everything here is descriptive: who spoke how long and how much. It describes the
//! shape of a conversation and is never a score for a participant. Simultaneous speech
//! is deliberately not estimated: overlapping ASR segments do not prove two people
//! talked at once, so that needs the raw VAD or diarization intervals.

use crate::export::Cue;
use serde_json::{json, Value};

use std::collections::BTreeMap;

fn words(text: &str) -> usize {
    text.split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .count()
}

fn label(cue: &Cue) -> Option<&str> {
    match cue
        .speaker
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
    {
        Some("Говорящий не определён" | "Говорящий не определен") => {
            None
        }
        Some(label) => Some(label),
        None => match cue.channel {
            Some(0) => Some("Микрофон"),
            Some(1) => Some("Системный звук"),
            _ => None,
        },
    }
}

pub fn summary(cues: &[Cue]) -> Value {
    // Merge each participant's overlapping intervals before adding their duration.
    let mut groups = BTreeMap::<&str, Vec<&Cue>>::new();
    let mut unlabelled = 0;
    for cue in cues.iter().filter(|cue| cue.valid()) {
        if let Some(speaker) = label(cue) {
            groups.entry(speaker).or_default().push(cue);
        } else {
            unlabelled += 1;
        }
    }
    if groups.is_empty() {
        return json!({"available": false, "unlabelled_segments": unlabelled});
    }

    let mut totals: Vec<_> = groups
        .into_iter()
        .map(|(speaker, mut cues)| {
            cues.sort_unstable_by_key(|cue| cue.start_ms);
            let mut end = 0;
            let mut duration = 0;
            let mut count = 0;
            for cue in cues {
                duration += (cue.end_ms - end.max(cue.start_ms)).max(0);
                end = end.max(cue.end_ms);
                count += words(&cue.text);
            }
            (speaker, duration, count)
        })
        .collect();
    totals.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let labelled_ms = totals
        .iter()
        .fold(0_i64, |sum, total| sum.saturating_add(total.1));
    let labelled_words: usize = totals.iter().map(|(_, _, count)| *count).sum();
    let participants: Vec<_> = totals
        .iter()
        .map(|(speaker, time, count)| {
            json!({
                "speaker": speaker,
                "speech_ms": time,
                "share": *time as f64 / labelled_ms as f64,
                "words": count,
            })
        })
        .collect();

    json!({
        "available": true,
        "participants": participants,
        "labelled_speech_ms": labelled_ms,
        "labelled_words": labelled_words,
        "unlabelled_segments": unlabelled,
        "note": "Сводка по размеченным репликам. Проценты отражают долю времени среди показанных участников.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(speaker: Option<&str>, start: i64, end: i64, text: &str) -> Cue {
        Cue {
            start_ms: start,
            end_ms: end,
            speaker: speaker.map(str::to_owned),
            channel: None,
            text: text.to_owned(),
        }
    }

    #[test]
    fn totals_words_and_shares_without_scoring() {
        let cues = vec![
            cue(Some("Микрофон"), 0, 10_000, "одно два три четыре"),
            cue(Some("Собеседник 1"), 10_000, 30_000, "пять шесть"),
            cue(None, 30_000, 32_000, "без метки"),
        ];
        let stats = summary(&cues);
        assert_eq!(stats["available"], true);
        let participants = stats["participants"].as_array().unwrap();
        assert_eq!(participants.len(), 2);
        assert_eq!(participants[0]["speaker"], "Собеседник 1");
        assert_eq!(participants[0]["speech_ms"], 20_000);
        assert_eq!(participants[0]["words"], 2);
        assert_eq!(participants[1]["speaker"], "Микрофон");
        assert_eq!(participants[1]["words"], 4);
        assert_eq!(stats["unlabelled_segments"], 1);
        assert_eq!(stats["labelled_speech_ms"], 30_000);
    }

    #[test]
    fn counts_short_turns_and_merges_overlaps_for_the_same_speaker() {
        let cues = vec![
            cue(Some("Микрофон"), 500, 2_000, "привет"),
            cue(None, 0, 10_000, "без метки"),
            cue(Some("Микрофон"), 0, 1_000, "да"),
            cue(Some("Говорящий не определён"), 2_000, 10_000, "без метки"),
            Cue {
                channel: Some(1),
                ..cue(None, 0, 500, "хорошо")
            },
        ];
        let stats = summary(&cues);
        assert_eq!(stats["labelled_speech_ms"], 2_500);
        assert_eq!(stats["participants"][0]["speech_ms"], 2_000);
        assert_eq!(stats["participants"][1]["speaker"], "Системный звук");
        assert_eq!(stats["unlabelled_segments"], 2);
        assert_eq!(summary(&cues[1..2])["available"], false);
    }

    #[test]
    fn words_count_only_alphanumeric_tokens() {
        assert_eq!(words("—  привет,  мир!  42"), 3);
        assert_eq!(words("   "), 0);
    }
}
