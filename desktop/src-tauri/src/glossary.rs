//! User dictionary for names and terms.
//!
//! Two separate jobs, on purpose:
//! * `apply` makes exact replacements the user asked for. This runs on every transcript.
//! * `suggest` proposes fuzzy corrections for review. Nothing is changed automatically:
//!   a short abbreviation is easy to mistake for an ordinary word, so the user decides.
//!
//! GigaAM picks the most likely token at every step and takes no prompt, so the
//! dictionary cannot steer recognition itself — it only fixes the text afterwards.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 2_000;
const MAX_FROM: usize = 80;
const MAX_TO: usize = 120;
/// Below this length a word is too easy to confuse with a normal word, so it is never
/// suggested automatically; it can still be replaced exactly.
const MIN_SUGGEST_LENGTH: usize = 5;
/// One edit per seven characters, capped: long names tolerate more, short ones less.
const SUGGEST_DISTANCE_PERCENT: usize = 14;
const SUGGEST_MAX_DISTANCE: usize = 3;
const MAX_ALIASES: usize = 20;
const MAX_SUGGESTIONS: usize = 20;

/// One user entry: a word as it should be written, optionally with the wrong forms
/// the model tends to produce.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Entry {
    pub correct: String,
    #[serde(default)]
    pub wrong: Vec<String>,
}

fn clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn validate(entries: &[Entry]) -> Result<(), String> {
    if entries.len() > MAX_ENTRIES {
        return Err(format!("В словаре может быть до {MAX_ENTRIES} терминов."));
    }
    let mut terms = HashSet::new();
    let mut targets = HashMap::new();
    for entry in entries {
        let correct = clean(&entry.correct);
        if correct.is_empty() || correct.chars().count() > MAX_TO {
            return Err(format!(
                "Укажите правильное написание длиной до {MAX_TO} символов."
            ));
        }
        let key = correct.to_lowercase();
        if !terms.insert(key.clone()) {
            return Err(format!("Термин «{correct}» уже есть в словаре."));
        }
        if entry.wrong.len() > MAX_ALIASES
            || entry
                .wrong
                .iter()
                .any(|alias| clean(alias).chars().count() > MAX_FROM)
        {
            return Err(format!(
                "Укажите до {MAX_ALIASES} вариантов длиной до {MAX_FROM} символов каждый."
            ));
        }
        for alias in entry
            .wrong
            .iter()
            .map(|alias| clean(alias))
            .filter(|alias| !alias.is_empty() && alias != &correct)
        {
            if targets
                .insert(alias.to_lowercase(), key.clone())
                .is_some_and(|previous| previous != key)
            {
                return Err(format!("Вариант «{alias}» указан у нескольких терминов."));
            }
        }
    }
    Ok(())
}

/// Drops empty and duplicate entries, and entries that would rewrite a word into
/// itself. Returns the cleaned list and how many were dropped.
pub fn normalize(entries: &[Entry]) -> (Vec<Entry>, usize) {
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut cleaned: Vec<Entry> = Vec::new();
    let mut dropped = 0;
    for entry in entries {
        let correct = clean(&entry.correct);
        if correct.is_empty() || correct.chars().count() > MAX_TO {
            dropped += 1;
            continue;
        }
        let mut aliases = HashSet::new();
        let wrong: Vec<String> = entry
            .wrong
            .iter()
            .map(|value| clean(value))
            .filter(|value| {
                !value.is_empty()
                    && value.chars().count() <= MAX_FROM
                    && value != &correct
                    && aliases.insert(value.to_lowercase())
            })
            .take(MAX_ALIASES)
            .collect();
        let key = correct.to_lowercase();
        if seen.insert(key, ()).is_some() {
            dropped += 1;
            continue;
        }
        cleaned.push(Entry { correct, wrong });
        if cleaned.len() == MAX_ENTRIES {
            dropped += entries.len() - cleaned.len() - dropped;
            break;
        }
    }
    (cleaned, dropped)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Match against the original text so a replacement is never processed as an alias.
pub struct Replacements<'a> {
    pattern: Option<Regex>,
    targets: HashMap<String, &'a str>,
}

