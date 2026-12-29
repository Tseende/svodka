use super::*;
use std::time::{Duration, Instant};

#[test]
fn tinyasr_settings_are_optional_and_persisted() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let endpoint = format!("{url}/api/settings");
        let read = || client.get(&endpoint).bearer_auth("test-token");
        let initial: Value = read().send().await.unwrap().json().await.unwrap();
        assert_eq!(initial["settings"]["local_asr"], "gigaam");
        assert_eq!(initial["settings"]["tinyasr_language"], "ru");
        let update = |value| client.put(&endpoint).bearer_auth("test-token").json(&value);
        assert!(update(json!({"local_asr":"invalid"}))
            .send()
            .await
            .unwrap()
            .status()
            .is_client_error());
        assert!(update(json!({"tinyasr_language":"invalid"}))
            .send()
            .await
            .unwrap()
            .status()
            .is_client_error());
        let res = update(json!({"local_asr":"tinyasr","tinyasr_language":"en"}))
            .send()
            .await
            .unwrap();
        assert!(res.status().is_success());
        let status_url = format!("{url}/api/transcription/tinyasr/status");
        assert_eq!(client.get(&status_url).send().await.unwrap().status(), 401);
        let status: Value = client
            .get(&status_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["state"], "idle");
        assert_eq!(status["helper_available"], false);
        assert!(!data.path().join("models/tinyasr").exists());
        let restored = settings::Settings::open(data.path())
            .unwrap()
            .config()
            .unwrap();
        assert_eq!(restored.local_asr, "tinyasr");
        assert_eq!(restored.tinyasr_language, "en");
        // No implicit GigaAM / TinyASR / cloud download when the selected engine is missing.
        let response = client
            .post(format!("{url}/api/analyze_audio"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcription_mode", "local")
                    .text("source_kind", "dictation")
                    .text("transcribe_only", "true")
                    .part(
                        "file",
                        multipart::Part::bytes(vec![0]).file_name("test.wav"),
                    ),
            )
            .send()
            .await
            .unwrap();
        assert!(response.status().is_client_error());
        let body: Value = response.json().await.unwrap();
        assert!(body["detail"].as_str().unwrap_or("").contains("TinyASR"));
        assert!(!data.path().join("models").exists());
    });
}

