use super::*;
use crate::asr::Segment;
use serde::Deserialize;
use std::time::{Duration, Instant};

const TIMING_TOLERANCE_SECONDS: f64 = 0.12;
const FILES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/gigaam");

#[test]
#[ignore = "requires staged runtimes, local models and a video specified by OPENSPEEK_TEST_LONG_VIDEO"]
fn long_video_returns_transcript_through_background_job() {
    runtime(async {
        let video = PathBuf::from(
            std::env::var_os("OPENSPEEK_TEST_LONG_VIDEO").expect("Set OPENSPEEK_TEST_LONG_VIDEO"),
        );
        let data = tempfile::tempdir().unwrap();
        if let Some(source) = std::env::var_os("OPENSPEEK_TEST_MODEL_CACHE") {
            seed_model_cache(Path::new(&source), data.path());
        }
        seed_diarization_cache(data.path());
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let ffmpeg = resources.join("bin").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let ort = crate::ort_path(&resources).expect("ONNX Runtime must be staged");
        let state = app_state(
            data.path(),
            ffmpeg,
            Some(ort),
            crate::nemo_speech_path(&resources),
            "test-token",
        )
        .unwrap();
        let (client, url) = serve_router(app_router(state)).await;
        let jobs = format!("{url}/api/analyze_audio/jobs");
        let audio = multipart::Part::bytes(std::fs::read(&video).unwrap())
            .file_name(video.file_name().unwrap().to_string_lossy().into_owned());
        let start = Instant::now();
        let submitted = client
            .post(&jobs)
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcription_mode", "local")
                    .text("transcribe_only", "true")
                    .part("file", audio),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(submitted.status(), 202);
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "Upload should return before the WebKit timeout"
        );
        let submission: Value = submitted.json().await.unwrap();
        let status_url = format!("{jobs}/{}", submission["job_id"].as_str().unwrap());
        let deadline = Instant::now() + Duration::from_secs(900);
        loop {
            let poll = Instant::now();
            let response = client
                .get(&status_url)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap();
            assert!(poll.elapsed() < Duration::from_secs(10));
            if response.status() == 202 {
                assert!(
                    Instant::now() < deadline,
                    "Transcription exceeded the test timeout"
                );
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            let status = response.status();
            let body: Value = response.json().await.unwrap();
            assert!(status.is_success(), "{status}: {}", body["detail"]);
            assert_eq!(body["status"], "success");
            let transcript = body["transcription"].as_str().unwrap();
            assert!(!transcript.trim().is_empty());
            println!(
                "Local processing took {:.1}s; {} transcript characters; diarization: {}, speakers: {}",
                start.elapsed().as_secs_f64(),
                transcript.chars().count(),
                body["metadata"]["diarization_status"],
                body["metadata"]["diarization_speakers"],
            );
            break;
        }
    });
}

#[derive(Deserialize)]
struct Golden {
    fixtures: Vec<Fixture>,
}

#[derive(Deserialize)]
struct Fixture {
    file: String,
    channels: Vec<Channel>,
}

#[derive(Deserialize)]
struct Channel {
    channel: Option<usize>,
    reference: String,
    python: Vec<Span>,
}

#[derive(Deserialize)]
struct Span {
    start: f64,
    end: f64,
    text: String,
}