impl<'a> Replacements<'a> {
    pub fn new(entries: &'a [Entry]) -> Self {
        let mut targets = HashMap::new();
        for entry in entries {
            for alias in &entry.wrong {
                if !alias.is_empty() {
                    targets
                        .entry(alias.to_lowercase())
                        .or_insert(entry.correct.as_str());
                }
            }
        }
        let mut aliases: Vec<&String> = targets.keys().collect();
        aliases.sort_unstable_by_key(|alias| (std::cmp::Reverse(alias.len()), *alias));
        let pattern = (!aliases.is_empty())
            .then(|| {
                let alternation = aliases
                    .iter()
                    .map(|alias| {
                        alias
                            .split_whitespace()
                            .map(regex::escape)
                            .collect::<Vec<_>>()
                            .join(r"[^\S\r\n]+")
                    })
                    .collect::<Vec<_>>()
                    .join("|");
                RegexBuilder::new(&alternation)
                    .case_insensitive(true)
                    .size_limit(32 * 1024 * 1024)
                    .build()
            })
            .and_then(|result| match result {
                Ok(pattern) => Some(pattern),
                Err(error) => {
                    log::warn!("Could not compile glossary replacements: {error}");
                    None
                }
            });
        Self { pattern, targets }
    }

    pub fn apply(&self, text: &str) -> String {
        let Some(pattern) = &self.pattern else {
            return text.to_owned();
        };
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        for found in pattern.find_iter(text) {
            let before = text[..found.start()].chars().next_back();
            let after = text[found.end()..].chars().next();
            if before.is_some_and(is_word_char) || after.is_some_and(is_word_char) {
                continue;
            }
            let key = found
                .as_str()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            if let Some(target) = self.targets.get(&key) {
                out.push_str(&text[copied..found.start()]);
                out.push_str(target);
                copied = found.end();
            }
        }
        out.push_str(&text[copied..]);
        out
    }
}

fn distance(a: &str, b: &str) -> usize {
    let left: Vec<char> = a.chars().collect();
    let right: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (i, ca) in left.iter().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in right.iter().enumerate() {
            current.push(
                (previous[j + 1] + 1)
                    .min(current[j] + 1)
                    .min(previous[j] + usize::from(ca != cb)),
            );
        }
        previous = current;
    }
    previous[right.len()]
}

/// Propose unique near-misses without rewriting the transcript.
pub fn suggest<'a>(
    texts: impl IntoIterator<Item = &'a str>,
    entries: &[Entry],
) -> Vec<(String, String)> {
    let mut seen: HashSet<String> = entries
        .iter()
        .flat_map(|entry| std::iter::once(&entry.correct).chain(entry.wrong.iter()))
        .map(|form| form.to_lowercase())
        .collect();
    let targets: Vec<_> = entries
        .iter()
        .filter_map(|entry| {
            let length = entry.correct.chars().count();
            (length >= MIN_SUGGEST_LENGTH && entry.correct.chars().all(is_word_char))
                .then(|| (entry.correct.to_lowercase(), length, &entry.correct))
        })
        .collect();
    let mut found = Vec::new();
    if targets.is_empty() {
        return found;
    }
    for word in texts
        .into_iter()
        .flat_map(|text| text.split(|c| !is_word_char(c)))
    {
        let length = word.chars().count();
        if !(MIN_SUGGEST_LENGTH..=MAX_TO + SUGGEST_MAX_DISTANCE).contains(&length) {
            continue;
        }
        let lower = word.to_lowercase();
        if !seen.insert(lower.clone()) {
            continue;
        }
        let mut candidates = targets
            .iter()
            .filter_map(|(target, target_length, correct)| {
                let limit = (length.min(*target_length) * SUGGEST_DISTANCE_PERCENT / 100)
                    .clamp(1, SUGGEST_MAX_DISTANCE);
                if length.abs_diff(*target_length) > limit {
                    return None;
                }
                let edits = distance(&lower, target);
                (edits > 0 && edits <= limit).then_some((edits, correct))
            })
            .collect::<Vec<_>>();
        candidates.sort_unstable_by_key(|candidate| candidate.0);
        if let Some(&(edits, correct)) = candidates.first() {
            if candidates.get(1).is_none_or(|other| other.0 > edits) {
                found.push((word.to_owned(), correct.to_string()));
                if found.len() == MAX_SUGGESTIONS {
                    break;
                }
            }
        }
    }
    found
}

