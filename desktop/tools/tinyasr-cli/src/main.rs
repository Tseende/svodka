// SPDX-License-Identifier: GPL-3.0-or-later
//! Independent, offline WAV-to-JSON command line application.
use flate2::read::GzDecoder;
use serde_json::json;
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

fn unpack(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut result = Vec::new();
    GzDecoder::new(File::open(path)?)
        .take(100 * 1024 * 1024)
        .read_to_end(&mut result)?;
    Ok(result)
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("svodka-tinyasr-cli 0.1.0");
        return Ok(());
    }
    if args.len() != 4 {
        return Err("Usage: svodka-tinyasr-cli MODEL.tzf.gz VAD.onnx.gz ru|en|uk INPUT.wav".into());
    }
    let lang = args[2].to_str().ok_or("Invalid language")?;
    if !matches!(lang, "ru" | "en" | "uk") {
        return Err("Unsupported language".into());
    }
    let asr = unpack(Path::new(&args[0]))?;
    let vad = unpack(Path::new(&args[1]))?;
    let mut models = tinyasr::Models::load(tinyasr::Files {
        asr: &asr,
        vad: &vad,
    })?;
    drop(asr);
    drop(vad);
    models.set_threads(
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(4),
    );
    let mut wav = hound::WavReader::open(&args[3])?;
    let spec = wav.spec();
    if spec.channels != 1
        || spec.sample_rate != 16_000
        || spec.bits_per_sample != 16
        || spec.sample_format != hound::SampleFormat::Int
    {
        return Err("Expected PCM16 mono WAV at 16 kHz".into());
    }
    let mut transcription = tinyasr::Transcription::new(&models, lang, 4)?;
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut chunk = Vec::with_capacity(16_000);
    let mut emit = |words: Vec<tinyasr::Word>| -> io::Result<()> {
        if words.is_empty() {
            return Ok(());
        }
        let start = words.first().unwrap().start;
        let end = words.last().unwrap().end;
        let mut text = String::new();
        for word in words {
            if !text.is_empty() && !word.join {
                text.push(' ');
            }
            text.push_str(&word.text);
        }
        writeln!(out, "{}", json!({"start":start,"end":end,"text":text}))
    };
    for sample in wav.samples::<i16>() {
        chunk.push(sample? as f32 / 32768.0);
        if chunk.len() == 16_000 {
            transcription.push(&chunk);
            chunk.clear();
            for words in transcription.by_ref() {
                emit(words)?;
            }
        }
    }
    transcription.push(&chunk);
    transcription.finish();
    for words in transcription {
        emit(words)?;
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
