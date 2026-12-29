use super::*;
use reqwest::{multipart, Client};
use std::future::Future;

fn runtime(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

async fn serve(data: &Path, ffmpeg: PathBuf, ort: Option<PathBuf>) -> (Client, String) {
    let router = router(
        data,
        ffmpeg,
        ort,
        "nemo-speech".into(),
        "test-token",
        Default::default(),
    )
    .unwrap();
    serve_router(router).await
}

async fn serve_router(router: Router) -> (Client, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .unwrap();
    (client, url)
}

#[test]
fn audio_job_returns_the_original_error_and_can_be_polled_again() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let endpoint = format!("{url}/api/analyze_audio/jobs");
        let start = client
            .post(&endpoint)
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("transcription_mode", "invalid-mode")
                    .part(
                        "file",
                        multipart::Part::bytes(vec![0]).file_name("sample.wav"),
                    ),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(start.status(), 202);
        let job: Value = start.json().await.unwrap();
        let status_url = format!("{endpoint}/{}", job["job_id"].as_str().unwrap());
        assert_eq!(client.get(&status_url).send().await.unwrap().status(), 401);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        for _ in 0..2 {
            loop {
                let response = client
                    .get(&status_url)
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.headers()["cache-control"], "no-store");
                if response.status() == 202 {
                    assert!(std::time::Instant::now() < deadline);
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    continue;
                }
                assert_eq!(response.status(), 400);
                let body: Value = response.json().await.unwrap();
                assert_eq!(body["detail"], "Invalid transcription mode");
                assert_eq!(body["progress"]["phase"], "preparing");
                assert!(body["progress"]["speakers"].is_null());
                break;
            }
        }
    });
}