#[test]
#[ignore = "downloads pinned public models; requires separate CLI in SVODKA_TINYASR_TEST_CLI"]
fn tinyasr_download_and_real_recognition_over_http() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let dir = data.path().join("models/tinyasr");
        let helper = std::env::var_os("SVODKA_TINYASR_TEST_CLI").expect("Set CLI path");
        let bytes = std::fs::read(helper).unwrap();
        let asset_bytes = bytes.clone();
        let (_, runtime_url) = serve_router(Router::new().route(
            "/runtime",
            axum::routing::get(move || {
                let bytes = asset_bytes.clone();
                async move { bytes }
            }),
        ))
        .await;
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let ffmpeg = resources.join("bin").join(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        });
        let mut state = app_state(
            data.path(),
            ffmpeg,
            None,
            "nemo-speech".into(),
            "test-token",
        )
        .unwrap();
        state.tinyasr = Arc::new(crate::api::tinyasr::TinyAsr::with_test_runtime(
            data.path(),
            format!("{runtime_url}/runtime"),
            &bytes,
        ));
        let (client, url) = serve_router(app_router(state)).await;
        let prepare = format!("{url}/api/transcription/tinyasr/prepare");
        let status = format!("{url}/api/transcription/tinyasr/status");
        for _ in 0..2 {
            assert_eq!(
                client
                    .post(&prepare)
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .unwrap()
                    .status(),
                202
            );
        }
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            let body: Value = client
                .get(&status)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if body["state"] == "ready" {
                assert!(body["helper_available"].as_bool().unwrap());
                break;
            }
            assert_ne!(body["state"], "error", "{body}");
            assert!(Instant::now() < deadline, "Download timed out");
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        assert_eq!(
            std::fs::read(dir.join(if cfg!(windows) {
                "svodka-tinyasr-cli.exe"
            } else {
                "svodka-tinyasr-cli"
            }))
            .unwrap(),
            bytes
        );
        assert_eq!(
            std::fs::metadata(dir.join("en-ru-uk.tzf.gz"))
                .unwrap()
                .len(),
            33400935
        );
        assert_eq!(
            std::fs::metadata(dir.join("silero_vad.onnx.gz"))
                .unwrap()
                .len(),
            1936861
        );
        assert!(client
            .put(format!("{url}/api/settings"))
            .bearer_auth("test-token")
            .json(&json!({"local_asr":"tinyasr","tinyasr_language":"ru"}))
            .send()
            .await
            .unwrap()
            .status()
            .is_success());
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gigaam");
        for (file, layout) in [
            ("01-mono.ogg", "mixed"),
            ("07-stereo.ogg", "rm_left_employee_right"),
        ] {
            let started = Instant::now();
            let response = client
                .post(format!("{url}/api/analyze_audio"))
                .bearer_auth("test-token")
                .multipart(
                    multipart::Form::new()
                        .text("transcription_mode", "local")
                        .text("source_kind", "dictation")
                        .text("transcribe_only", "true")
                        .text("speaker_layout", layout)
                        .part(
                            "file",
                            multipart::Part::bytes(std::fs::read(fixtures.join(file)).unwrap())
                                .file_name(file),
                        ),
                )
                .send()
                .await
                .unwrap();
            let status = response.status();
            let body: Value = response.json().await.unwrap();
            assert!(status.is_success(), "{status}: {}", body["detail"]);
            assert_eq!(
                body["metadata"]["transcription_engine"],
                super::super::tinyasr::ENGINE
            );
            assert_eq!(body["metadata"]["transcription_used_mode"], "local");
            let transcript = body["transcription"].as_str().unwrap();
            assert!(!transcript.trim().is_empty());
            if layout == "mixed" {
                assert!(transcript.to_lowercase().contains("звонок"), "{transcript}");
            } else {
                assert!(
                    transcript.contains("Микрофон") && transcript.contains("Системный звук"),
                    "Both channels are required"
                );
            }
            println!(
                "{file}: {:.2}s, public fixture transcript: {transcript}",
                started.elapsed().as_secs_f64()
            );
        }
        assert!(!data.path().join("models/gigaam-v4").exists());
        // Optional transfer for the local debug installation, only if explicitly requested in test env.
        if let Some(target) = std::env::var_os("SVODKA_TINYASR_TEST_CACHE_OUT") {
            let target = PathBuf::from(target);
            std::fs::create_dir_all(&target).unwrap();
            for name in ["en-ru-uk.tzf.gz", "silero_vad.onnx.gz"] {
                std::fs::copy(dir.join(name), target.join(name)).unwrap();
            }
        }
    });
}

#[test]
fn tinyasr_refuses_tampered_runtime_before_downloading_models() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (_, asset_url) = serve_router(
            Router::new().route("/runtime", axum::routing::get(|| async { vec![1u8, 2, 4] })),
        )
        .await;
        let mut state = app_state(
            data.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "test-token",
        )
        .unwrap();
        state.tinyasr = Arc::new(crate::api::tinyasr::TinyAsr::with_test_runtime(
            data.path(),
            format!("{asset_url}/runtime"),
            &[1, 2, 3],
        ));
        let (client, url) = serve_router(app_router(state)).await;
        assert_eq!(
            client
                .post(format!("{url}/api/transcription/tinyasr/prepare"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            202
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status: Value = client
                .get(format!("{url}/api/transcription/tinyasr/status"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if status["state"] == "error" {
                assert!(status["message"]
                    .as_str()
                    .unwrap()
                    .contains("Контрольная сумма"));
                assert_eq!(status["helper_available"], false);
                assert_eq!(
                    std::fs::read_dir(data.path().join("models/tinyasr"))
                        .unwrap()
                        .count(),
                    0
                );
                break;
            }
            assert!(Instant::now() < deadline, "{status}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
}