/// The dictionary as saved on disk. Entries live in a JSON file next to the history
/// database, so a backup of the data folder keeps them.
#[derive(Clone)]
pub struct Glossary {
    path: PathBuf,
}

impl Glossary {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Reads the saved entries. A missing or unreadable file means an empty dictionary
    /// rather than an error: a broken dictionary file must not block transcription.
    pub fn load(&self) -> Vec<Entry> {
        self.read().unwrap_or_else(|error| {
            log::warn!("Could not read the glossary: {error}");
            Vec::new()
        })
    }

    pub fn read(&self) -> Result<Vec<Entry>, String> {
        let source = match std::fs::read_to_string(&self.path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        };
        let entries =
            serde_json::from_str::<Vec<Entry>>(&source).map_err(|error| error.to_string())?;
        Ok(normalize(&entries).0)
    }

    pub fn save(&self, entries: &[Entry]) -> Result<Vec<Entry>, String> {
        let (cleaned, _) = normalize(entries);
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let body = serde_json::to_string_pretty(&cleaned).map_err(|error| error.to_string())?;
        let mut temp =
            tempfile::NamedTempFile::new_in(self.path.parent().unwrap_or_else(|| Path::new(".")))
                .map_err(|error| error.to_string())?;
        std::io::Write::write_all(&mut temp, body.as_bytes()).map_err(|error| error.to_string())?;
        temp.as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        temp.persist(&self.path)
            .map_err(|error| error.error.to_string())?;
        Ok(cleaned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(correct: &str, wrong: &[&str]) -> Entry {
        Entry {
            correct: correct.into(),
            wrong: wrong.iter().map(|value| (*value).into()).collect(),
        }
    }

    #[test]
    fn apply_replaces_whole_words_only() {
        let entries = [entry("Иванов", &["Иван", "Иванову"])];
        assert_eq!(
            Replacements::new(&entries).apply("ИВАН и Иванов пришли, Иванова не было"),
            "Иванов и Иванов пришли, Иванова не было"
        );
        assert_eq!(
            Replacements::new(&entries).apply("Иванову позвонили"),
            "Иванов позвонили"
        );
    }

    #[test]
    fn apply_prefers_the_longer_wrong_form() {
        let entries = [
            entry("Фонтар", &["фантар"]),
            entry("Фонтар Групп", &["фантар груп"]),
            entry("Результат", &["Фонтар Групп"]),
        ];
        assert_eq!(
            Replacements::new(&entries).apply("Фантар  груп, фантар"),
            "Фонтар Групп, Фонтар"
        );
    }

    #[test]
    fn apply_leaves_text_untouched_without_rules() {
        let entries = [entry("OpenSpeek", &[])];
        assert_eq!(
            Replacements::new(&entries).apply("ничего не меняем"),
            "ничего не меняем"
        );
    }

    #[test]
    fn normalize_drops_empty_duplicate_and_self_rewriting_entries() {
        let (cleaned, dropped) = normalize(&[
            entry("Фонтар", &["Фонтар", "  "]),
            entry("  ", &["x"]),
            entry("фонтар", &[]),
            entry("  Open  Speek ", &["OpenSpeek"]),
        ]);
        assert_eq!(dropped, 2);
        assert_eq!(
            cleaned,
            vec![entry("Фонтар", &[]), entry("Open Speek", &["OpenSpeek"])]
        );
    }

    #[test]
    fn suggest_proposes_near_misses_but_not_short_or_known_words() {
        let entries = [entry("Фонтар", &["Фонтар"]), entry("Звукоречев", &[])];
        let found = suggest(["Обсудили Фонтар и Звукоречева, а также SQL"], &entries);
        assert_eq!(found, vec![("Звукоречева".to_owned(), "Звукоречев".to_owned())]);
    }

    #[test]
    fn suggest_ignores_a_word_that_only_differs_by_case() {
        let entries = [entry("OpenSpeek", &[])];
        assert!(suggest(["openspeek и Openspeek"], &entries).is_empty());
    }
}