#[test]
fn report_template_preserves_markdown_whitespace() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let endpoint = format!("{url}/api/report-templates");
        let prompt = "    Код с отступом\n\n## Итоги\n- Пункт\n";

        let saved = client
            .post(&endpoint)
            .bearer_auth("test-token")
            .json(&json!({"name":"Итоги встречи","prompt":prompt}))
            .send()
            .await
            .unwrap();
        assert_eq!(saved.status(), 201);
        let saved: Value = saved.json().await.unwrap();
        assert_eq!(saved["template"]["prompt"], prompt);

        let listed = client
            .get(&endpoint)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let listed: Value = listed.json().await.unwrap();
        let templates = listed["templates"].as_array().unwrap();
        assert!(templates.contains(&saved["template"]));
        let screening = templates.iter().find(|row| row["id"] == -12).unwrap();
        assert!(screening["prompt"]
            .as_str()
            .unwrap()
            .starts_with("Ты помощник рекрутера."));
        client
            .post(format!("{url}/api/save_analysis"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("analysis_type", "Custom--12")
                    .text("length_mode", "Medium")
                    .text("analysis_result", "Итоги встречи"),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let builtin = templates
            .iter()
            .find(|t| t["name"] == "Произвольный")
            .unwrap();
        let id = builtin["id"].as_i64().unwrap();
        let row = format!("{endpoint}/{id}");
        client
            .put(&row)
            .bearer_auth("test-token")
            .json(&json!({"name":"Мой шаблон","prompt":prompt}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let types: Value = client
            .get(format!("{url}/api/types"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(types["types"]["Arbitrary"], "Мой шаблон");
        assert_eq!(
            client
                .delete(row)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            204
        );
        let db = Store::new(data.path().join("analysis_history.db"));
        db.init().unwrap();
        assert!(db.get_template(id).unwrap().is_none());
    });
}

#[test]
fn desktop_http_contract_and_persisted_history() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        assert_eq!(
            client
                .get(format!("{url}/api/health"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        let preflight = client
            .request(Method::OPTIONS, format!("{url}/api/health"))
            .header("Origin", "tauri://localhost")
            .header("Access-Control-Request-Method", "GET")
            .header("Access-Control-Request-Headers", "authorization")
            .send()
            .await
            .unwrap();
        assert_eq!(
            preflight.headers()["access-control-allow-origin"],
            "tauri://localhost"
        );
        let route = |method, path: &str| {
            client
                .request(method, format!("{url}/api/{path}"))
                .bearer_auth("test-token")
        };
        assert_eq!(
            route(Method::GET, "calendar/settings")
                .send()
                .await
                .unwrap()
                .status(),
            404
        );

        let health: Value = route(Method::GET, "health")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health["service"], "openspeek");

        let settings = route(Method::PUT, "settings")
            .json(&json!({"deepseek_api_key":"test-key","analysis_reasoning":"low"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(settings["settings"]["analysis_reasoning"], "low");
        assert_eq!(settings["settings"]["deepseek_key_masked"], "••••••••");
        assert!(!settings.to_string().contains("test-key"));
        let saved = route(Method::POST, "save_analysis")
            .multipart(
                multipart::Form::new()
                    .text("analysis_type", "OneOnOne")
                    .text("length_mode", "Medium")
                    .text("analysis_result", "Обсудили итоги встречи")
                    .text("transcription", "Русский текст")
                    .text("segments", r#"[{"start_ms":1234,"end_ms":2567,"channel":0,"text":"Русский текст"},{"start_ms":1567,"end_ms":3600,"channel":0,"text":"Тестоград-Банк"}]"#),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(saved["segments_saved"], true);
        let id = saved["id"].as_i64().unwrap();
        let db = Store::new(data.path().join("analysis_history.db"));
        assert_eq!(db.get_segments(id).unwrap()[0].start_ms, 1234);
        assert!(db
            .save_chat_exchange(id, "Что решили?", "Согласовали план", "deepseek-chat")
            .unwrap());
        let path = format!("history/{id}");
        let search: Value = route(Method::GET, "history/search")
            .query(&[("q", "тестоград-бан")])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(search["results"][0]["segment_idx"], 1);
        assert_eq!(search["results"][0]["start_ms"], 1567);
        let segments: Value = route(Method::GET, &format!("{path}/segments"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            segments["segments"][1][0],
            search["results"][0]["segment_idx"]
        );
        assert_eq!(segments["segments"][1][1]["text"], "Тестоград-Банк");
        let stats: Value = route(Method::GET, &format!("{path}/stats"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(stats["stats"]["participants"][0]["speaker"], "Микрофон");
        assert_eq!(stats["stats"]["labelled_speech_ms"], 2366);
        let glossary = json!({"entries":[{"correct":"Тестоград-Банк","wrong":["Тестоград банк"]}]});
        let saved_glossary: Value = route(Method::PUT, "glossary")
            .json(&glossary)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(saved_glossary["entries"], glossary["entries"]);
        let conflicting = route(Method::PUT, "glossary")
            .json(&json!({"entries":[
                {"correct":"Тестоград-Банк","wrong":["Тестоград банк"]},
                {"correct":"Тестоград","wrong":["тестоград   банк"]}
            ]}))
            .send()
            .await
            .unwrap();
        assert!(conflicting.status().is_client_error());
        let renamed = route(Method::PATCH, &path)
            .json(&json!({"title":"Новая встреча"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(renamed["title"], "Новая встреча");

        let (_, new_url) = serve(data.path(), "ffmpeg".into(), None).await;
        let stored_glossary: Value = client
            .get(format!("{new_url}/api/glossary"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(stored_glossary["entries"], glossary["entries"]);
        let history: Value = client
            .get(format!("{new_url}/api/history"))
            .query(&[("q", "НОВАЯ")])
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(history["history"][0]["id"], id);
        let detail = client
            .get(format!("{new_url}/api/history/{id}"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(detail["analysis"]["subtitle_timing"], "exact");
        let chat = client
            .get(format!("{new_url}/api/analyses/{id}/chat"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert!(chat["messages"][0]["model_used"].is_null());
        assert_eq!(chat["messages"][1]["model_used"], "deepseek-chat");
        let reopened: Value = client
            .get(format!("{new_url}/api/settings"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reopened["settings"]["analysis_reasoning"], "low");
    });
}

#[test]
fn history_preserves_text_source_without_inferred_subtitles() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let source = "[00:00:00] Начало встречи";
        let saved: Value = client
            .post(format!("{url}/api/save_analysis"))
            .bearer_auth("test-token")
            .multipart(
                multipart::Form::new()
                    .text("analysis_type", "OneOnOne")
                    .text("length_mode", "Medium")
                    .text("analysis_result", "Отчёт")
                    .text("source_kind", "text")
                    .text("transcription", source),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = saved["id"].as_i64().unwrap();
        let detail: Value = client
            .get(format!("{url}/api/history/{id}"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(detail["analysis"]["source_kind"], "text");
        assert_eq!(detail["analysis"]["transcription"], source);
        assert_eq!(detail["analysis"]["subtitle_timing"], "unavailable");
    });
}

#[cfg(feature = "asr-e2e")]
mod gigaam;

#[test]
fn standalone_transcription_is_searchable_and_accepts_a_report_on_the_same_record() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let (client, url) = serve(data.path(), "ffmpeg".into(), None).await;
        let request = |method, path: &str| {
            client
                .request(method, format!("{url}/api/{path}"))
                .bearer_auth("test-token")
        };
        let saved: Value = request(Method::POST, "save_analysis")
            .multipart(
                multipart::Form::new()
                    .text("analysis_type", "Arbitrary")
                    .text("length_mode", "Medium")
                    .text("analysis_result", "")
                    .text("original_filename", "voice.ogg")
                    .text("transcription_partial", "true")
                    .text("transcription", "Согласовали релиз.")
                    .text(
                        "segments",
                        r#"[{"start_ms":1200,"end_ms":3100,"text":"Согласовали релиз."}]"#,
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
        let id = saved["id"].as_i64().unwrap();
        assert_eq!(saved["segments_saved"], true);
        let path = format!("history/{id}");
        let renamed = request(Method::PATCH, &path)
            .json(&json!({"title":"Голосовое о релизе"}))
            .send()
            .await
            .unwrap();
        assert!(renamed.status().is_success());

        let reopened: Value = request(Method::GET, &path)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reopened["analysis"]["transcription_partial"], 1);
        assert_eq!(reopened["analysis"]["analysis_result"], "");
        assert_eq!(reopened["analysis"]["subtitle_timing"], "exact");
        let matches: Value = request(Method::GET, "history/search")
            .query(&[("q", "релиз")])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(matches["results"][0]["analysis_id"], id);
        assert_eq!(matches["results"][0]["start_ms"], 1200);

        let completed: Value = request(Method::POST, "save_analysis")
            .multipart(
                multipart::Form::new()
                    .text("transcript_id", id.to_string())
                    .text("analysis_type", "Arbitrary")
                    .text("length_mode", "Medium")
                    .text("analysis_result", "Отчёт о релизе."),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(completed["id"], id);
        let history: Value = request(Method::GET, "history")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(history["history"].as_array().unwrap().len(), 1);
        assert_eq!(history["history"][0]["title"], "Голосовое о релизе");
        let report: Value = request(Method::GET, &path)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(report["analysis"]["transcription_partial"], 1);
        assert_eq!(report["analysis"]["analysis_result"], "Отчёт о релизе.");
        assert_eq!(report["analysis"]["transcription"], "Согласовали релиз.");
        assert_eq!(report["analysis"]["subtitle_timing"], "exact");
    });
}

/// Full HTTP job lifecycle using a synthetic managed WAV and deterministic mock
/// inference. No device, external endpoint, model download, or native keychain.
#[test]
fn managed_call_checkpoint_failure_restart_and_text_only_report_retry() {
    use std::{io::Write, sync::atomic::AtomicUsize};
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let state = || {
            app_state(
                data.path(),
                "ffmpeg".into(),
                None,
                "nemo-speech".into(),
                "offline-test",
            )
            .unwrap()
        };
        let mut app = state();
        let db = app.store.clone();
        let asr_count = Arc::new(AtomicUsize::new(0));
        let n = asr_count.clone();
        app.test_transcriber = Some(Arc::new(move |path, _| {
            assert_eq!(std::fs::read(path).unwrap(), b"RIFFsynthetic");
            n.fetch_add(1, Ordering::SeqCst);
            Ok(crate::asr::Transcription {
                partial: false,
                segments: vec![crate::asr::Segment {
                    start: 0.,
                    end: 1.5,
                    text: "синтетический созвон".into(),
                    channel: None,
                    speaker: None,
                }],
                device: "cpu",
            })
        }));
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let dbcheck = db.clone();
        app.test_report = Some(Arc::new(move |text, _route| {
            n.fetch_add(1, Ordering::SeqCst);
            let row = &dbcheck.get_history(2, 0, None, false).unwrap()[0];
            assert_eq!(row["report_status"], "pending");
            assert_eq!(
                dbcheck
                    .get_analysis(row["id"].as_i64().unwrap())
                    .unwrap()
                    .unwrap()["transcription"],
                text
            );
            assert_eq!(
                dbcheck
                    .get_segments(row["id"].as_i64().unwrap())
                    .unwrap()
                    .len(),
                1
            );
            Err("simulated failure, never leak this token".into())
        }));
        app.settings.update(&json!({"text_provider":"deepseek","deepseek_api_key":"test-key","analysis_model":"deepseek-flash","chat_model":"deepseek-flash"})).unwrap();
        let config = app.settings.config().unwrap();
        let route =
            json!(providers::resolve_route(&config.provider, &config.analysis_model).unwrap());
        let make_draft = |stereo: bool| {
            let id = uuid::Uuid::new_v4();
            let mut file = NamedTempFile::new().unwrap();
            file.write_all(b"RIFFsynthetic").unwrap();
            let capture = crate::audio::CaptureContext {
                channels: 2,
                system_audio_present: true,
                participant_count: 2,
                speaker_layout: if stereo {
                    "rm_left_employee_right"
                } else {
                    "mixed"
                },
            };
            db.save_recording_draft_with_capture(id, &file, 1500, true, Some(&capture))
                .unwrap();
            id.to_string()
        };
        let id = make_draft(false);
        let (client, url) = serve_router(app_router(app)).await;
        let req = |method, route: &str| {
            client
                .request(method, format!("{url}/api/{route}"))
                .bearer_auth("offline-test")
        };
        let run = |id: String, body: Value| {
            let client = client.clone();
            let url = url.clone();
            async move {
                let job = client
                    .post(format!("{url}/api/recording/{id}/jobs"))
                    .bearer_auth("offline-test")
                    .json(&body)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                let endpoint = format!(
                    "{url}/api/analyze_audio/jobs/{}",
                    job["job_id"].as_str().unwrap()
                );
                for _ in 0..500 {
                    let r = client
                        .get(&endpoint)
                        .bearer_auth("offline-test")
                        .send()
                        .await
                        .unwrap();
                    if r.status() != StatusCode::ACCEPTED {
                        return (r.status(), r.json::<Value>().await.unwrap());
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                panic!("job did not terminate")
            }
        };
        let (status, body) = run(
            id.clone(),
            json!({"transcribe_only":"false","confirmed_text_route":route.to_string()}),
        )
        .await;
        assert_eq!(status, 503, "{body}");
        assert_eq!(body["report_status"], "failed");
        assert!(!body.to_string().contains("leak this"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let history = body["history_id"].as_i64().unwrap();
        assert_eq!(body["metadata"]["capture_partial"], true);
        assert_eq!(body["metadata"]["transcription_partial"], false);
        assert_eq!(
            db.get_analysis(history).unwrap().unwrap()["capture_partial"],
            1
        );
        assert_eq!(
            db.get_history(2, 0, None, false).unwrap()[0]["capture_partial"],
            1
        );

        assert_eq!(
            db.get_analysis(history).unwrap().unwrap()["transcription"],
            "синтетический созвон"
        );
        assert_eq!(
            db.search_transcripts("синтетический", 5, 0).unwrap().len(),
            1
        );
        assert!(db.draft_audio_path(&id).unwrap().is_none());
        assert!(!data.path().join(format!("recordings/{id}.wav")).exists());
        assert_eq!(
            req(Method::POST, &format!("recording/{id}/jobs"))
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        let id2 = make_draft(true);
        let (status, body) = run(id2, json!({"transcription_mode":"local"})).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["report_status"], "not_requested");
        assert_eq!(body["metadata"]["speaker_attribution"], "channel_based");
        assert_eq!(calls.load(Ordering::SeqCst), 1, "implicit cloud request");
        assert_eq!(asr_count.load(Ordering::SeqCst), 2);
        // Interrupt an in-flight report and restart; startup must not contact anyone.
        assert!(db
            .begin_saved_report(history, "abandoned-attempt")
            .unwrap()
            .is_some());
        let mut restored = state();
        let n = calls.clone();
        restored.test_report = Some(Arc::new(move |text, _| {
            n.fetch_add(1, Ordering::SeqCst);
            assert_eq!(text, "синтетический созвон");
            Ok("Новый отчёт".into())
        }));
        restored.test_transcriber = Some(Arc::new(|_, _| panic!("retry must not re-read audio")));
        let cfg = restored.settings.config().unwrap();
        let fresh = json!(providers::resolve_route(&cfg.provider, &cfg.analysis_model).unwrap());
        let (client, url) = serve_router(app_router(restored)).await;
        let endpoint = format!("{url}/api/history/{history}/report");
        assert_eq!(
            db.get_analysis(history).unwrap().unwrap()["report_error_code"],
            "interrupted"
        );
        let mut stale = fresh.clone();
        stale["revision"] = json!("outdated");
        let bad = client
            .post(&endpoint)
            .bearer_auth("offline-test")
            .json(&json!({"confirmed_text_route":stale}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), 409);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let good = client
            .post(&endpoint)
            .bearer_auth("offline-test")
            .json(&json!({"confirmed_text_route":fresh}))
            .send()
            .await
            .unwrap();
        assert_eq!(good.status(), 200);
        let out = good.json::<Value>().await.unwrap();
        assert_eq!(out["history_id"], history);
        assert_eq!(out["report_status"], "ready");
        let row = db.get_analysis(history).unwrap().unwrap();
        assert_eq!(row["analysis_result"], "Новый отчёт");
        assert_eq!(row["transcription"], "синтетический созвон");
        assert_eq!(db.get_segments(history).unwrap().len(), 1);
        assert_eq!(db.get_history(20, 0, None, false).unwrap().len(), 2);
        let duplicate = client
            .post(&endpoint)
            .bearer_auth("offline-test")
            .json(&json!({"confirmed_text_route":fresh}))
            .send()
            .await
            .unwrap();
        assert_eq!(duplicate.status(), 409);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    })
}

#[test]
fn http_draft_timeout_fences_late_worker_and_rejects_duplicate_and_stale_cloud() {
    use std::{io::Write, sync::atomic::AtomicUsize, time::Duration};
    runtime(async {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_state(
            dir.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "offline-test",
        )
        .unwrap();
        app.test_audio_timeout = Some(Duration::from_millis(850));
        app.settings
            .update(&json!({"openrouter_api_key":"test-key"}))
            .unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let entered = attempts.clone();
        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gate = release.clone();
        app.test_transcriber = Some(Arc::new(move |_, _| {
            assert_eq!(
                active.fetch_add(1, Ordering::SeqCst),
                0,
                "parallel physical inference"
            );
            let n = entered.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                // Time-bounded guard even if the test fails before releasing this worker.
                for _ in 0..250 {
                    if gate.load(Ordering::Acquire) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            active.fetch_sub(1, Ordering::SeqCst);
            Ok(crate::asr::Transcription {
                partial: false,
                segments: vec![crate::asr::Segment {
                    start: 0.,
                    end: 1.,
                    text: format!("синтетический ответ {n}"),
                    channel: None,
                    speaker: None,
                }],
                device: "cpu",
            })
        }));
        let store = app.store.clone();
        let id = uuid::Uuid::new_v4();
        let mut wav = NamedTempFile::new().unwrap();
        wav.write_all(b"RIFFsynthetic").unwrap();
        store.save_recording_draft(id, &wav, 1000, false).unwrap();
        let (client, url) = serve_router(app_router(app)).await;
        let id = id.to_string();
        let post = || {
            client
                .post(format!("{url}/api/recording/{id}/jobs"))
                .bearer_auth("offline-test")
        };
        let body = json!({"transcribe_only":"true","transcription_mode":"local"});
        let poll = |job: String| {
            let client = client.clone();
            let url = url.clone();
            async move {
                for _ in 0..500 {
                    let r = client
                        .get(format!("{url}/api/analyze_audio/jobs/{job}"))
                        .bearer_auth("offline-test")
                        .send()
                        .await
                        .unwrap();
                    if r.status() != 202 {
                        return (r.status(), r.json::<Value>().await.unwrap());
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                panic!("job did not terminate")
            }
        };
        let job=post().json(&json!({"transcribe_only":"true","transcription_mode":"cloud","confirm_cloud_audio":"true","cloud_audio_route":"{}"})).send().await.unwrap().json::<Value>().await.unwrap();
        assert_eq!(poll(job["job_id"].as_str().unwrap().into()).await.0, 409);
        assert_eq!(attempts.load(Ordering::SeqCst), 0);
        let job = post()
            .json(&body)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        for _ in 0..40 {
            if attempts.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(post().json(&body).send().await.unwrap().status(), 409);
        assert_eq!(
            client
                .delete(format!("{url}/api/recording-drafts/{id}"))
                .bearer_auth("offline-test")
                .send()
                .await
                .unwrap()
                .status(),
            409
        );
        let timed = poll(job["job_id"].as_str().unwrap().into()).await;
        assert_eq!(timed.0, 504);
        assert!(store.draft_audio_path(&id).unwrap().is_some());
        assert_eq!(
            store.list_recording_drafts().unwrap()[0]["last_error_code"],
            "timeout"
        );
        let retry = post()
            .json(&body)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            1,
            "new worker started before timed-out worker relinquished the physical slot"
        );
        release.store(true, Ordering::Release);
        let (status, result) = poll(retry["job_id"].as_str().unwrap().into()).await;
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["transcription"], "синтетический ответ 1");
        assert_eq!(store.get_history(20, 0, None, false).unwrap().len(), 1);
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    })
}

#[test]
fn closing_legacy_http_upload_does_not_cancel_its_saved_text() {
    use std::{sync::atomic::AtomicBool, time::Duration};
    runtime(async {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_state(
            dir.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "offline-test",
        )
        .unwrap();
        let entered = Arc::new(AtomicBool::new(false));
        let begun = entered.clone();
        let gate = Arc::new(AtomicBool::new(false));
        let release = gate.clone();
        state.test_transcriber = Some(Arc::new(move |_, _| {
            begun.store(true, Ordering::Release);
            for _ in 0..250 {
                if release.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(crate::asr::Transcription {
                partial: false,
                segments: vec![crate::asr::Segment {
                    start: 0.,
                    end: 1.,
                    text: "проверка отключения клиента".into(),
                    speaker: None,
                    channel: None,
                }],
                device: "cpu",
            })
        }));
        let store = state.store.clone();
        let (client, url) = serve_router(app_router(state)).await;
        let incoming = tokio::spawn(async move {
            client
                .post(format!("{url}/api/analyze_audio"))
                .bearer_auth("offline-test")
                .multipart(
                    multipart::Form::new()
                        .text("source_kind", "call_recording")
                        .text("transcribe_only", "true")
                        .part(
                            "file",
                            multipart::Part::bytes(b"RIFFsynthetic".to_vec())
                                .file_name("fixture.wav"),
                        ),
                )
                .send()
                .await
        });
        for _ in 0..200 {
            if entered.load(Ordering::Acquire) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(entered.load(Ordering::Acquire));
        incoming.abort();
        let _ = incoming.await;
        gate.store(true, Ordering::Release);
        for _ in 0..200 {
            if !store.get_history(2, 0, None, false).unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let history = store.get_history(2, 0, None, false).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["report_status"], "not_requested");
        assert_eq!(
            store.search_transcripts("отключения", 2, 0).unwrap().len(),
            1
        );
    })
}

#[test]
fn legacy_text_actions_reject_stale_routes_before_network_and_cached_variant_is_local() {
    use std::sync::atomic::AtomicUsize;
    runtime(async {
        let sent = Arc::new(AtomicUsize::new(0));
        let counted = sent.clone();
        let cloud=Router::new().route("/v1",post(move|Json(payload):Json<Value>|{let counted=counted.clone();async move{
            counted.fetch_add(1,Ordering::SeqCst);
            Json(json!({"model":payload["model"],"choices":[{"finish_reason":"stop","message":{"content":"Проверенный ответ"}}]}))
        }}));
        let (_, mock) = serve_router(cloud).await;
        let dir = tempfile::tempdir().unwrap();
        let app = app_state(
            dir.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "offline-test",
        )
        .unwrap();
        let db = app.store.clone();
        let settings = app.settings.clone();
        settings.set_test_endpoint(format!("{mock}/v1"));
        settings.update(&json!({"text_provider":"deepseek","deepseek_api_key":"test-key","analysis_model":"deepseek-flash","chat_model":"deepseek-v4-pro"})).unwrap();
        let snapshot = settings.snapshot().unwrap();
        let rec = &snapshot["settings"];
        let analysis = rec["analysis_route"].clone();
        let chat = rec["chat_route"].clone();
        let id=db.save_analysis(&json!({"analysis_type":"Arbitrary","length_mode":"Medium","analysis_result":"Тестовый отчёт","transcription":"исходный текст"})).unwrap();
        let (client, url) = serve_router(app_router(app)).await;
        let submit = |f: multipart::Form| {
            client
                .post(format!("{url}/api/analyze_text"))
                .bearer_auth("offline-test")
                .multipart(f)
        };
        let variant = |f: multipart::Form| {
            client
                .post(format!("{url}/api/analyses/{id}/variants"))
                .bearer_auth("offline-test")
                .multipart(f)
        };
        let send_chat = |json: Value| {
            client
                .post(format!("{url}/api/analyses/{id}/chat"))
                .bearer_auth("offline-test")
                .json(&json)
        };
        let summary = || multipart::Form::new().text("variant_type", "summary");
        let text = || {
            multipart::Form::new()
                .text("text", "тест")
                .text("analysis_type", "Custom--3")
        };
        let stale = json!({"revision":"previous-process"});
        assert_eq!(
            submit(text().text("confirmed_text_route", stale.to_string()))
                .send()
                .await
                .unwrap()
                .status(),
            409
        );
        assert_eq!(
            send_chat(json!({"message":"тест","confirmed_text_route":analysis}))
                .send()
                .await
                .unwrap()
                .status(),
            409
        );
        assert_eq!(
            variant(
                summary()
                    .text("force", "true")
                    .text("confirmed_text_route", stale.to_string())
            )
            .send()
            .await
            .unwrap()
            .status(),
            409
        );
        let miss = variant(summary().text("cache_only", "true"))
            .send()
            .await
            .unwrap();
        assert_eq!(miss.status(), 409);
        assert_eq!(
            miss.json::<Value>().await.unwrap()["code"],
            "text_route_confirmation_required"
        );
        assert_eq!(
            variant(summary().text("force", "true").text("cache_only", "true"))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
        assert_eq!(sent.load(Ordering::SeqCst), 0);
        assert_eq!(
            submit(text().text("confirmed_text_route", analysis.to_string()))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(
            variant(summary().text("confirmed_text_route", analysis.to_string()))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(
            send_chat(json!({"message":"тест","confirmed_text_route":chat}))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(sent.load(Ordering::SeqCst), 3);
        settings
            .update(&json!({"deepseek_api_key":"replacement-test-key"}))
            .unwrap();
        assert_eq!(
            submit(text().text("confirmed_text_route", analysis.to_string()))
                .send()
                .await
                .unwrap()
                .status(),
            409
        );
        assert_eq!(
            variant(
                summary()
                    .text("force", "true")
                    .text("confirmed_text_route", analysis.to_string())
            )
            .send()
            .await
            .unwrap()
            .status(),
            409
        );
        assert_eq!(
            send_chat(json!({"message":"ещё","confirmed_text_route":chat}))
                .send()
                .await
                .unwrap()
                .status(),
            409
        );
        let cached = variant(summary().text("cache_only", "true"))
            .send()
            .await
            .unwrap();
        assert_eq!(cached.status(), 200);
        assert_eq!(cached.json::<Value>().await.unwrap()["cached"], true);
        let change = crate::store::library::Edit::Text {
            text: "исправленный текст".into(),
        };
        assert!(db.edit(id, 0, change).unwrap());
        let current = settings.snapshot().unwrap()["settings"]["analysis_route"].to_string();
        for form in [
            summary().text("cache_only", "true"),
            summary()
                .text("force", "true")
                .text("confirmed_text_route", current),
        ] {
            let stale = variant(form).send().await.unwrap();
            assert_eq!(stale.status(), 409);
            assert!(stale.json::<Value>().await.unwrap()["code"].is_null());
        }
        assert_eq!(sent.load(Ordering::SeqCst), 3);
    });
}

#[test]
fn cancel_batch_upload_before_checkpoint_and_reuse_slot() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let mut state = app_state(
            data.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "batch-token",
        )
        .unwrap();
        let db = state.store.clone();
        let block = state
            .native_asr_slots
            .clone()
            .acquire_owned()
            .await
            .unwrap();
        state.test_transcriber = Some(Arc::new(|_, _| {
            Ok(crate::asr::Transcription {
                partial: false,
                device: "cpu",
                segments: vec![crate::asr::Segment {
                    text: "Встреча".into(),
                    start: 0.1,
                    end: 1.9,
                    speaker: None,
                    channel: None,
                }],
            })
        }));
        let (client, url) = serve_router(app_router(state)).await;
        let endpoint = format!("{url}/api/analyze_audio/jobs");
        let upload = || {
            client.post(&endpoint).bearer_auth("batch-token").multipart(
                multipart::Form::new()
                    .text("batch", "true")
                    .text("source_kind", "call_recording")
                    .text("transcribe_only", "true")
                    .part(
                        "file",
                        multipart::Part::bytes(vec![0]).file_name("call.wav"),
                    ),
            )
        };
        let job: Value = upload()
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let task = format!("{endpoint}/{}", job["job_id"].as_str().unwrap());
        assert_eq!(client.delete(&task).send().await.unwrap().status(), 401);
        assert_eq!(
            client
                .delete(&task)
                .bearer_auth("batch-token")
                .send()
                .await
                .unwrap()
                .status(),
            202
        );
        drop(block);
        let poll = |url: String| {
            let client = client.clone();
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(8), async {
                    loop {
                        let response = client
                            .get(&url)
                            .bearer_auth("batch-token")
                            .send()
                            .await
                            .unwrap();
                        if response.status() != 202 {
                            return response;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                })
                .await
                .unwrap()
            }
        };
        assert_eq!(poll(task).await.status(), 409);
        let job: Value = upload().send().await.unwrap().json().await.unwrap();
        let task = format!("{endpoint}/{}", job["job_id"].as_str().unwrap());
        assert_eq!(poll(task.clone()).await.status(), 200);
        assert_eq!(
            client
                .delete(&task)
                .bearer_auth("batch-token")
                .send()
                .await
                .unwrap()
                .status(),
            409
        );
        assert_eq!(db.get_history(10, 0, None, false).unwrap().len(), 1);
    });
}

mod ollama;

mod tinyasr;

#[test]
fn raw_asr_restores_through_http_after_model_correction() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let state = app_state(
            data.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "raw-token",
        )
        .unwrap();
        let db = state.store.clone();
        let original = crate::export::Cue {
            start_ms: 1000,
            end_ms: 2000,
            speaker: None,
            channel: None,
            text: "Пятница 15".into(),
        };
        let id = db.checkpoint_transcript(&json!({"transcription":"Пятница 15","analysis_result":"","analysis_type":"Arbitrary","length_mode":"Medium"}), std::slice::from_ref(&original), None, "token", false).unwrap().unwrap();
        let corrected = crate::export::Cue {
            text: "Пятница 50".into(),
            ..original
        };
        assert!(db
            .save_corrected_checkpoint(
                id,
                "token",
                "Пятница 50",
                &[corrected],
                &json!({"provider":"test"})
            )
            .unwrap());
        let (client, url) = serve_router(app_router(state)).await;
        let endpoint = format!("{url}/api/history/{id}");
        let detail: Value = client
            .get(&endpoint)
            .bearer_auth("raw-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(detail["analysis"]["raw_available"], 1);
        assert_eq!(
            client
                .post(format!("{endpoint}/edit"))
                .bearer_auth("raw-token")
                .json(&json!({"revision":0,"action":"restore_raw"}))
                .send()
                .await
                .unwrap()
                .status(),
            204
        );
        let row = db.get_analysis(id).unwrap().unwrap();
        assert_eq!(row["transcription"], "Пятница 15");
        assert_eq!(db.get_segments(id).unwrap()[0].text, "Пятница 15");
        assert_eq!(row["revision"], 1);
        assert!(row["cleanup_route"].is_null());
        assert_eq!(db.search_transcripts("50", 10, 0).unwrap().len(), 0);
    });
}

#[test]
fn retained_call_survives_checkpoint_crash_and_explicit_audio_discard_keeps_text() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::new(dir.path().join("db"));
    db.init().unwrap();
    db.preferences(false, true, vec![]).unwrap();
    let id = uuid::Uuid::new_v4();
    let wav = NamedTempFile::new().unwrap();
    std::fs::write(wav.path(), b"RIFFsynthetic").unwrap();
    db.save_recording_draft(id, &wav, 1000, false).unwrap();
    let id = id.to_string();
    let attempt = db.begin_draft_attempt(&id, &json!({})).unwrap().unwrap();
    let path = db.draft_audio_path(&id).unwrap().unwrap();
    let h=db.checkpoint_transcript(&json!({"transcription":"Встреча","analysis_result":"","analysis_type":"Arbitrary","length_mode":"Medium"}),&[],Some((&id,&attempt)),"token",false).unwrap().unwrap();
    db.recover_recording_drafts().unwrap();
    assert!(
        path.exists(),
        "retained WAV must survive a restart until MP3 exists"
    );
    assert_eq!(
        db.list_recording_drafts().unwrap()[0]["state"],
        "audio_copy_pending"
    );
    assert!(db.playback(h).unwrap().is_none());
    assert_eq!(db.delete_recording_draft(&id).unwrap(), Some(true));
    assert!(!path.exists());
    assert_eq!(
        db.get_analysis(h).unwrap().unwrap()["transcription"],
        "Встреча"
    );
}

#[test]
fn hot_dictation_is_ephemeral_even_with_retention_enabled_and_import_is_persisted() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let mut state = app_state(
            data.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "dict-token",
        )
        .unwrap();
        state.store.preferences(false, true, vec![]).unwrap();
        let db = state.store.clone();
        state.test_transcriber = Some(Arc::new(|_, _| {
            Ok(crate::asr::Transcription {
                partial: false,
                device: "cpu",
                segments: vec![crate::asr::Segment {
                    start: 0.,
                    end: 1.,
                    text: "Приватная тестовая фраза".into(),
                    channel: None,
                    speaker: None,
                }],
            })
        }));
        let id = uuid::Uuid::new_v4();
        crate::audio::seed_test_dictation(&state.audio, id, NamedTempFile::new().unwrap());
        let (client, url) = serve_router(app_router(state)).await;
        let job:Value=client.post(format!("{url}/api/recording/{id}/jobs")).bearer_auth("dict-token").json(&json!({"source_kind":"dictation","transcription_mode":"local","transcribe_only":"true"})).send().await.unwrap().json().await.unwrap();
        let jobid = job["job_id"].as_str().unwrap();
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let r = client
                    .get(format!("{url}/api/analyze_audio/jobs/{jobid}"))
                    .bearer_auth("dict-token")
                    .send()
                    .await
                    .unwrap();
                if r.status() != 202 {
                    break r;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(result.status(), 200);
        let body: Value = result.json().await.unwrap();
        assert_eq!(body["transcription"], "Приватная тестовая фраза");
        assert!(body["history_id"].is_null());
        assert!(db.get_history(2, 0, None, false).unwrap().is_empty());
        // A normal imported recording is persisted; no private data is used.
        db.preferences(false, false, vec![]).unwrap();
        let res = client
            .post(format!("{url}/api/analyze_audio"))
            .bearer_auth("dict-token")
            .multipart(
                multipart::Form::new()
                    .text("source_kind", "call_recording")
                    .text("transcription_mode", "local")
                    .text("transcribe_only", "true")
                    .part(
                        "file",
                        multipart::Part::bytes(vec![0]).file_name("sample.wav"),
                    ),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let body: Value = res.json().await.unwrap();
        assert!(body["history_id"].is_number());
        assert_eq!(db.get_history(2, 0, None, false).unwrap().len(), 1);
    });
}

#[cfg(unix)]
#[test]
fn cancel_running_native_process_over_http_releases_asr_slot() {
    runtime(async {
        let data = tempfile::tempdir().unwrap();
        let marker = data.path().join("running");
        let mut state = app_state(
            data.path(),
            "ffmpeg".into(),
            None,
            "nemo-speech".into(),
            "cancel-test",
        )
        .unwrap();
        let db = state.store.clone();
        let observed = marker.clone();
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        state.test_transcriber = Some(Arc::new(move |_, stop| {
            if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                let mut cmd = std::process::Command::new("/bin/sh");
                cmd.args(["-c", "echo active > \"$1\"; exec /bin/sleep 20", "test"])
                    .arg(&observed);
                crate::process::run_command_cancelable(
                    &mut cmd,
                    std::time::Duration::from_secs(30),
                    "cancelled",
                    stop,
                )?;
            }
            Ok(crate::asr::Transcription {
                partial: false,
                device: "cpu",
                segments: vec![crate::asr::Segment {
                    start: 0.,
                    end: 1.,
                    text: "Следующий файл".into(),
                    channel: None,
                    speaker: None,
                }],
            })
        }));
        let (client, url) = serve_router(app_router(state)).await;
        let endpoint = format!("{url}/api/analyze_audio/jobs");
        let upload = || {
            client.post(&endpoint).bearer_auth("cancel-test").multipart(
                multipart::Form::new()
                    .text("source_kind", "call_recording")
                    .text("transcription_mode", "local")
                    .text("transcribe_only", "true")
                    .text("batch", "true")
                    .part(
                        "file",
                        multipart::Part::bytes(vec![0]).file_name("sample.wav"),
                    ),
            )
        };
        let job: Value = upload().send().await.unwrap().json().await.unwrap();
        let id = job["job_id"].as_str().unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !marker.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            client
                .delete(format!("{endpoint}/{id}"))
                .bearer_auth("cancel-test")
                .send()
                .await
                .unwrap()
                .status(),
            202
        );
        let poll = |job: String| {
            let client = client.clone();
            let endpoint = endpoint.clone();
            async move {
                tokio::time::timeout(std::time::Duration::from_secs(4), async {
                    loop {
                        let r = client
                            .get(format!("{endpoint}/{job}"))
                            .bearer_auth("cancel-test")
                            .send()
                            .await
                            .unwrap();
                        if r.status() != 202 {
                            return r;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                })
                .await
                .unwrap()
            }
        };
        assert_eq!(poll(id.to_string()).await.status(), 409);
        let next: Value = upload().send().await.unwrap().json().await.unwrap();
        assert_eq!(
            poll(next["job_id"].as_str().unwrap().into()).await.status(),
            200
        );
        assert_eq!(db.get_history(2, 0, None, false).unwrap().len(), 1);
    });
}

#[cfg(unix)]
#[test]
fn pending_audio_retries_via_http_and_releases_wav_only_after_saved_copy() {
    runtime(async {
        use std::os::unix::fs::PermissionsExt;
        let data = tempfile::tempdir().unwrap();
        let ffmpeg = data.path().join("fake-ffmpeg");
        // Test the durable lifecycle through HTTP, with a deterministic fake encoder.
        std::fs::write(
            &ffmpeg,
            b"#!/bin/sh\nfor last do :; done\nprintf 'encoded audio' > \"$last\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o700)).unwrap();
        let state =
            app_state(data.path(), ffmpeg, None, "nemo-speech".into(), "copy-test").unwrap();
        let db = state.store.clone();
        db.preferences(false, true, vec![]).unwrap();
        let id = uuid::Uuid::new_v4();
        let wav = NamedTempFile::new().unwrap();
        std::fs::write(wav.path(), b"RIFFsynthetic").unwrap();
        db.save_recording_draft(id, &wav, 1000, false).unwrap();
        let id = id.to_string();
        let attempt = db.begin_draft_attempt(&id, &json!({})).unwrap().unwrap();
        let path = db.draft_audio_path(&id).unwrap().unwrap();
        let h=db.checkpoint_transcript(&json!({"transcription":"Встреча","analysis_result":"","analysis_type":"Arbitrary","length_mode":"Medium"}),&[],Some((&id,&attempt)),"token",false).unwrap().unwrap();
        db.recover_recording_drafts().unwrap();
        assert!(path.exists());
        let (client, url) = serve_router(app_router(state)).await;
        let endpoint = format!("{url}/api/recording-drafts/{id}/retain");
        assert_eq!(
            client
                .post(&endpoint)
                .bearer_auth("copy-test")
                .send()
                .await
                .unwrap()
                .status(),
            204
        );
        assert_eq!(db.playback(h).unwrap(), Some(b"encoded audio".to_vec()));
        assert!(!path.exists());
        assert!(db.list_recording_drafts().unwrap().is_empty());
        assert_eq!(
            client
                .post(&endpoint)
                .bearer_auth("copy-test")
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        assert_eq!(db.get_history(10, 0, None, false).unwrap().len(), 1);
    });
}