#[test]
fn offline_media_transcription_over_http() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        if let Some(source) = std::env::var_os("OPENSPEEK_TEST_MODEL_CACHE") {
            seed_model_cache(Path::new(&source), data.path());
        }
        seed_diarization_cache(data.path());
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let ffmpeg = resources.join("bin").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        assert!(
            ffmpeg.is_file(),
            "Run npm --prefix desktop run prepare-runtime"
        );
        let ort = crate::ort_path(&resources).expect("ONNX Runtime must be staged");
        let state = app_state(
            data.path(),
            ffmpeg.clone(),
            Some(ort),
            crate::nemo_speech_path(&resources),
            "test-token",
        )
        .unwrap();
        let asr = state.asr.clone();
        let (client, url) = serve_router(app_router(state)).await;
        prepare(&client, &url).await;

        let golden: Golden =
            serde_json::from_str(include_str!("../../../tests/fixtures/gigaam/golden.json"))
                .unwrap();
        let mut reference_words = 0;
        let mut python_errors = 0;
        let mut rust_errors = 0;
        let mut parity_errors = 0;
        for fixture in golden.fixtures {
            let path = Path::new(FILES).join(&fixture.file);
            let upload_path = if fixture.file.ends_with(".mp4") {
                let quicktime = data.path().join("quicktime.MOV");
                let status = std::process::Command::new(&ffmpeg)
                    .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
                    .arg(&path)
                    .args(["-map", "0", "-c", "copy", "-f", "mov"])
                    .arg(&quicktime)
                    .status()
                    .unwrap();
                assert!(status.success(), "FFmpeg should create the MOV fixture");
                quicktime
            } else {
                path.clone()
            };
            let upload_name = upload_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let bytes = std::fs::read(&upload_path).unwrap();
            let stereo = fixture.channels.len() == 2;
            let response = client
                .post(format!("{url}/api/analyze_audio"))
                .bearer_auth("test-token")
                .multipart(
                    multipart::Form::new()
                        .text("transcribe_only", "true")
                        .text("transcription_mode", "local")
                        .text(
                            "source_kind",
                            if stereo { "call_recording" } else { "" },
                        )
                        .text(
                            "speaker_layout",
                            if stereo {
                                "rm_left_employee_right"
                            } else {
                                "mixed"
                            },
                        )
                        .part("file", multipart::Part::bytes(bytes).file_name(upload_name)),
                )
                .send()
                .await
                .unwrap();
            let status = response.status();
            let body: Value = response.json().await.unwrap();
            assert_eq!(status, 200, "{}: {body}", fixture.file);
            assert_eq!(
                body["metadata"]["transcription_engine"],
                "gigaam-v4-e2e-ctc-int8"
            );
            assert_eq!(body["metadata"]["transcription_used_mode"], "local");
            let metadata = &body["metadata"];
            assert!(metadata["gigaam_backend"] == "cpu" || metadata["gigaam_backend"].as_str().is_some_and(|v| Some(v) == crate::asr::gpu_device()));
            let diarization_status = metadata["diarization_status"].as_str().unwrap();
            let warnings = body["warnings"].as_array().unwrap();
            let diarized = diarization_status == "applied";
            let expected_attribution = if stereo {
                assert_eq!(diarization_status, "disabled", "{}", fixture.file);
                "channel_based"
            } else if diarized {
                assert!(metadata["diarization_backend"] == "cpu" || metadata["diarization_backend"].as_str().is_some_and(|v| Some(v) == crate::diarization::gpu_device()));
                "diarization"
            } else {
                assert!(matches!(diarization_status, "empty" | "failed"), "{body}");
                assert!(warnings
                    .iter()
                    .any(|warning| warning == "Не удалось разделить говорящих."));
                "mixed"
            };
            assert_eq!(metadata["speaker_attribution"], expected_attribution);
            let transcript = body["transcription"].as_str().unwrap();
            assert!(!transcript.trim().is_empty());

            let asr = asr.clone();
            let rust = tokio::task::spawn_blocking(move || asr.transcribe(&path, stereo))
                .await
                .unwrap()
                .unwrap()
                .segments;
            for channel in fixture.channels {
                let segments: Vec<_> = rust
                    .iter()
                    .filter(|s| s.channel == channel.channel)
                    .collect();
                check_alignment(&fixture.file, &channel, &segments);
                let reference = words(&channel.reference);
                let py = words(
                    &channel
                        .python
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                let rs = words(
                    &segments
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                let py_edits = edit_distance(&reference, &py);
                let rs_edits = edit_distance(&reference, &rs);
                assert!(
                    rs_edits <= py_edits + 1,
                    "{}: Python {py_edits} edits, Rust {rs_edits} edits",
                    fixture.file
                );
                let rendered = rendered_channel(transcript, channel.channel, diarized);
                assert!(
                    edit_distance(&rs, &words(&rendered)) <= 1,
                    "{}: HTTP transcript differs from recognized segments for {:?}",
                    fixture.file,
                    channel.channel
                );
                parity_errors += edit_distance(&py, &rs);
                reference_words += reference.len();
                python_errors += py_edits;
                rust_errors += rs_edits;
                if let Some(index) = channel.channel {
                    let warning = [
                        "Нет речи в канале микрофона.",
                        "Нет речи в канале системного звука.",
                    ][index];
                    assert_eq!(
                        warnings.iter().any(|entry| entry == warning),
                        channel.python.is_empty(),
                        "{} channel {index}",
                        fixture.file
                    );
                }
            }
        }
        assert!(reference_words >= 50, "golden set is too small");
        assert!(
            rust_errors <= python_errors + 1,
            "WER regression: Rust {rust_errors}/{reference_words}, Python {python_errors}/{reference_words}"
        );
        assert!(
            parity_errors <= 1,
            "Python/Rust text differs by {parity_errors} words"
        );
        println!("Golden WER: Rust {rust_errors}/{reference_words}, Python {python_errors}/{reference_words}; text parity {parity_errors} differing words");

        client.put(format!("{url}/api/glossary"))
            .bearer_auth("test-token")
            .json(&json!({"entries": [
                {"correct": "Wi‑Fi", "wrong": ["wi-fi"]},
                {"correct": "дверный"}
            ]}))
            .send().await.unwrap().error_for_status().unwrap();
        let fixture = std::fs::read(Path::new(FILES).join("01-mono.ogg")).unwrap();
        let dictation: Value = client.post(format!("{url}/api/analyze_audio"))
            .bearer_auth("test-token")
            .multipart(multipart::Form::new()
                .text("source_kind", "dictation").text("transcribe_only", "true")
                .part("file", multipart::Part::bytes(fixture.clone()).file_name("dictation.ogg")))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(dictation["metadata"]["diarization_status"], "disabled");
        let text = dictation["segments"].as_array().unwrap().iter()
            .map(|s| s["text"].as_str().unwrap()).collect::<Vec<_>>().join(" ");
        assert!(!text.is_empty());
        assert_eq!(dictation["transcription"], text);
        let folder: Value = client.post(format!("{url}/api/folders"))
            .bearer_auth("test-token").json(&json!({"name":"Образцы"})).send().await.unwrap()
            .error_for_status().unwrap().json().await.unwrap();
        client.put(format!("{url}/api/library")).bearer_auth("test-token")
            .json(&json!({"mcp":false,"retain_audio":true,"shared":[]}))
            .send().await.unwrap().error_for_status().unwrap();
        let endpoint = format!("{url}/api/analyze_audio/jobs");
        let started = client.post(&endpoint)
            .bearer_auth("test-token")
            .multipart(multipart::Form::new()
                .text("transcription_mode", "local")
                .text("transcribe_only", "true")
                .text("batch", "true").text("folder_id",folder["id"].to_string())
                .part("file", multipart::Part::bytes(fixture).file_name("01-mono.ogg")))
            .send().await.unwrap();
        assert_eq!(started.status(), 202);
        let started: Value = started.json().await.unwrap();
        let status_url = format!("{endpoint}/{}", started["job_id"].as_str().unwrap());
        let deadline = Instant::now() + Duration::from_secs(30);
        let corrected = loop {
            let response = client.get(&status_url).bearer_auth("test-token").send().await.unwrap();
            let status = response.status();
            let body: Value = response.json().await.unwrap();
            if status == 202 {
                assert!(matches!(body["progress"]["phase"].as_str(), Some("preparing" | "transcribing" | "waiting_for_speakers" | "formatting")));
                assert!(Instant::now() < deadline);
                tokio::time::sleep(Duration::from_millis(50)).await;
            } else {
                assert_eq!(status, 200, "{body}");
                break body;
            }
        };
        assert_eq!(corrected["progress"]["phase"], "formatting");
        assert_eq!(corrected["metadata"]["playback"],true);
        let history=format!("{url}/api/history/{}",corrected["history_id"]);
        let preview=client.get(format!("{history}/audio")).bearer_auth("test-token")
            .send().await.unwrap().error_for_status().unwrap();
        assert_eq!(preview.headers()["content-type"],"audio/mpeg");
        assert!(preview.bytes().await.unwrap().len()>1024);
        client.post(format!("{history}/edit")).bearer_auth("test-token")
            .json(&json!({"revision":0,"action":"change","index":0,"speaker":"Анна","text":"Тестовый фрагмент"}))
            .send().await.unwrap().error_for_status().unwrap();
        let saved:Value=client.get(&history).bearer_auth("test-token").send().await.unwrap().json().await.unwrap();
        assert_eq!(saved["analysis"]["folder_id"],folder["id"]);
        assert!(saved["analysis"]["transcription"].as_str().unwrap().contains("Анна: Тестовый фрагмент"));
        assert!(matches!(
            corrected["progress"]["speakers"].as_str(),
            Some("done" | "error")
        ));
        assert!(corrected["transcription"].as_str().unwrap().contains("дверной"));
        assert!(corrected["transcription"].as_str().unwrap().contains("Wi‑Fi"));
        assert!(corrected["segments"][0]["text"].as_str().unwrap().contains("Wi‑Fi"));
        assert!(corrected["suggestions"].as_array().unwrap().iter().any(|suggestion|
            suggestion["found"] == "дверной" && suggestion["suggested"] == "дверный"
        ));
    });
}

async fn prepare(client: &Client, url: &str) {
    let path = format!("{url}/api/transcription/gigaam");
    let start = client
        .post(format!("{path}/prepare"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(start.status(), 202);
    let deadline = Instant::now() + Duration::from_secs(8 * 60);
    loop {
        let status: Value = client
            .get(format!("{path}/status"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        match status["state"].as_str() {
            Some("ready") => return,
            Some("error") => panic!("GigaAM preparation failed: {status}"),
            _ => assert!(
                Instant::now() < deadline,
                "GigaAM preparation timed out: {status}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn seed_model_cache(source: &Path, data: &Path) {
    let target = data.join("models/gigaam-v4");
    std::fs::create_dir_all(&target).unwrap();
    for name in [
        "model.int8.onnx",
        "preprocessor.onnx",
        "tokens.txt",
        "silero_vad.onnx",
    ] {
        std::fs::hard_link(source.join(name), target.join(name))
            .or_else(|_| std::fs::copy(source.join(name), target.join(name)).map(|_| ()))
            .unwrap();
    }
}

fn seed_diarization_cache(data: &Path) {
    if let Some(model) = std::env::var_os("OPENSPEEK_TEST_DIARIZATION_MODEL") {
        let directory = data.join("models/nemotron-3-diarization");
        std::fs::create_dir_all(&directory).unwrap();
        let target = directory.join("Nemotron-3-Diarization.q8_0.gguf");
        std::fs::hard_link(&model, &target)
            .or_else(|_| std::fs::copy(&model, &target).map(|_| ()))
            .unwrap();
    }
}

fn check_alignment(file: &str, channel: &Channel, segments: &[&Segment]) {
    assert_eq!(
        segments.len(),
        channel.python.len(),
        "{file} channel {:?}: {segments:?}",
        channel.channel
    );
    for (rust, python) in segments.iter().zip(&channel.python) {
        assert!(
            (rust.start - python.start).abs() <= TIMING_TOLERANCE_SECONDS
                && (rust.end - python.end).abs() <= TIMING_TOLERANCE_SECONDS,
            "{file} channel {:?}: Rust {:.3}–{:.3}, Python {:.3}–{:.3}",
            channel.channel,
            rust.start,
            rust.end,
            python.start,
            python.end
        );
    }
}

fn rendered_channel(transcript: &str, channel: Option<usize>, diarized: bool) -> String {
    if channel.is_none() && !diarized {
        return transcript.to_owned();
    }
    transcript
        .lines()
        .filter_map(|line| line.split_once("] "))
        .filter_map(|(time, speech)| {
            assert!(
                time.starts_with('[') && time.matches(':').count() == 2,
                "{time}"
            );
            if let Some(index) = channel {
                return speech.strip_prefix(["Микрофон: ", "Системный звук: "][index]);
            }
            if let Some(text) = speech.strip_prefix("Говорящий не определён: ") {
                return Some(text);
            }
            Some(
                speech
                    .strip_prefix("Участник ")
                    .and_then(|labelled| labelled.split_once(": "))
                    .filter(|(index, _)| index.parse::<usize>().is_ok())
                    .map_or(speech, |(_, text)| text),
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('ё', "е")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn edit_distance(reference: &[String], prediction: &[String]) -> usize {
    let mut previous: Vec<usize> = (0..=prediction.len()).collect();
    let mut next = vec![0; previous.len()];
    for (i, expected) in reference.iter().enumerate() {
        next[0] = i + 1;
        for (j, actual) in prediction.iter().enumerate() {
            next[j + 1] = (previous[j + 1] + 1)
                .min(next[j] + 1)
                .min(previous[j] + usize::from(expected != actual));
        }
        std::mem::swap(&mut previous, &mut next);
    }
    previous[prediction.len()]
}

#[test]
#[ignore = "requires staged runtimes, GigaAM and Nemotron caches, and a three-speaker video"]
fn video_upload_runs_local_diarization_over_http() {
    runtime(async {
        let video = std::env::var_os("OPENSPEEK_TEST_VIDEO")
            .expect("Set OPENSPEEK_TEST_VIDEO to the test recording");
        let data = tempfile::tempdir().unwrap();
        if let Some(source) = std::env::var_os("OPENSPEEK_TEST_MODEL_CACHE") {
            seed_model_cache(Path::new(&source), data.path());
        }
        seed_diarization_cache(data.path());
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let ffmpeg = resources.join("bin").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let ort = crate::ort_path(&resources).expect("ONNX Runtime must be staged");
        let state = app_state(
            data.path(),
            ffmpeg,
            Some(ort),
            crate::nemo_speech_path(&resources),
            "test-token",
        )
        .unwrap();
        let (client, url) = serve_router(app_router(state)).await;
        prepare(&client, &url).await;
        prepare_diarization(&client, &url).await;
        let bytes = std::fs::read(&video).unwrap();
        let response = client
            .post(format!("{url}/api/analyze_audio"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcribe_only", "true")
                    .text("transcription_mode", "local")
                    .part(
                        "file",
                        multipart::Part::bytes(bytes).file_name("meeting.mp4"),
                    ),
            )
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["metadata"]["diarization_status"], "applied");
        assert_eq!(body["metadata"]["speaker_attribution"], "diarization");
        assert!(body["metadata"]["gigaam_backend"] == "cpu" || body["metadata"]["gigaam_backend"].as_str().is_some_and(|v| Some(v) == crate::asr::gpu_device()));
        assert!(body["metadata"]["diarization_backend"] == "cpu" || body["metadata"]["diarization_backend"].as_str().is_some_and(|v| Some(v) == crate::diarization::gpu_device()));
        assert_eq!(
            body["metadata"]["diarization_model"],
            "nemotron-3-diarization-q8_0"
        );
        assert!(
            body["metadata"]["diarization_speakers"]
                .as_u64()
                .is_some_and(|count| count >= 3),
            "{body}"
        );
        let transcript = body["transcription"].as_str().unwrap();
        assert!(transcript.contains("Участник 1"), "{transcript}");
    });
}

async fn prepare_diarization(client: &Client, url: &str) {
    let path = format!("{url}/api/transcription/diarization");
    let start = client
        .post(format!("{path}/prepare"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(start.status(), 202);
    let deadline = Instant::now() + Duration::from_secs(10 * 60);
    loop {
        let status: Value = client
            .get(format!("{path}/status"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        match status["state"].as_str() {
            Some("ready") => return,
            Some("error") => panic!("Diarization preparation failed: {status}"),
            _ => assert!(
                Instant::now() < deadline,
                "Diarization preparation timed out: {status}"
            ),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[test]
#[ignore = "requires staged runtimes, GigaAM and Nemotron caches, and a stereo call WAV"]
fn stereo_call_uses_channels_for_two_and_diarization_for_three() {
    runtime(async {
        let call = std::env::var_os("OPENSPEEK_TEST_CALL_WAV")
            .expect("Set OPENSPEEK_TEST_CALL_WAV to the test recording");
        let data = tempfile::tempdir().unwrap();
        if let Some(source) = std::env::var_os("OPENSPEEK_TEST_MODEL_CACHE") {
            seed_model_cache(Path::new(&source), data.path());
        }
        seed_diarization_cache(data.path());
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let ffmpeg = resources.join("bin").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let ort = crate::ort_path(&resources).expect("ONNX Runtime must be staged");
        let state = app_state(
            data.path(),
            ffmpeg,
            Some(ort),
            crate::nemo_speech_path(&resources),
            "test-token",
        )
        .unwrap();
        let (client, url) = serve_router(app_router(state)).await;
        prepare(&client, &url).await;
        prepare_diarization(&client, &url).await;

        let bytes = std::fs::read(&call).unwrap();
        let request = |participants: &'static str| {
            client
                .post(format!("{url}/api/analyze_audio"))
                .bearer_auth("test-token")
                .multipart(
                    multipart::Form::new()
                        .text("transcribe_only", "true")
                        .text("transcription_mode", "local")
                        .text("speaker_layout", "rm_left_employee_right")
                        .text("source_kind", "call_recording")
                        .text("participant_count", participants)
                        .part(
                            "file",
                            multipart::Part::bytes(bytes.clone()).file_name("call.wav"),
                        ),
                )
        };
        let two: Value = request("2")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(two["metadata"]["speaker_attribution"], "channel_based");
        assert_eq!(two["metadata"]["diarization_status"], "disabled");
        let two_transcript = two["transcription"].as_str().unwrap();
        assert!(two_transcript.contains("Микрофон:"), "{two_transcript}");
        assert!(!two_transcript.contains("Собеседник"), "{two_transcript}");

        let three: Value = request("3")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            three["metadata"]["speaker_attribution"],
            "diarization_channels"
        );
        assert_eq!(three["metadata"]["diarization_status"], "applied");
        let transcript = three["transcription"].as_str().unwrap();
        assert!(transcript.contains("Микрофон:"), "{transcript}");
        assert!(transcript.contains("Собеседник 1:"), "{transcript}");
        assert!(transcript.contains("Собеседник 2:"), "{transcript}");

        let mixed: Value = client
            .post(format!("{url}/api/analyze_audio"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcribe_only", "true")
                    .text("transcription_mode", "local")
                    .text("speaker_layout", "mixed")
                    .text("source_kind", "call_recording")
                    .text("participant_count", "3")
                    .part(
                        "file",
                        multipart::Part::bytes(bytes.clone()).file_name("call.wav"),
                    ),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(mixed["metadata"]["speaker_attribution"], "diarization");
        assert_eq!(mixed["metadata"]["diarization_status"], "applied");
        let mixed_transcript = mixed["transcription"].as_str().unwrap();
        assert!(
            mixed_transcript.contains("Участник 1:"),
            "{mixed_transcript}"
        );
        assert!(
            !mixed_transcript.contains("Микрофон:"),
            "{mixed_transcript}"
        );
    });
}

#[test]
#[ignore = "requires the staged GigaAM runtime and a three-speaker video"]
fn video_diarization_failure_keeps_transcript_and_warning() {
    runtime(async {
        let video = std::env::var_os("OPENSPEEK_TEST_VIDEO")
            .expect("Set OPENSPEEK_TEST_VIDEO to the test recording");
        let data = tempfile::tempdir().unwrap();
        if let Some(source) = std::env::var_os("OPENSPEEK_TEST_MODEL_CACHE") {
            seed_model_cache(Path::new(&source), data.path());
        }
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let ffmpeg = resources.join("bin").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let ort = crate::ort_path(&resources).expect("ONNX Runtime must be staged");
        let state = app_state(
            data.path(),
            ffmpeg,
            Some(ort),
            resources.join("nemo-speech/bin/missing-nemo-speech"),
            "test-token",
        )
        .unwrap();
        let (client, url) = serve_router(app_router(state)).await;
        prepare(&client, &url).await;

        let bytes = std::fs::read(&video).unwrap();
        let response = client
            .post(format!("{url}/api/analyze_audio"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcribe_only", "true")
                    .text("transcription_mode", "local")
                    .part(
                        "file",
                        multipart::Part::bytes(bytes).file_name("meeting.mp4"),
                    ),
            )
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["metadata"]["diarization_status"], "failed");
        assert_eq!(body["metadata"]["speaker_attribution"], "mixed");
        assert!(body["metadata"]["diarization_failure_reason"].is_string());
        let warnings = body["warnings"].as_array().unwrap();
        assert!(warnings
            .iter()
            .any(|warning| warning == "Не удалось разделить говорящих."));
        let transcript = body["transcription"].as_str().unwrap();
        assert!(!transcript.trim().is_empty());
        assert!(!transcript.contains("Участник"));
    });
}

#[test]
#[ignore = "requires staged runtimes, GigaAM cache, and a stereo call WAV with a silent system channel"]
fn stereo_group_with_silent_system_keeps_microphone_and_warns() {
    runtime(async {
        let call = std::env::var_os("OPENSPEEK_TEST_MIC_ONLY_WAV")
            .expect("Set OPENSPEEK_TEST_MIC_ONLY_WAV to the test recording");
        let data = tempfile::tempdir().unwrap();
        if let Some(source) = std::env::var_os("OPENSPEEK_TEST_MODEL_CACHE") {
            seed_model_cache(Path::new(&source), data.path());
        }
        seed_diarization_cache(data.path());
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let ffmpeg = resources.join("bin").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let ort = crate::ort_path(&resources).expect("ONNX Runtime must be staged");
        let state = app_state(
            data.path(),
            ffmpeg,
            Some(ort),
            crate::nemo_speech_path(&resources),
            "test-token",
        )
        .unwrap();
        let (client, url) = serve_router(app_router(state)).await;
        prepare(&client, &url).await;

        let bytes = std::fs::read(&call).unwrap();
        let body: Value = client
            .post(format!("{url}/api/analyze_audio"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcribe_only", "true")
                    .text("transcription_mode", "local")
                    .text("speaker_layout", "rm_left_employee_right")
                    .text("source_kind", "call_recording")
                    .text("participant_count", "3")
                    .part("file", multipart::Part::bytes(bytes).file_name("call.wav")),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(body["metadata"]["speaker_attribution"], "channel_based");
        assert_ne!(body["metadata"]["diarization_status"], "applied");
        let warnings = body["warnings"].as_array().unwrap();
        for expected in [
            "Нет речи в канале системного звука.",
            "Не удалось разделить говорящих.",
        ] {
            assert!(
                warnings.iter().any(|warning| warning == expected),
                "Missing {expected:?} in {warnings:?}"
            );
        }
        let transcript = body["transcription"].as_str().unwrap();
        assert!(transcript.contains("Микрофон:"), "{transcript}");
        assert!(!transcript.contains("Собеседник"), "{transcript}");
    });
}
